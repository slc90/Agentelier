use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssistantPhase {
    Commentary,
    FinalAnswer,
}

impl AssistantPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Commentary => "commentary",
            Self::FinalAnswer => "final_answer",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct AssistantMessage {
    pub output_index: Option<usize>,
    pub phase: Option<AssistantPhase>,
    pub text: String,
}

impl AssistantMessage {
    pub fn from_output(index: usize, item: &Value) -> Option<Self> {
        if item["type"] != "message" || item["role"] != "assistant" {
            return None;
        }
        let phase = match item["phase"].as_str() {
            Some("commentary") => Some(AssistantPhase::Commentary),
            Some("final_answer") => Some(AssistantPhase::FinalAnswer),
            _ => None,
        };
        let text = item["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| part["text"].as_str().or_else(|| part["refusal"].as_str()))
            .collect();
        Some(Self {
            output_index: Some(index),
            phase,
            text,
        })
    }
}
