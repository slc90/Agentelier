use serde::{Deserialize, Serialize};

pub const QUESTION_TOOL: &str = "request_user_input";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct QuestionSet {
    pub questions: Vec<Question>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Question {
    pub prompt: String,
    pub multiple: bool,
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub description: String,
    pub recommended: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Answer {
    pub selected: Vec<String>,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Answers {
    pub answers: Vec<Option<Answer>>,
}

impl QuestionSet {
    pub fn parse(arguments: &str) -> Result<Self, String> {
        let set: Self = serde_json::from_str(arguments).map_err(|e| e.to_string())?;
        if set.questions.is_empty()
            || set.questions.iter().any(|q| {
                q.prompt.trim().is_empty()
                    || q.options.iter().enumerate().any(|(i, o)| {
                        o.label.trim().is_empty()
                            || q.options[..i]
                                .iter()
                                .any(|other| other.label.trim() == o.label.trim())
                    })
            })
        {
            return Err("请提供非空问题，选项名称必须非空且互不重复。".into());
        }
        Ok(set)
    }
}
