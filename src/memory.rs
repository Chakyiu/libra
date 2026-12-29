//! Durable user memory: extraction, validation, embedding, recall, and the small prompt/block
//! formats shared by the API and the answer pipeline. Memory never feeds search planning.

use crate::config::Config;
use crate::db::{Db, MemoryRow};
use crate::error::LibraError;
use crate::{llm, prompts};
use regex::Regex;
use reqwest::Client;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

pub const MEMORY_MIN_SCORE: f32 = 0.35;
pub const MEMORY_PROMPT_CAP: usize = 3000;
const TITLE_LIMIT: usize = 60;
const CONTENT_LIMIT: usize = 500;
const MATCH_SCORE: f32 = 0.90;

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
            "only fact memories can be created manually".into(),
        ));
    }
    validate_text(title, content)
}

pub fn validate_text(title: &str, content: &str) -> Result<(String, String), LibraError> {
    let title = title.trim();
    let content = content.trim();
    if content.is_empty() {
        return Err(LibraError::BadRequest("memory content is required".into()));
    }
    if title.chars().count() > TITLE_LIMIT {
        return Err(LibraError::BadRequest(
            "memory titles are limited to 60 characters".into(),
        ));
    }
    if content.chars().count() > CONTENT_LIMIT {
        return Err(LibraError::BadRequest(
            "memory content is limited to 500 characters".into(),
        ));
    }
    // Quick add splits "Title: content" at the first colon. Check that original
    // shape too, so splitting a credential label from its value cannot hide it.
    if looks_like_secret(&format!("{title}\n{content}"))
        || looks_like_secret(&format!("{title}:{content}"))
    {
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

pub struct CompletedTurn<'a> {
    pub chat_id: &'a str,
    pub message_id: &'a str,
    pub query: &'a str,
    pub answer: &'a str,
    pub memory_revision: u64,
}

struct Summary<'a> {
    id: &'a str,
    title: String,
    content: String,
}

fn parse_summary(item: &Value) -> Option<Summary<'_>> {
    if !matches!(item["action"].as_str()?, "save" | "update") {
        return None;
    }
    let title = item["title"].as_str()?.trim();
    let content = item["content"].as_str()?.trim();
    // Check before truncation too: cutting off the end of a credential could hide it.
    if title.is_empty() || looks_like_secret(title) || looks_like_secret(content) {
        return None;
    }
    let (title, content) = validate_text(
        &title.chars().take(TITLE_LIMIT).collect::<String>(),
        &content.chars().take(CONTENT_LIMIT).collect::<String>(),
    )
    .ok()?;
    Some(Summary {
        id: item["id"].as_str().unwrap_or_default().trim(),
        title,
        content,
    })
}

fn semantic_match(rows: &[MemoryRow], embedding: &[f32], model: &str) -> Option<usize> {
    if embedding.is_empty() {
        return None;
    }
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.embedding_model == model && row.embedding.len() == embedding.len())
        .map(|(i, row)| (i, cosine(embedding, &row.embedding)))
        .filter(|(_, score)| *score >= MATCH_SCORE)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Ask the resolved light model only after the answer is stored. Its actual host matters:
