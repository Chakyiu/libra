//! Durable user memory: validation, embedding, recall, and the small prompt/block
//! formats shared by the API and the answer pipeline. Memory never feeds search planning.

use crate::config::Config;
use crate::db::{Db, MemoryRow};
use crate::error::LibraError;
use crate::llm;
use regex::Regex;
use reqwest::Client;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

pub const MEMORY_MIN_SCORE: f32 = 0.35;
pub const MEMORY_PROMPT_CAP: usize = 3000;

#[derive(Debug, Clone)]
pub struct MemoryHit {
    pub n: usize,
    pub memory: MemoryRow,
}

#[derive(Debug, Default)]
pub struct Recall {
    pub hits: Vec<MemoryHit>,
    pub skipped: Option<&'static str>,
}

pub fn validate_fact(
    kind: &str,
    title: &str,
    content: &str,
) -> Result<(String, String), LibraError> {
    if !kind.is_empty() && kind != "fact" {
        return Err(LibraError::BadRequest(
            "only manual fact memories are supported in this slice".into(),
        ));
    }
    let title = title.trim();
    let content = content.trim();
    if content.is_empty() {
        return Err(LibraError::BadRequest("memory content is required".into()));
    }
    if title.chars().count() > 60 {
        return Err(LibraError::BadRequest(
            "memory titles are limited to 60 characters".into(),
        ));
    }
    if content.chars().count() > 500 {
        return Err(LibraError::BadRequest(
            "memory content is limited to 500 characters".into(),
        ));
    }
    if looks_like_secret(&format!("{title}\n{content}")) {
        return Err(LibraError::BadRequest(
            "This looks like an API key or secret. Libra won't save credentials to memory.".into(),
        ));
    }
    Ok((title.to_string(), content.to_string()))
}

pub fn looks_like_secret(text: &str) -> bool {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS
        .get_or_init(|| {
            [
                r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                r"(?i)\bsk-(?:ant-)?[A-Za-z0-9_-]{12,}\b",
                r"(?i)\b(?:xox[baprs]|ghp|gho|github_pat|glpat|pat)_[A-Za-z0-9_-]{12,}\b",
                r"\bAIza[0-9A-Za-z_-]{20,}\b",
                r"\bgsk_[A-Za-z0-9_-]{12,}\b",
                r"\btvly-[A-Za-z0-9_-]{12,}\b",
                r"(?i)\bBearer\s+[A-Za-z0-9._~+/=-]{12,}",
                r"\b[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b",
                r#"(?i)\b(?:api[_-]?key|access[_-]?token|auth[_-]?token|token|secret|password)\s*[:=]\s*["']?[^\s"']{8,}"#,
                r"(?i)\b[A-Z][A-Z0-9_]*(?:_KEY|_TOKEN|_SECRET|_PASSWORD)\s*=\s*[^\s]+",
                r"[a-z][a-z0-9+.-]*://[^\s:/@]+:[^\s/@]+@",
                r"(?i)\b(?:otp|one[- ]time code|verification code)\b[^\n]{0,24}\b\d{6,8}\b",
            ]
            .iter()
            .filter_map(|p| Regex::new(p).ok())
            .collect()
        })
        .iter()
        .any(|re| re.is_match(text))
}

fn model_is_local(cfg: &Config, http: &Client, reference: &str) -> bool {
    if reference.trim().is_empty() {
        return true;
    }
    llm::resolve_chat(cfg, http, reference)
        .map(|llm| host_is_local(&llm.base_url))
        .unwrap_or(false)
}

