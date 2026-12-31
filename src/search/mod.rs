use crate::cache::Cache;
use crate::config::{Config, SettingsHandle};
use reqwest::Client;
use std::collections::HashSet;
use std::sync::Arc;

pub mod agent_reach;
pub mod brave;
pub mod ddg;
pub mod exa;
pub mod firecrawl;
pub mod html_scrape;
pub mod searxng;
pub mod tavily;
pub mod types;

pub use types::{SearchKind, SearchQuery, SearchResponse, SearchResult};

/// Combine independent rounds with `max`: any completed search takes
/// precedence over failures, and a skipped provider is not an attempt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SearchOutcome {
    #[default]
    Unavailable,
    Failed,
    Completed,
}

fn configured(cfg: &Config, name: &str) -> bool {
    match name {
        "searxng" => !cfg.searxng_url.trim().is_empty(),
        "brave" => !cfg.brave_api_key.trim().is_empty(),
        "exa" => !cfg.exa_api_key.trim().is_empty(),
        "tavily" => !cfg.tavily_api_key.trim().is_empty(),
        "firecrawl" => {
            !cfg.firecrawl_url.trim().is_empty()
                && (!cfg.firecrawl_api_key.trim().is_empty()
                    || cfg.firecrawl_url.trim_end_matches('/') != "https://api.firecrawl.dev")
        }
        agent_reach::NAME => !agent_reach::missing(&cfg.agent_reach_bin),
        _ => true,
    }
}

/// Interleave queries or channels before limiting, preserving discovery metadata.
pub(crate) fn merge_buckets(buckets: &[Vec<SearchResult>]) -> Vec<SearchResult> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let max = buckets.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..max {
        for bucket in buckets {
            let Some(hit) = bucket.get(i) else { continue };
            let key = crate::fetch::page_key(&hit.url);
            if key.is_empty() || seen.insert(key) {
                out.push(hit.clone());
            }
        }
    }
    out
}

pub trait SearchProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn supports(&self, kind: SearchKind) -> bool;
    fn search<'a>(
        &'a self,
        q: &'a SearchQuery,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<Output = Result<SearchResponse, crate::error::ProviderError>>
                + Send
                + 'a,
        >,
    >;
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn urldecode(s: &str) -> String {
    let mut out = Vec::new();
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hi = it.next().unwrap_or(b'0');
            let lo = it.next().unwrap_or(b'0');
            out.push(
                u8::from_str_radix(&format!("{}{}", hi as char, lo as char), 16).unwrap_or(b'%'),
            );
        } else if b == b'+' {
            out.push(b' ');
        } else {
            out.push(b);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn select<'a>(doc: &'a scraper::Html, css: &str) -> Vec<scraper::ElementRef<'a>> {
    scraper::Selector::parse(css)
        .map(|s| doc.select(&s).collect())
        .unwrap_or_default()
}

pub(crate) fn parse_html<F: FnOnce(&scraper::Html) -> Vec<SearchResult>>(
    html: &str,
    f: F,
) -> Vec<SearchResult> {
    f(&scraper::Html::parse_document(html))
}

pub(crate) fn select_in<'a>(
    node: &scraper::ElementRef<'a>,
    css: &str,
) -> Vec<scraper::ElementRef<'a>> {
    scraper::Selector::parse(css)
        .map(|s| node.select(&s).collect())
        .unwrap_or_default()
}

