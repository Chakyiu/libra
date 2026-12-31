//! Agent-Reach v1.6.3, JSON schema 1. Never use automatic URL dispatch: it
//! includes channels that can launch a browser or reuse a logged-in session.
use super::{SearchKind, SearchProvider, SearchQuery, SearchResponse, SearchResult, merge_buckets};
use crate::config::SettingsHandle;
use crate::error::ProviderError;
use crate::fetch::public_http_url;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Semaphore;
use url::Url;

pub const NAME: &str = "agent-reach";
const CHANNELS: [&str; 5] = ["web", "youtube", "github", "v2ex", "bilibili"];
const MAX_BYTES: u64 = 1024 * 1024;
static SLOTS: Semaphore = Semaphore::const_new(8);

pub struct AgentReach(pub SettingsHandle);

// Only report "missing" if no PATH entry exists. A broken interpreter,
// permissions error, timeout or incompatible CLI is an indeterminate check.
pub fn missing(bin: &str) -> bool {
    let path = Path::new(bin);
    if path.components().count() > 1 {
        return matches!(path.try_exists(), Ok(false));
    }
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).all(|dir| {
        let candidate = dir.join(bin);
        #[cfg(windows)]
        let candidate = candidate.with_extension("exe");
        matches!(candidate.try_exists(), Ok(false))
    })
}

pub async fn availability(bin: &str) -> &'static str {
    if missing(bin) {
        return "missing";
    }
    let mut args = vec!["channels"];
    args.extend(CHANNELS);
    if let Some(doc) = invoke(bin, &args, 4).await
        && let Some(channels) = doc["channels"].as_array()
        && CHANNELS
            .iter()
            .all(|name| channels.iter().any(|c| c["name"] == *name))
    {
        return "ready";
    }
    "unknown"
}

// The CLI can have yt-dlp or bili descendants. Stop the group too on timeout,
// oversized output or a dropped ask future.
#[cfg(unix)]
struct ProcessGroup(Option<rustix::process::Pid>);

#[cfg(unix)]
impl Drop for ProcessGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

async fn invoke(bin: &str, args: &[&str], seconds: u64) -> Option<Value> {
    tokio::time::timeout(Duration::from_secs(seconds), async {
        let _slot = SLOTS.acquire().await.ok()?;
        let home = tempfile::tempdir().ok()?;
        // Agent-Reach refuses symlinks in its state path (macOS /var -> /private/var).
        let dir = home.path().canonicalize().ok()?;
        let mut cmd = Command::new(bin);
        // No server tokens, inherited login, user configuration or browser profile.
        cmd.env_clear()
            .env("PATH", std::env::var_os("PATH")?)
            .env("HOME", &dir)
            .env("USERPROFILE", &dir)
            .env("PYTHONUTF8", "1")
            .current_dir(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().ok()?;
        #[cfg(unix)]
        let mut group = ProcessGroup(
            child
                .id()
                .and_then(|id| rustix::process::Pid::from_raw(id as i32)),
        );
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let status = child.wait().await.ok()?;
        #[cfg(unix)]
        {
            group.0 = None;
        }
        if !status.success() {
            return None;
        }
        let doc: Value = serde_json::from_slice(&bytes).ok()?;
        (doc["schema_version"] == 1 && doc["ok"] == true).then_some(doc)
    })
    .await
    .ok()?
}

async fn action(
    bin: &str,
    channel: &str,
    target: &str,
    limit: Option<usize>,
    seconds: u64,
) -> Option<Vec<Value>> {
    let verb = if limit.is_some() { "search" } else { "read" };
    let timeout = (seconds - 1).to_string();
    let mut args = vec![channel, verb, "--timeout", &timeout];
    if channel == "github" {
        args.extend(["--backend", "github-api"]);
    }
    let count;
    if let Some(limit) = limit {
        count = limit.to_string();
        args.extend(["--limit", &count]);
    }
    args.extend(["--", target]);
    let mut doc = invoke(bin, &args, seconds).await?;
    if doc["channel"] != channel || doc["action"] != verb || !doc["error"].is_null() {
        return None;
    }
    Some(std::mem::take(doc["items"].as_array_mut()?))
}

// Validate channel-specific destinations before invoking a specialist reader.
// Generic web reads are handled remotely by Jina/Exa, not by a local browser.
fn destination(channel: &str, raw: &str) -> Option<String> {
    public_http_url(raw)?;
    let url = Url::parse(raw).ok()?;
    let host = url
        .host_str()?
        .trim_end_matches('.')
        .trim_start_matches("www.");
    let path = url.path();
    let valid = match channel {
        "web" => !matches!(
            host,
            "r.jina.ai" | "s.jina.ai" | "mcp.exa.ai" | "agent-reach.ai"
        ),
        "youtube" => {
            host == "youtube.com"
                && path == "/watch"
                && url.query_pairs().any(|(k, v)| {
                    k == "v"
                        && v.len() == 11
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                })
        }
        "github" => host == "github.com",
        "v2ex" => {
            host == "v2ex.com"
                && path
                    .strip_prefix("/t/")
                    .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        }
        "bilibili" => host == "bilibili.com" && path.starts_with("/video/BV"),
        _ => false,
    };
    // Keep fragment links on discoveries; plan_reads removes them for the network.
    (valid && (channel == "web" || url.port().is_none())).then(|| url.to_string())
}

fn field(item: &Value, key: &str, max: usize) -> String {
    // A successful item can still contain a reader banner or a local artifact
    // path. Exclude those lines from previews and the text given to the writer.
    static INTERNAL: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)file://|https?://(?:www\.)?(?:[rs]\.jina\.ai|mcp\.exa\.ai|agent-reach\.ai)\b|(?:^|\s)(?:/(?:Users|home|private|tmp|var/folders)/|[a-z]:\\Users\\)",
        )
        .unwrap()
    });
    let text = item[key].as_str().unwrap_or_default().trim();
    let out: String = text
        .split_inclusive('\n')
        .filter(|line| !INTERNAL.is_match(line))
        .flat_map(str::chars)
        .take(max)
        .collect();
    out.trim().to_owned()
}