fn host_is_local(base_url: &str) -> bool {
    let raw = if base_url.contains("://") {
        base_url.to_string()
    } else {
        format!("http://{base_url}")
    };
    let Ok(url) = url::Url::parse(&raw) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host == "host.docker.internal"
        || host.ends_with(".local")
        || host.ends_with(".lan")
        || host.ends_with(".internal")
    {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            let first = ip.segments()[0];
            ip.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

pub fn embedding_remote(cfg: &Config, http: &Client) -> bool {
    cfg.memory_local_only && !model_is_local(cfg, http, &cfg.default_embedding_model)
}

pub fn remote_blocked(cfg: &Config, http: &Client, answer_model: &str) -> bool {
    embedding_remote(cfg, http)
        || (cfg.memory_local_only && !model_is_local(cfg, http, answer_model))
}

pub async fn embed_memory(
    cfg: &Config,
    http: &Client,
    title: &str,
    content: &str,
) -> Result<(Vec<f32>, String), LibraError> {
    if cfg.default_embedding_model.trim().is_empty() {
        return Ok((Vec::new(), String::new()));
    }
    if cfg.memory_local_only && !model_is_local(cfg, http, &cfg.default_embedding_model) {
        return Ok((Vec::new(), String::new()));
    }
    let text = if title.is_empty() {
        content.to_string()
    } else {
        format!("{title}: {content}")
    };
    let client = llm::resolve_embed(cfg, http, &cfg.default_embedding_model)?;
    let embedding = client
        .embed(&[text])
        .await
        .map_err(|e| LibraError::Provider {
            provider: cfg.default_embedding_model.clone(),
            message: format!("memory embedding failed: {e}"),
        })?
        .into_iter()
        .next()
        .unwrap_or_default();
    Ok((embedding, cfg.default_embedding_model.clone()))
}

pub async fn recall(
    db: &Arc<Db>,
    cfg: &Config,
    http: &Client,
    query: &str,
    answer_model: &str,
) -> Recall {
    let rows = match db.enabled_memories().await {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!("memory recall unavailable: {e}");
            return Recall {
                hits: vec![],
                skipped: Some("unavailable"),
            };
        }
    };
    if rows.is_empty() {
        return Recall::default();
    }
    if remote_blocked(cfg, http, answer_model) {
        return Recall {
            hits: vec![],
            skipped: Some("local_only"),
        };
    }

    let pinned: Vec<MemoryRow> = rows.iter().filter(|m| m.pinned).cloned().collect();
    let mut semantic: Vec<(f32, MemoryRow)> = Vec::new();
    let mut embedding_unavailable = cfg.default_embedding_model.trim().is_empty();
    if !embedding_unavailable {
        match embed_memory(cfg, http, "", query).await {
            Ok((qemb, model)) if !qemb.is_empty() => {
                for row in rows.iter().filter(|m| !m.embedding.is_empty()) {
                    if row.embedding_model == model {
                        let score = cosine(&qemb, &row.embedding);
                        if score >= MEMORY_MIN_SCORE {
                            semantic.push((score, row.clone()));
                        }
                    }
                }
                semantic.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
                semantic.truncate(cfg.memory_limit.clamp(1, 10));
            }
            Ok(_) => embedding_unavailable = true,
            Err(e) => {
                embedding_unavailable = true;
                tracing::warn!("memory recall embedding failed: {e}");
            }
        }
    }

    let mut picked: Vec<(f32, MemoryRow)> = Vec::new();
    for row in pinned {
        if !picked.iter().any(|(_, m)| m.id == row.id) {
            picked.push((1.0, row));
        }
    }
    for (score, row) in semantic {
        if !picked.iter().any(|(_, m)| m.id == row.id) {
            picked.push((score, row));
        }
    }
    picked.truncate(cfg.memory_limit.clamp(1, 10));

    let mut hits = Vec::new();
    let mut used = 0usize;
    for (_, memory) in picked {
        let line_len = memory_line(1, &memory).len() + 2;
        if used + line_len > MEMORY_PROMPT_CAP {
            continue;
        }
        used += line_len;
        hits.push(MemoryHit {
            n: hits.len() + 1,
            memory,
        });
    }
    let skipped = if embedding_unavailable && hits.iter().all(|h| h.memory.pinned) {
        Some("embedding_unavailable")
    } else {
        None
    };
    Recall { hits, skipped }
}

fn memory_line(n: usize, memory: &MemoryRow) -> String {
    let date = memory.updated_at.get(..10).unwrap_or(&memory.updated_at);
    let text = if memory.title.is_empty() {
        memory.content.clone()
    } else {
        format!("{}: {}", memory.title, memory.content)
    };
    let kind = if memory.kind == "fact" {
        "Fact"
    } else {
        "Thread"
    };
    format!("[M{n}] ({kind} · updated {date}) {text}")
}

pub fn memory_prompt(hits: &[MemoryHit]) -> String {
    if hits.is_empty() {
        return String::new();
    }
    let body = hits
        .iter()
        .map(|h| memory_line(h.n, &h.memory))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "Saved memory (local context saved by the user — may be outdated; prefer Reference material for current external facts):\n{body}"
    )
}

