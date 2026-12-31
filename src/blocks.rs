//! Blocks are the unit of both the wire protocol and persistence: the client renders
//! them as they stream in, and the same array is stored so a chat replays without
//! re-generating anything. Shape follows the original project's `blocks` table.

use crate::search::types::SearchResult;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockType {
    References,
    /// In-progress candidate list. Replaced by `references` when retrieval finishes.
    Sources,
    Related,
    Images,
    Videos,
    Widget,
    Weather,
    Stocks,
    Calculation,
    Time,
    Document,
    Memory,
    Message,
    Answered,
    /// One round of "decide what to search, then search it".
    Research,
    /// The model's reasoning trace, kept so a reopened thread still shows it.
    Thought,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    #[serde(rename = "type")]
    pub block_type: BlockType,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Value>,
}

impl Block {
    /// Only `web` is numbered or sent to the writer. `links` have no usable
    /// evidence; `terminal` is a stable state code, never a provider error.
    pub fn references(
        results: &[SearchResult],
        links: &[SearchResult],
        terminal: Option<&str>,
    ) -> Self {
        let mut data = json!({ "web": results });
        if !links.is_empty() {
            data["links"] = json!(links);
        }
        if let Some(state) = terminal {
            data["terminal"] = json!(state);
        }
        Self {
            block_type: BlockType::References,
            message: "references".into(),
            data: Some(data),
            extra: None,
        }
    }

    /// Current retrieval candidates. `step` is search, filter, rerank, or read.
    pub fn sources(results: Vec<SearchResult>, step: &str) -> Self {
        Self {
            block_type: BlockType::Sources,
            message: "sources".into(),
            data: Some(json!({ "web": results, "step": step })),
            extra: None,
        }
    }

    pub fn related(questions: Vec<String>) -> Self {
        Self {
            block_type: BlockType::Related,
            message: "related".into(),
            data: Some(json!({ "questions": questions })),
            extra: None,
        }
    }

    pub fn images(results: Vec<SearchResult>) -> Self {
        Self {
            block_type: BlockType::Images,
            message: "images".into(),
            data: Some(json!({ "results": results })),
            extra: None,
        }
    }

    pub fn videos(results: Vec<SearchResult>) -> Self {
        Self {
            block_type: BlockType::Videos,
            message: "videos".into(),
            data: Some(json!({ "results": results })),
            extra: None,
        }
    }

    pub fn research(
        depth: &str,
        round: usize,
        rounds: usize,
        queries: &[String],
        note: &str,
        step: &str,
    ) -> Self {
        Self {
            block_type: BlockType::Research,
            message: note.to_string(),
            data: Some(json!({
                "depth": depth,
                "round": round,
                "rounds": rounds,
                "queries": queries,
                "step": step,
            })),
            extra: None,
        }
    }

    pub fn thought(text: &str) -> Self {
        Self {
            block_type: BlockType::Thought,
            message: text.to_string(),
            data: None,
            extra: None,
        }
    }

    pub fn memory(data: Value) -> Self {
        Self {
            block_type: BlockType::Memory,
            message: "memory".into(),
            data: Some(data),
            extra: None,
        }
    }

    pub fn message(text: &str) -> Self {
        Self {
            block_type: BlockType::Message,
            message: text.to_string(),
            data: None,
            extra: None,
        }
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(json!({}))
    }
}