async fn discover(bin: &str, lane: &str, query: &str, limit: usize) -> Option<Vec<SearchResult>> {
    // V2EX has `read` but no keyword search. Give it a dedicated topic-only
    // web query and reject off-site/non-topic hits; never relabel general web hits.
    let scoped;
    let (channel, query) = if lane == "v2ex" {
        scoped = format!("site:v2ex.com/t/ {query}");
        ("web", scoped.as_str())
    } else {
        (lane, query)
    };
    let items = action(bin, channel, query, Some(limit), 12).await?;
    let results = items
        .iter()
        .filter_map(|item| {
            let url = destination(lane, item["url"].as_str()?)?;
            let title = field(item, "title", 300);
            let snippet = field(item, "text", 1200)
                .lines()
                .map(|s| s.trim_start_matches('#').trim())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if title.is_empty() && snippet.is_empty() {
                return None;
            }
            Some(SearchResult {
                url,
                title,
                snippet,
                source: NAME.into(),
                channel: Some(lane.into()),
                published_at: item["published_at"]
                    .as_str()
                    .map(|_| field(item, "published_at", 64)),
                ..Default::default()
            })
        })
        .take(limit)
        .collect();
    Some(results)
}

impl SearchProvider for AgentReach {
    fn name(&self) -> &'static str {
        NAME
    }
    fn supports(&self, kind: SearchKind) -> bool {
        kind == SearchKind::Web
    }

    fn search<'a>(
        &'a self,
        q: &'a SearchQuery,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<SearchResponse, ProviderError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let cfg = self.0.get();
            let limit = q.num_results.clamp(1, 50);
            let query = q.query.trim();
            if query.is_empty() || query.len() > 4096 || query.starts_with('-') {
                return Err(failed());
            }
            let lanes: Vec<_> = futures_util::future::join_all(
                CHANNELS.map(|lane| discover(&cfg.agent_reach_bin, lane, query, limit.min(10))),
            )
            .await
            .into_iter()
            .flatten()
            .collect();
            if lanes.is_empty() {
                return Err(failed());
            }
            let mut results = merge_buckets(&lanes);
            results.truncate(limit);
            Ok(SearchResponse {
                provider: NAME.into(),
                results,
                ..Default::default()
            })
        })
    }
}

fn failed() -> ProviderError {
    ProviderError {
        provider: NAME.into(),
        status: 0,
        message: "public search failed".into(),
    }
}

