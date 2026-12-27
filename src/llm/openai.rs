use super::*;
use serde_json::{Value, json};

fn build_body(model: &str, req: &ChatRequest, stream: bool) -> Value {
    let mut body = json!({
        "model": model,
        "messages": req.messages.iter().map(openai_message).collect::<Vec<_>>(),
        "stream": stream,
    });
    if let Some(t) = req.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(m) = req.max_tokens {
        body["max_tokens"] = json!(m);
    }
    if req.json_mode {
        body["response_format"] = json!({ "type": "json_object" });
        // Reasoning models spend max_tokens on the trace. The JSON is then cut off
        // with finish_reason=length. These calls only need the object.
    }
    if req.json_mode || req.no_think {
        body["chat_template_kwargs"] = json!({ "enable_thinking": false });
        body["reasoning"] = json!({ "effort": "none" });
    }
    body
}

/// Drop `max_tokens` when the server's context cannot hold the requested length.
fn drop_max_tokens(body: &mut Value) -> bool {
    body.as_object_mut()
        .and_then(|o| o.remove("max_tokens"))
        .is_some()
}

/// Drop `reasoning.effort` first. Some servers reject that field and still honor
/// `enable_thinking`, which is what actually keeps the reply out of the notes.
fn drop_reasoning_field(body: &mut Value) -> bool {
    body.as_object_mut()
        .and_then(|o| o.remove("reasoning"))
        .is_some()
}

/// Drop the thinking-off flags when a server rejects them as unknown fields.
fn clear_reasoning_controls(body: &mut Value) -> bool {
    let Some(obj) = body.as_object_mut() else {
        return false;
    };
    let had = obj.contains_key("reasoning") || obj.contains_key("chat_template_kwargs");
    obj.remove("reasoning");
    obj.remove("chat_template_kwargs");
    had
}