/// an unset light model can fall back to the answer model, including a remote one.
pub async fn extract(
    db: &Db,
    cfg: &Config,
    light: &llm::Llm,
    turn: CompletedTurn<'_>,
) -> anyhow::Result<()> {
    if !cfg.memory_enabled
        || (cfg.memory_local_only && !host_is_local(&light.base_url))
        || turn.answer.trim().is_empty()
        || looks_like_secret(turn.query)
        || looks_like_secret(turn.answer)
        || db.memory_revision().await != turn.memory_revision
    {
        return Ok(());
    }

    // Include paused rows for matching, never for answer recall.
    let mut rows = db
        .list_memories("", "", "", &cfg.default_embedding_model)
        .await?;
    let input = json!({
        "query": turn.query,
        "answer": turn.answer.chars().take(1500).collect::<String>(),
        "existing": rows.iter().map(|m| json!({
            "id": m.id, "kind": m.kind, "title": m.title, "content": m.content,
        })).collect::<Vec<_>>(),
    });
    let output = light
        .json_call(
            prompts::EXTRACT_MEMORY_SYSTEM,
            &input.to_string(),
            Some(2048),
        )
        .await?;
    let Some(items) = output["memories"].as_array() else {
        return Ok(());
    };
    for Summary { id, title, content } in items.iter().filter_map(parse_summary).take(3) {
        let key = title.to_lowercase();
        let mut matched = rows.iter().position(|m| m.id == id).or_else(|| {
            rows.iter()
                .position(|m| m.title.trim().to_lowercase() == key)
        });
        let changed = matched.is_none_or(|i| rows[i].title != title || rows[i].content != content);
        let replacement = if changed {
            let (embedding, model) = embed_memory(cfg, &light.http, &title, &content).await?;
            if matched.is_none() {
                matched = semantic_match(&rows, &embedding, &model);
            }
            Some((embedding, model))
        } else {
            None
        };
        let now = cfg.now();
        let mut row = matched
            .map(|i| rows.swap_remove(i))
            .unwrap_or_else(|| MemoryRow::new("auto", now.clone()));
        row.title = title;
        row.content = content;
        row.source_chat_id = turn.chat_id.into();
        row.source_message_id = turn.message_id.into();
        row.updated_at = now;
        if let Some((embedding, model)) = replacement {
            row.embedding = embedding;
            row.embedding_model = model;
        }
        db.save_extracted_memory(&row, turn.memory_revision).await?;
        // A second proposal in the same response must also match the just-saved row.
        rows.push(row);
    }
    Ok(())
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
    let kind = match memory.kind.as_str() {
        "fact" => "Fact",
        "auto" => "Summary",
        _ => "Thread",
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
        "Saved memory (manual facts and automatic summaries — may be outdated; prefer the current request and Reference material for current external facts):\n{body}"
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
        assert!(validate_fact("auto", "", "a fact").is_err());
        assert!(validate_fact("turn", "", "a fact").is_err());
        assert!(validate_fact("fact", &"x".repeat(61), "a fact").is_err());
        assert!(validate_fact("fact", "", &"x".repeat(501)).is_err());
    }

    #[test]
    fn summary_limits_are_unicode_safe_and_never_hide_a_secret() {
        let mut item = json!({"action":"save","title":"語".repeat(61),"content":"文".repeat(501)});
        let summary = parse_summary(&item).unwrap();
        assert_eq!(summary.title, "語".repeat(60));
        assert_eq!(summary.content, "文".repeat(500));
        item["action"] = json!("delete");
        assert!(parse_summary(&item).is_none());
        item["action"] = json!("update");
        item["content"] = json!(format!("{} password=notarealcredential", "文".repeat(502)));
        assert!(parse_summary(&item).is_none());
        item["content"] = json!("Prefers metric.");
        item["title"] = json!("token: ghp_1234567890abcdef");
        assert!(parse_summary(&item).is_none());
    }

    #[test]
    fn summary_match_requires_a_close_vector_in_the_same_space() {
        let mut row = MemoryRow::new("auto", "t1".into());
        row.embedding_model = "active".into();
        row.embedding = vec![0.95, 0.3];
        let mut best = row.clone();
        best.embedding = vec![1.0, 0.0];
        let mut stale = best.clone();
        stale.embedding_model = "old".into();
        let rows = [row, best, stale];
        assert_eq!(semantic_match(&rows, &[1.0, 0.0], "active"), Some(1));
        assert_eq!(semantic_match(&rows, &[0.0, 1.0], "active"), None);
        assert_eq!(semantic_match(&rows, &[1.0], "active"), None);
        assert_eq!(semantic_match(&rows, &[], "active"), None);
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

    #[tokio::test]
    async fn local_only_skips_remote_extraction_and_embedding_independently() {
        let mut cfg = memory_test_config();
        cfg.providers[1].base_url = "https://remote.invalid/v1".into();
        let http = Client::new();
        let db = Db::connect("sqlite::memory:").await.unwrap();
        let remote = llm::resolve_chat(&cfg, &http, &cfg.default_model).unwrap();
        let turn = CompletedTurn {
            chat_id: "c",
            message_id: "a",
            query: "I prefer concise answers.",
            answer: "Sure.",
            memory_revision: db.memory_revision().await,
        };
        extract(&db, &cfg, &remote, turn).await.unwrap();
        cfg.default_embedding_model = cfg.default_model.clone();
        let (embedding, model) = embed_memory(&cfg, &http, "Tone", "Be concise.")
            .await
            .unwrap();
        assert!(embedding.is_empty() && model.is_empty());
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