pub async fn read(bin: &str, channel: &str, url: &str, seconds: usize) -> Option<String> {
    let url = destination(channel, url)?;
    let items = action(bin, channel, &url, None, seconds.clamp(5, 60) as u64).await?;
    let item = items.first()?;
    let text = field(item, "text", 6000);
    if text.is_empty() {
        return None;
    }
    if matches!(channel, "youtube" | "bilibili") {
        return Some(format!(
            "Video description by {} (metadata only):\n{text}",
            field(item, "author", 120)
        ));
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_public_original_and_channel_specific() {
        for bad in [
            "file:///private/notes",
            "javascript:fetch()",
            "https://user:pw@public.example/",
            "http://[::1]",
            "http://169.254.169.254/latest",
            "https://localhost/admin",
            "https://r.jina.ai/https://example.org",
            "https://agent-reach.ai/?utm_source=cli",
        ] {
            assert!(destination("web", bad).is_none(), "{bad}");
        }
        assert!(destination("github", "https://github.com.example/owner/repo").is_none());
        assert!(destination("youtube", "https://example.com/watch?v=abcdefghijk").is_none());
        assert!(destination("v2ex", "https://www.v2ex.com/member/123").is_none());
        assert!(destination("unknown", "https://example.com/").is_none());
        let anchor = "https://example.com/docs#faq";
        assert_eq!(destination("web", anchor).as_deref(), Some(anchor));
        let item = serde_json::json!({"text": "Page\nhttps://r.jina.ai/https://example.com\nSaved to /private/tmp/tool.txt\nBody"});
        assert_eq!(field(&item, "text", 1200), "Page\nBody");
        assert!(destination("bilibili", "https://www.bilibili.com/video/BV1xx411c7mD").is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn schema_one_argv_partial_failure_and_no_diagnostics() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent-reach");
        let bin = path.to_str().unwrap();
        assert_eq!(availability(bin).await, "missing");
        // A test fixture, never used as a production capability probe.
        std::fs::write(&path, r#"#!/bin/sh
test "$HOME" = "$PWD" || exit 1
echo 'private stderr' >&2
case "$1 $2" in
  'channels web') echo '{"schema_version":1,"ok":true,"channels":[{"name":"web"},{"name":"youtube"},{"name":"github"},{"name":"v2ex"},{"name":"bilibili"}]}' ;;
  'web search')
    test "$7" = '--' && test "$#" = 8 || exit 1
    case "$8" in
      'site:v2ex.com/t/ rust; $(exit 2)') url=https://www.v2ex.com/t/1 ;;
      'rust; $(exit 2)') url=https://example.org/ ;;
      *) exit 1 ;;
    esac
    echo '{"schema_version":1,"ok":true,"channel":"web","action":"search","items":[{"title":"Public","url":"'"$url"'","text":"description","raw":{"secret":"/private/raw"}},{"url":"http://localhost/admin","title":"Internal"}]}' ;;
  'github search')
    test "$5" = '--backend' && test "$6" = 'github-api' || exit 1
    echo '{"schema_version":1,"ok":true,"channel":"github","action":"search","items":[{"title":"Repo","url":"https://github.com/example/repo","text":"project"}]}' ;;
  'v2ex read') echo '{"schema_version":1,"ok":true,"channel":"v2ex","action":"read","items":[{"text":"Public discussion"}]}' ;;
  *) echo '{"schema_version":1,"ok":false,"error":{"message":"private error"}}' ;;
esac
"#).unwrap();
        assert_eq!(availability(bin).await, "unknown");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(availability(bin).await, "ready");
        let mut cfg = crate::config::Config::defaults(dir.path());
        cfg.agent_reach_bin = bin.into();
        cfg.enabled_providers = vec![NAME.into(), "searxng".into()];
        cfg.search_order_web = cfg.enabled_providers.clone();
        let hub = super::super::SearchHub::new(
            &reqwest::Client::new(),
            SettingsHandle::new(cfg),
            crate::cache::Cache::new("", false).await,
        );
        let mut query = SearchQuery {
            query: "rust; $(exit 2)".into(),
            num_results: 5,
            ..Default::default()
        };
        let response = hub.run(SearchKind::Web, &mut query).await;
        assert_eq!(response.provider, NAME);
        assert_eq!(
            response
                .results
                .iter()
                .filter_map(|r| r.channel.as_deref())
                .collect::<Vec<_>>(),
            ["web", "github", "v2ex"]
        );
        assert!(
            response
                .results
                .iter()
                .all(|r| r.provider.as_deref() == Some(NAME))
        );
        assert!(
            !serde_json::to_string(&response)
                .unwrap()
                .contains("private")
        );
        assert_eq!(
            read(bin, "v2ex", &response.results[2].url, 5)
                .await
                .as_deref(),
            Some("Public discussion")
        );
        assert!(read(bin, "web", "https://example.org/", 5).await.is_none());
    }
}