pub(crate) fn text_of(node: &scraper::ElementRef, css: &str) -> String {
    select_in(node, css)
        .first()
        .map(|n| n.text().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// Search hub: tries the configured provider order per search kind, caches results in Redis.
pub struct SearchHub {
    cfg: SettingsHandle,
    cache: Cache,
    providers: Vec<Arc<dyn SearchProvider>>,
}

impl SearchHub {
    pub fn new(http: &Client, cfg: SettingsHandle, cache: Cache) -> Self {
        let providers: Vec<Arc<dyn SearchProvider>> = vec![
            Arc::new(brave::Brave::new(http, cfg.clone())),
            Arc::new(ddg::DuckDuckGo::new(http)),
            Arc::new(searxng::Searxng::new(http, cfg.clone())),
            Arc::new(html_scrape::HtmlScrape::new(http, cfg.clone())),
            Arc::new(exa::Exa::new(http, cfg.clone())),
            Arc::new(tavily::Tavily::new(http, cfg.clone())),
            Arc::new(firecrawl::Firecrawl::new(http, cfg.clone())),
            Arc::new(agent_reach::AgentReach(cfg.clone())),
        ];
        Self {
            cfg,
            cache,
            providers,
        }
    }

    pub fn provider_names(&self) -> Vec<&'static str> {
        self.providers.iter().map(|p| p.name()).collect()
    }

    /// Redis-backed so repeated / hot queries never touch the upstream engines.
    pub async fn run(&self, kind: SearchKind, q: &mut SearchQuery) -> SearchResponse {
        self.run_tracked(kind, q).await.0
    }

    pub async fn run_tracked(
        &self,
        kind: SearchKind,
        q: &mut SearchQuery,
    ) -> (SearchResponse, SearchOutcome) {
        let cfg = self.cfg.get();
        q.kind = kind;
        let key = Self::cache_key(&cfg, q);
        if let Some(hit) = self.cache.get_json::<SearchResponse>(&key).await {
            return (hit, SearchOutcome::Completed);
        }
        let (response, outcome) = self.run_uncached(kind, q, &cfg).await;
        if !response.results.is_empty() && cfg.search_cache_ttl_secs > 0 {
            self.cache
                .set_json(&key, &response, cfg.search_cache_ttl_secs)
                .await;
        }
        (response, outcome)
    }

    /// Providers are tried in configured order; the first non-empty answer wins.
    async fn run_uncached(
        &self,
        kind: SearchKind,
        q: &SearchQuery,
        cfg: &Config,
    ) -> (SearchResponse, SearchOutcome) {
        let mut outcome = SearchOutcome::Unavailable;
        for name in cfg.search_order_for(kind) {
            let Some(provider) = self.providers.iter().find(|p| p.name() == name) else {
                tracing::warn!(provider = name, "unknown search provider in order list");
                continue;
            };
            if !provider.supports(kind) {
                continue;
            }
            if !cfg.provider_enabled(&name) || !configured(cfg, &name) {
                continue;
            }
            outcome = outcome.max(SearchOutcome::Failed);
            let budget = std::time::Duration::from_secs(cfg.request_timeout_secs.clamp(1, 60));
            match tokio::time::timeout(budget, provider.search(q)).await {
                Ok(Ok(mut resp)) => {
                    outcome = SearchOutcome::Completed;
                    if matches!(kind, SearchKind::Web | SearchKind::News) {
                        let mut seen = HashSet::new();
                        resp.results.retain(|hit| {
                            crate::fetch::public_http_url(&hit.url).is_some()
                                && seen.insert(crate::fetch::page_key(&hit.url))
                        });
                    }
                    if !resp.results.is_empty() {
                        for hit in &mut resp.results {
                            hit.provider = Some(name.clone());
                        }
                        return (resp, outcome);
                    }
                }
                Ok(Err(e)) => {
                    tracing::warn!(provider = name, status = e.status, error = %e.message, "search provider failed")
                }
                Err(_) => tracing::warn!(provider = name, "search timed out"),
            }
        }
        (
            SearchResponse {
                provider: "none".into(),
                ..Default::default()
            },
            outcome,
        )
    }

    fn cache_key(cfg: &Config, q: &SearchQuery) -> String {
        // The provider order is part of the key: changing it must not keep serving
        // the previous engine's hits for the rest of `SEARCH_CACHE_TTL`.
        let eligible = cfg
            .search_order_for(q.kind)
            .into_iter()
            .filter(|name| cfg.provider_enabled(name) && configured(cfg, name))
            .collect::<Vec<_>>();
        let raw = format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            q.kind.as_str(),
            q.query,
            q.num_results,
            q.country.as_deref().unwrap_or(""),
            q.language.as_deref().unwrap_or(""),
            q.freshness.as_deref().unwrap_or(""),
            q.site.as_deref().unwrap_or(""),
            q.page.unwrap_or(1),
            eligible.join(","),
            cfg.enabled_providers.join(","),
        );
        format!("search:v2:{}:{}", q.kind.as_str(), crate::cache::hex(&raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_cache_key_follows_the_provider_order() {
        let mut cfg = crate::config::Config::defaults(&std::path::PathBuf::from("/tmp/libra-test"));
        let q = SearchQuery {
            query: "who won".into(),
            kind: SearchKind::Web,
            num_results: 8,
            country: None,
            language: None,
            freshness: None,
            safe_search: false,
            site: None,
            page: None,
        };
        let before = SearchHub::cache_key(&cfg, &q);
        cfg.search_order_web = vec!["brave".into(), "searxng".into()];
        let after = SearchHub::cache_key(&cfg, &q);
        assert_ne!(
            before, after,
            "a changed provider order must not hit the previous engine's hits"
        );
        // The same order and query stay stable, so hits are still shared.
        assert_eq!(after, SearchHub::cache_key(&cfg, &q));
    }
}