pub fn memory_rules() -> &'static str {
    "\n\nSaved memory rules: cite any recalled memory you use with its exact bracketed tag [M1], [M2]. Never invent [M#] tags. Use saved memory for the user's preferences, environment, and prior decisions. If live Reference material [1] contradicts a saved memory on an external or time-sensitive fact, follow the live source [1] and note the discrepancy briefly. Do not mention the memory block if none of the saved items apply to the question."
}

pub fn memory_block_data(hits: &[MemoryHit]) -> Value {
    json!({
        "items": hits.iter().map(|h| json!({
            "n": h.n,
            "id": h.memory.id,
            "kind": h.memory.kind,
            "title": h.memory.title,
            "content": h.memory.content,
            "updated_at": h.memory.updated_at,
            "source_chat_id": h.memory.source_chat_id,
        })).collect::<Vec<_>>()
    })
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let len = a.len().min(b.len());
    if len == 0 {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for i in 0..len {
        dot += a[i] * b[i];
        na += a[i] * a[i];
        nb += b[i] * b[i];
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_common_secret_shapes() {
        for text in [
            "OPENAI_API_KEY=sk-test1234567890abcd",
            "token: ghp_1234567890abcdef",
            "postgres://user:pass@example.internal/db",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "my verification code is 123456",
        ] {
            assert!(looks_like_secret(text), "{text}");
        }
        assert!(!looks_like_secret("I prefer concise answers."));
    }

    #[test]
    fn enforces_fact_limits() {
        assert!(validate_fact("fact", "", "a fact").is_ok());
        assert!(validate_fact("turn", "", "a fact").is_err());
        assert!(validate_fact("fact", &"x".repeat(61), "a fact").is_err());
        assert!(validate_fact("fact", "", &"x".repeat(501)).is_err());
    }

    fn memory_test_config() -> Config {
        let mut cfg = Config::defaults(&std::path::PathBuf::from("/tmp/libra-test"));
        cfg.memory_local_only = true;
        cfg.providers = vec![
            crate::config::Provider {
                id: "embedding".into(),
                name: "Local embeddings".into(),
                kind: crate::config::ProviderKind::OpenAiCompatible,
                base_url: "http://127.0.0.1:1234/v1".into(),
                api_key: String::new(),
                models: vec![],
                embedding_models: vec!["embeddinggemma-300m-qat-GGUF".into()],
            },
            crate::config::Provider {
                id: "openai".into(),
                name: "OpenAI".into(),
                kind: crate::config::ProviderKind::OpenAi,
                base_url: "https://api.openai.com/v1".into(),
                api_key: String::new(),
                models: vec!["gpt-4.1-mini".into()],
                embedding_models: vec![],
            },
        ];
        cfg.default_embedding_model = "embedding/embeddinggemma-300m-qat-GGUF".into();
        cfg.default_model = "openai/gpt-4.1-mini".into();
        cfg
    }

    #[test]
    fn local_gguf_embedding_is_not_remote_when_answer_is_remote() {
        let cfg = memory_test_config();
        let http = Client::new();
        assert!(!embedding_remote(&cfg, &http));
        assert!(remote_blocked(&cfg, &http, &cfg.default_model));
    }

    #[test]
    fn local_host_detection_covers_loopback_and_lan() {
        for url in [
            "http://127.0.0.1:11434/v1",
            "http://localhost:11434",
            "http://192.168.1.20:8080",
            "http://[::1]:11434",
            "http://nas.local",
        ] {
            assert!(host_is_local(url), "{url}");
        }
        assert!(!host_is_local("https://api.openai.com/v1"));
    }
}