/// Reasoning arrives beside `content` under a few different keys.
fn thought_delta(v: &Value) -> Option<String> {
    let delta = v.pointer("/choices/0/delta")?;
    for key in ["reasoning", "reasoning_content"] {
        if let Some(s) = delta.get(key).and_then(|c| c.as_str())
            && !s.is_empty()
        {
            return Some(s.to_string());
        }
    }
    let details = delta.get("reasoning_details")?.as_array()?;
    let mut out = String::new();
    for d in details {
        if let Some(t) = d.get("text").and_then(|t| t.as_str()) {
            out.push_str(t);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn request(
    http: &Client,
    base: &str,
    key: &str,
    path: &str,
    body: &Value,
) -> reqwest::RequestBuilder {
    let mut req = http.post(format!("{base}/{path}")).json(body);
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    req
}

pub fn spawn_stream(
    http: &Client,
    base: &str,
    key: &str,
    model: &str,
    req: ChatRequest,
    tx: StreamTx,
    _ollama: bool,
) -> tokio::task::JoinHandle<()> {
    let (http, base, key, model) = (
        http.clone(),
        base.to_string(),
        key.to_string(),
        model.to_string(),
    );
    tokio::spawn(async move {
        let mut body = build_body(&model, &req, true);
        let resp = request(&http, &base, &key, "chat/completions", &body)
            .send()
            .await;
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Delta::Error(format!("provider connect failed: {e}")));
                return;
            }
        };
        let resp = if resp.status().is_success() {
            resp
        } else if resp.status().as_u16() != 400 {
            let _ = tx.send(Delta::Error(read_error_body(resp).await));
            return;
        } else {
            // A 400 is often an unknown field, or max_tokens larger than the context.
            // Drop one of those and try again before failing the answer.
            // `reasoning` goes first so `enable_thinking: false` can stay.
            let mut retry = resp;
            if drop_reasoning_field(&mut body) {
                match request(&http, &base, &key, "chat/completions", &body)
                    .send()
                    .await
                {
                    Ok(next) => retry = next,
                    Err(e) => {
                        let _ = tx.send(Delta::Error(format!("provider connect failed: {e}")));
                        return;
                    }
                }
            }
            if !retry.status().is_success()
                && retry.status().as_u16() == 400
                && clear_reasoning_controls(&mut body)
            {
                match request(&http, &base, &key, "chat/completions", &body)
                    .send()
                    .await
                {
                    Ok(next) => retry = next,
                    Err(e) => {
                        let _ = tx.send(Delta::Error(format!("provider connect failed: {e}")));
                        return;
                    }
                }
            }
            if !retry.status().is_success()
                && retry.status().as_u16() == 400
                && drop_max_tokens(&mut body)
            {
                match request(&http, &base, &key, "chat/completions", &body)
                    .send()
                    .await
                {
                    Ok(next) => retry = next,
                    Err(e) => {
                        let _ = tx.send(Delta::Error(format!("provider connect failed: {e}")));
                        return;
                    }
                }
            }
            if !retry.status().is_success() {
                let _ = tx.send(Delta::Error(read_error_body(retry).await));
                return;
            }
            retry
        };
        let mut parser = sse::SseParser::new();
        let mut stream = resp.bytes_stream();
        let mut completed = false;
        let mut truncated = false;
        while let Some(chunk) = stream.next().await {
            if tx.is_closed() {
                return;
            }
            match chunk {
                Ok(bytes) => {
                    let batch = parser.push(&bytes);
                    for data in batch.data {
                        let Ok(v) = serde_json::from_str::<Value>(&data) else {
                            continue;
                        };
                        if let Some(err) = v.pointer("/error/message").and_then(|e| e.as_str()) {
                            let _ = tx.send(Delta::Error(err.to_string()));
                            return;
                        }
                        if let Some(reason) = v
                            .pointer("/choices/0/finish_reason")
                            .and_then(|c| c.as_str())
                            .filter(|s| !s.is_empty())
                        {
                            completed = true;
                            if reason == "length" {
                                truncated = true;
                            }
                        }
                        if let Some(text) = thought_delta(&v)
                            && tx.send(Delta::Thought(text)).is_err()
                        {
                            return;
                        }
                        if let Some(text) = v
                            .pointer("/choices/0/delta/content")
                            .and_then(|c| c.as_str())
                            && !text.is_empty()
                            && tx.send(Delta::Text(text.to_string())).is_err()
                        {
                            return;
                        }
                    }
                    // [DONE] is a clean end. Stop so the socket close after it
                    // is not reported as a failed body.
                    if batch.done || truncated {
                        if truncated {
                            let _ = tx.send(Delta::Truncated);
                        }
                        return;
                    }
                }
                Err(e) => {
                    if completed {
                        return;
                    }
                    let _ = tx.send(Delta::Error(format!(
                        "stream read failed: {}",
                        error_detail(&e)
                    )));
                    return;
                }
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn call(
    http: &Client,
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    messages: &[Msg],
    json_mode: bool,
    max_tokens: Option<u32>,
) -> anyhow::Result<String> {
    let mut msgs = vec![msg("system", system)];
    msgs.extend(messages.iter().cloned());
    let req = ChatRequest {
        messages: msgs,
        temperature: Some(0.0),
        max_tokens,
        json_mode,
        no_think: false,
    };
    let mut body = build_body(model, &req, false);
    let resp = request(http, base, key, "chat/completions", &body)
        .send()
        .await?;
    let v: Value = if !resp.status().is_success() {
        let status = resp.status();
        let err = read_error_body(resp).await;
        if status.as_u16() == 400 && clear_reasoning_controls(&mut body) {
            let retry = request(http, base, key, "chat/completions", &body)
                .send()
                .await?;
            if !retry.status().is_success() {
                anyhow::bail!("{}", read_error_body(retry).await);
            }
            retry.json().await?
        } else {
            anyhow::bail!("{err}");
        }
    } else {
        resp.json().await?
    };
    message_text(&v).ok_or_else(|| {
        let reason = v
            .pointer("/choices/0/finish_reason")
            .and_then(|c| c.as_str())
            .unwrap_or("unknown");
        anyhow::anyhow!("provider returned no content (finish_reason={reason})")
    })
}

/// Answer text, or the reasoning trace when a router left `content` null.
fn message_text(v: &Value) -> Option<String> {
    let content = v
        .pointer("/choices/0/message/content")
        .and_then(|c| c.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(s) = content {
        return Some(s.to_string());
    }
    for key in ["reasoning", "reasoning_content"] {
        if let Some(s) = v
            .pointer(&format!("/choices/0/message/{key}"))
            .and_then(|c| c.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s.to_string());
        }
    }
    None
}

/// Place each vector at its own `index`, so one gap in the response cannot shift
/// the rest onto the wrong chunks. A missing vector stays empty at its slot.
fn embeddings_by_index(data: &[serde_json::Value], expected: usize) -> Vec<Vec<f32>> {
    let mut out = vec![Vec::new(); expected];
    for (pos, d) in data.iter().enumerate() {
        let idx = d["index"].as_u64().map(|n| n as usize).unwrap_or(pos);
        let Some(vals) = d["embedding"].as_array() else {
            tracing::warn!("embedding response item {idx} has no vector; leaving it empty");
            continue;
        };
        if idx >= expected {
            tracing::warn!("embedding response index {idx} out of range for {expected} inputs");
            continue;
        }
        out[idx] = vals
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
    }
    out
}

pub async fn embed(
    http: &Client,
    base: &str,
    key: &str,
    model: &str,
    texts: &[String],
) -> anyhow::Result<Vec<Vec<f32>>> {
    let body = json!({ "model": model, "input": texts });
    let resp = request(http, base, key, "embeddings", &body).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("{}", read_error_body(resp).await);
    }
    let v: Value = resp.json().await?;
    let Some(data) = v["data"].as_array() else {
        anyhow::bail!(
            "unexpected embeddings response: {}",
            &v.to_string()[..v.to_string().len().min(200)]
        );
    };
    Ok(embeddings_by_index(data, texts.len()))
}

/// Ollama < 0.9 has no /v1/embeddings — use the native endpoint instead.
pub async fn ollama_embed_native(
    http: &Client,
    base: &str,
    model: &str,
    texts: &[String],
) -> anyhow::Result<Vec<Vec<f32>>> {
    let root = base.trim_end_matches("/v1").trim_end_matches('/');
    let resp = http
        .post(format!("{root}/api/embed"))
        .json(&json!({ "model": model, "input": texts }))
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("{}", read_error_body(resp).await);
    }
    let v: Value = resp.json().await?;
    let Some(arr) = v["embeddings"].as_array() else {
        anyhow::bail!("unexpected ollama embed response: {v}");
    };
    Ok(arr
        .iter()
        .filter_map(|e| {
            e.as_array().map(|vals| {
                vals.iter()
                    .filter_map(|x| x.as_f64().map(|f| f as f32))
                    .collect()
            })
        })
        .collect())
}

/// How long a `/v1/models` listing may take. Chat can stream for minutes; a
/// settings fetch that hangs that long just looks like the button is stuck.
const LIST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// True for provider kinds that speak the OpenAI chat API, including Ollama's
/// `/v1` compatibility layer.
pub fn lists_openai_models(kind: crate::config::ProviderKind) -> bool {
    matches!(
        kind,
        crate::config::ProviderKind::Ollama
            | crate::config::ProviderKind::OpenAi
            | crate::config::ProviderKind::OpenRouter
            | crate::config::ProviderKind::Custom
            | crate::config::ProviderKind::OpenAiCompatible
    )
}

/// `{base}/models`, with a trailing slash on `base` ignored.
pub fn models_endpoint(base: &str) -> Result<String, LibraError> {
    let base = base.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err(LibraError::BadRequest(
            "a provider base URL is required to list models".into(),
        ));
    }
    let url = format!("{base}/models");
    let parsed = url::Url::parse(&url).map_err(|_| {
        LibraError::BadRequest(format!("provider base URL '{base}' is not a valid URL"))
    })?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(LibraError::BadRequest(
            "provider base URL must be http or https".into(),
        ));
    }
    Ok(url)
}

/// Primary `{base}/models`, plus `{base}/v1/models` when the saved URL omitted `/v1`.
/// llama.cpp and Ollama both speak OpenAI on `/v1`; a host:port base otherwise 404s.
pub fn model_list_urls(base: &str) -> Result<Vec<String>, LibraError> {
    let primary = models_endpoint(base)?;
    let mut urls = vec![primary];
    let trimmed = base.trim().trim_end_matches('/');
    if !trimmed.ends_with("/v1") {
        let alt = models_endpoint(&format!("{trimmed}/v1"))?;
        if !urls.iter().any(|seen| seen == &alt) {
            urls.push(alt);
        }
    }
    Ok(urls)
}

/// Keep a models-list failure short enough to show in settings. HTML error
/// pages (Cloudflare 502, reverse-proxy screens) must not land in the UI.
pub fn summarize_models_error(status: reqwest::StatusCode, body: &str) -> String {
    let trimmed = body.trim();
    let lower = trimmed.to_ascii_lowercase();
    let looks_html =
        trimmed.starts_with('<') || lower.contains("<html") || lower.contains("<!doctype");
    if trimmed.is_empty() || looks_html {
        return format!("upstream {status}");
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        let msg = value
            .pointer("/error/message")
            .and_then(|v| v.as_str())
            .or_else(|| value.get("error").and_then(|v| v.as_str()))
            .or_else(|| value.get("message").and_then(|v| v.as_str()));
        if let Some(msg) = msg.map(str::trim).filter(|s| !s.is_empty()) {
            return format!("upstream {status}: {msg}");
        }
    }
    let short: String = trimmed.chars().take(240).collect();
    format!("upstream {status}: {short}")
}

/// Pull model ids out of an OpenAI-compatible `/v1/models` body.
/// Accepts `{ "data": [ { "id": "…" } ] }`, `{ "data": [ "…" ] }`, a bare
/// array, and `name` in place of `id` for servers that use that field.
pub fn parse_models_list(value: &Value) -> Vec<String> {
    let items = value
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| value.as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for item in items {
        let raw = item.as_str().or_else(|| {
            item.get("id")
                .and_then(|v| v.as_str())
                .or_else(|| item.get("name").and_then(|v| v.as_str()))
        });
        let Some(id) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// Ask an OpenAI-compatible provider which models it serves. The API key stays
/// on this host: the browser never calls the provider itself.
pub async fn list_models(http: &Client, base: &str, key: &str) -> Result<Vec<String>, LibraError> {
    list_models_with_timeout(http, base, key, LIST_TIMEOUT).await
}

pub async fn list_models_with_timeout(
    http: &Client,
    base: &str,
    key: &str,
    timeout: std::time::Duration,
) -> Result<Vec<String>, LibraError> {
    let urls = model_list_urls(base)?;
    let last = urls.len().saturating_sub(1);
    let mut last_error = None;
    for (i, url) in urls.iter().enumerate() {
        let mut req = http.get(url).timeout(timeout);
        if !key.is_empty() {
            req = req.bearer_auth(key);
        }
        let resp = req.send().await.map_err(|e| {
            if e.is_timeout() {
                LibraError::Provider {
                    provider: "models".into(),
                    message: "timed out listing models from this provider".into(),
                }
            } else {
                LibraError::Provider {
                    provider: "models".into(),
                    message: format!("could not reach this provider: {}", error_detail(&e)),
                }
            }
        })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let message = summarize_models_error(status, &body);
            // A base URL without `/v1` often 404s on `/models`; try `/v1/models` next.
            if i < last && matches!(status.as_u16(), 404 | 405) {
                last_error = Some(message);
                continue;
            }
            return Err(LibraError::Provider {
                provider: "models".into(),
                message,
            });
        }
        let value: Value = resp.json().await.map_err(|e| LibraError::Provider {
            provider: "models".into(),
            message: format!("provider returned a response that is not a model list: {e}"),
        })?;
        return Ok(parse_models_list(&value));
    }
    Err(LibraError::Provider {
        provider: "models".into(),
        message: last_error.unwrap_or_else(|| "provider returned no model list".into()),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        embeddings_by_index, list_models_with_timeout, message_text, model_list_urls,
        models_endpoint, parse_models_list, summarize_models_error,
    };
    use serde_json::json;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn reads_content_before_reasoning() {
        let v = json!({"choices":[{"message":{"content":" {\"queries\":[\"poe build\"]} ","reasoning":"thinking"}}]});
        assert!(message_text(&v).unwrap().contains("poe build"));
    }

    #[test]
    fn falls_back_to_reasoning_when_content_is_null() {
        let v = json!({"choices":[{"finish_reason":"length","message":{"content":null,"reasoning":"{\"queries\":[\"poe\"]}"}}]});
        assert_eq!(message_text(&v).as_deref(), Some("{\"queries\":[\"poe\"]}"));
    }

    #[test]
    fn vectors_land_at_their_index_even_out_of_order() {
        let data = vec![
            json!({"index": 2, "embedding": [2.0, 2.0]}),
            json!({"index": 0, "embedding": [0.0, 0.0]}),
            json!({"index": 1, "embedding": [1.0, 1.0]}),
        ];
        assert_eq!(
            embeddings_by_index(&data, 3),
            vec![vec![0.0, 0.0], vec![1.0, 1.0], vec![2.0, 2.0]]
        );
    }

    #[test]
    fn missing_embedding_leaves_an_empty_slot_without_shifting() {
        let data = vec![
            json!({"index": 0, "embedding": [0.0]}),
            json!({"index": 1}),
            json!({"index": 2, "embedding": [2.0]}),
        ];
        assert_eq!(
            embeddings_by_index(&data, 3),
            vec![vec![0.0], vec![], vec![2.0]]
        );
    }

    #[test]
    fn missing_index_field_falls_back_to_position() {
        let data = vec![json!({"embedding": [7.0]}), json!({"embedding": [8.0]})];
        assert_eq!(embeddings_by_index(&data, 2), vec![vec![7.0], vec![8.0]]);
    }

    #[test]
    fn parses_openai_models_list_and_skips_blanks_and_duplicates() {
        let v = json!({
            "object": "list",
            "data": [
                {"id": "gpt-4.1-mini", "object": "model"},
                {"id": "  "},
                {"name": "local-llama"},
                {"id": "gpt-4.1-mini"},
                "plain-id",
                {"object": "model"}
            ]
        });
        assert_eq!(
            parse_models_list(&v),
            vec!["gpt-4.1-mini", "local-llama", "plain-id"]
        );
    }

    #[test]
    fn parses_a_bare_array_and_treats_a_missing_list_as_empty() {
        assert_eq!(
            parse_models_list(&json!(["b", "a"])),
            vec!["b".to_string(), "a".to_string()]
        );
        assert!(parse_models_list(&json!({"object": "list"})).is_empty());
        assert!(parse_models_list(&json!({"data": []})).is_empty());
    }

    #[test]
    fn models_endpoint_requires_http_and_appends_models() {
        assert_eq!(
            models_endpoint("http://127.0.0.1:1234/v1/").unwrap(),
            "http://127.0.0.1:1234/v1/models"
        );
        assert!(models_endpoint("").is_err());
        assert!(models_endpoint("ftp://example.com/v1").is_err());
        assert!(models_endpoint("not a url").is_err());
    }

    #[test]
    fn model_list_urls_adds_v1_when_the_base_omits_it() {
        assert_eq!(
            model_list_urls("http://127.0.0.1:8080/v1").unwrap(),
            vec!["http://127.0.0.1:8080/v1/models"]
        );
        assert_eq!(
            model_list_urls("http://127.0.0.1:8080").unwrap(),
            vec![
                "http://127.0.0.1:8080/models",
                "http://127.0.0.1:8080/v1/models"
            ]
        );
    }

    #[test]
    fn summarize_models_error_hides_html_and_reads_json_messages() {
        let html = "<!DOCTYPE html><html><head><title>502: Bad gateway</title></head><body>Bad gateway</body></html>";
        assert_eq!(
            summarize_models_error(reqwest::StatusCode::BAD_GATEWAY, html),
            "upstream 502 Bad Gateway"
        );
        assert_eq!(
            summarize_models_error(
                reqwest::StatusCode::UNAUTHORIZED,
                r#"{"error":{"message":"Invalid API Key","type":"authentication_error","code":401}}"#
            ),
            "upstream 401 Unauthorized: Invalid API Key"
        );
        assert_eq!(
            summarize_models_error(reqwest::StatusCode::UNAUTHORIZED, r#"{"error":"bad key"}"#),
            "upstream 401 Unauthorized: bad key"
        );
    }

    async fn read_headers(stream: &mut tokio::net::TcpStream) -> String {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 512];
        loop {
            let n = stream.read(&mut tmp).await.unwrap();
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
            if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16_384 {
                break;
            }
        }
        String::from_utf8_lossy(&buf).into_owned()
    }

    async fn serve_models(status: &str, body: &str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let body = body.to_string();
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_headers(&mut stream).await;
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            request
        });
        (format!("http://{addr}/v1"), handle)
    }

    #[tokio::test]
    async fn lists_models_from_a_mocked_openai_response() {
        let body = r#"{"object":"list","data":[{"id":"mock-chat"},{"id":"mock-embed"}]}"#;
        let (base, server) = serve_models("200 OK", body).await;
        let http = reqwest::Client::new();
        let models = list_models_with_timeout(&http, &base, "test-key", Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(models, vec!["mock-chat", "mock-embed"]);
        let request = server.await.unwrap().to_ascii_lowercase();
        assert!(request.contains("get /v1/models"), "{request}");
        assert!(
            request.contains("authorization: bearer test-key"),
            "{request}"
        );
    }

    #[tokio::test]
    async fn a_provider_error_does_not_invent_models() {
        let (base, server) = serve_models("401 Unauthorized", r#"{"error":"bad key"}"#).await;
        let http = reqwest::Client::new();
        let err = list_models_with_timeout(&http, &base, "wrong", Duration::from_secs(2))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("401"), "{err}");
        assert!(err.contains("bad key"), "{err}");
        assert!(!err.contains("<html"), "{err}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn an_html_gateway_error_is_not_dumped_into_the_message() {
        let (base, server) = serve_models(
            "502 Bad Gateway",
            "<!DOCTYPE html><html><body>Bad gateway</body></html>",
        )
        .await;
        let http = reqwest::Client::new();
        let err = list_models_with_timeout(&http, &base, "", Duration::from_secs(2))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("502"), "{err}");
        assert!(!err.to_ascii_lowercase().contains("<html"), "{err}");
        assert!(!err.contains("<!DOCTYPE"), "{err}");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn lists_models_when_the_base_url_omits_v1() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let request = read_headers(&mut stream).await;
                    let (status, body) = if request.to_ascii_lowercase().contains("get /v1/models")
                    {
                        (
                            "200 OK",
                            r#"{"object":"list","data":[{"id":"qwen4-35b-a3b-gsq-rco-q4_k_s"}]}"#,
                        )
                    } else {
                        ("404 Not Found", r#"{"error":"not found"}"#)
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        let http = reqwest::Client::new();
        let models = list_models_with_timeout(
            &http,
            &format!("http://{addr}"),
            "llama-key",
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert_eq!(models, vec!["qwen4-35b-a3b-gsq-rco-q4_k_s"]);
    }

    #[tokio::test]
    async fn listing_models_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let http = reqwest::Client::new();
        let err = list_models_with_timeout(
            &http,
            &format!("http://{addr}/v1"),
            "",
            Duration::from_millis(200),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("timed out"), "{err}");
    }
}
