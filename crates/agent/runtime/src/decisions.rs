use crate::reference_image::{MAX_IMAGE_BYTES, ReferenceImage};
use crate::{
    api_config::ApiConfig,
    openai_api::{ApiError, ApiRoute, OpenAiApi},
};
use agentelier_agent_session_store::{
    ArtifactId, SessionId, SessionImage, SessionImageSource, SessionStore,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

const MODEL: &str = "gpt-6-luna";
const MAX_QUESTIONS: usize = 400;
const MAX_JSON_BYTES: usize = 256 * 1024;
const MAX_JSON_LEVELS: usize = 32;
const MAX_JSON_VALUES: usize = 10_000;

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionMaterial {
    Text {
        text: String,
    },
    Json {
        data: Value,
    },
    Image {
        data: String,
    },
    SessionImage {
        #[schemars(with = "String")]
        session: SessionId,
        source: DecisionImageSource,
    },
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionImageSource {
    Artifact { id: String },
    Attachment { key: String },
}

const MAX_CHOICES: usize = 255;

#[derive(Clone, Deserialize, Eq, Hash, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ChoiceValue {
    Text(String),
    Boolean(bool),
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChoiceOption {
    pub value: ChoiceValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
pub struct ChoiceProbability {
    pub value: ChoiceValue,
    pub probability: f64,
}

const MAX_SCORE_LEVELS: usize = 10;

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScoreLevel {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
pub struct ScoreProbability {
    pub value: usize,
    pub label: String,
    pub probability: f64,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DecisionQuestion {
    Predicate {
        name: String,
        instructions: String,
    },
    Choice {
        name: String,
        instructions: String,
        choices: Vec<ChoiceOption>,
    },
    Score {
        name: String,
        instructions: String,
        levels: Vec<ScoreLevel>,
    },
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DecisionRequest {
    pub material: DecisionMaterial,
    pub questions: Vec<DecisionQuestion>,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DecisionAnswer {
    Predicate {
        name: String,
        probability: f64,
    },
    Refusal {
        name: String,
    },
    Choice {
        name: String,
        choice: ChoiceValue,
        probabilities: Vec<ChoiceProbability>,
        confidence: f64,
    },
    Score {
        name: String,
        score: f64,
        probabilities: Vec<ScoreProbability>,
        confidence: f64,
    },
}

#[derive(Clone, Serialize, JsonSchema)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DecisionStatus {
    Pending,
    Disabled { reason: String },
    Succeeded { answers: Vec<DecisionAnswer> },
    Failed { reason: String },
}

#[derive(Default)]
pub(crate) struct DecisionJobs(Mutex<HashMap<Uuid, DecisionStatus>>);

#[derive(Deserialize)]
struct ServiceResponse {
    answers: Vec<DecisionAnswer>,
}

impl DecisionMaterial {
    fn input(self, store: &SessionStore) -> Result<Value, String> {
        match self {
            Self::Text { text } if text.trim().is_empty() => Err("待判断文本不能为空。".into()),
            Self::Text { text } => Ok(Value::String(text)),
            Self::Image { data } => {
                let max_encoded_bytes = MAX_IMAGE_BYTES.div_ceil(3) * 4;
                if data.len() as u64 > max_encoded_bytes {
                    return Err("显式图片超过支持的大小。".into());
                }
                let bytes = STANDARD
                    .decode(data)
                    .map_err(|_| "显式图片须使用有效的 Base64 编码。")?;
                let image = ReferenceImage::from_bytes(bytes, false)?;
                Ok(image_input(image, "explicit"))
            }
            Self::SessionImage { session, source } => {
                let source = match source {
                    DecisionImageSource::Artifact { id } => SessionImageSource::Artifact {
                        id: id.parse::<ArtifactId>()?,
                    },
                    DecisionImageSource::Attachment { key } => {
                        SessionImageSource::Attachment { key }
                    }
                };
                let image = ReferenceImage::read(store, &SessionImage { session, source }, false)?;
                Ok(image_input(image, "session"))
            }
            Self::Json { data } => {
                if !data.is_object()
                    && !data
                        .as_array()
                        .is_some_and(|array| array.iter().all(Value::is_object))
                {
                    return Err("结构化材料须为 JSON 对象或对象数组。".into());
                }
                let mut remaining = MAX_JSON_VALUES;
                if data.to_string().len() > MAX_JSON_BYTES || !valid_json(&data, 0, &mut remaining)
                {
                    return Err("结构化材料超出 JSON 大小、层数或值个数限制。".into());
                }
                Ok(user_input(json!({"type": "input_json", "data": data})))
            }
        }
    }
}

fn valid_json(value: &Value, depth: usize, remaining: &mut usize) -> bool {
    let Some(next) = remaining.checked_sub(1) else {
        return false;
    };
    *remaining = next;
    match value {
        Value::Object(object) => {
            depth < MAX_JSON_LEVELS
                && object
                    .values()
                    .all(|value| valid_json(value, depth + 1, remaining))
        }
        Value::Array(values) => {
            depth < MAX_JSON_LEVELS
                && values
                    .iter()
                    .all(|value| valid_json(value, depth + 1, remaining))
        }
        _ => true,
    }
}

fn image_input(image: ReferenceImage, source: &'static str) -> Value {
    let (width, height) = image.size;
    let url = image.data_url();
    tracing::debug!(
        source,
        width,
        height,
        mime = image.mime,
        encoded_bytes = url.len(),
        "已解析 Decisions 图片材料"
    );
    user_input(json!({"type": "input_image", "image_url": url}))
}

fn user_input(part: Value) -> Value {
    json!([{"role": "user", "content": [part]}])
}

impl DecisionQuestion {
    fn header(&self) -> (&str, &str) {
        match self {
            Self::Predicate { name, instructions }
            | Self::Choice {
                name, instructions, ..
            }
            | Self::Score {
                name, instructions, ..
            } => (name, instructions),
        }
    }

    fn validate_options(&self) -> Result<(), String> {
        let (name, choices) = match self {
            Self::Predicate { .. } => return Ok(()),
            Self::Score { name, levels, .. } => return validate_levels(name, levels),
            Self::Choice { name, choices, .. } => (name, choices),
        };
        if !(2..=MAX_CHOICES).contains(&choices.len()) {
            return Err(format!("单选题 {name} 须有 2 到 {MAX_CHOICES} 个候选项。"));
        }
        let mut unique = HashSet::new();
        if choices.iter().any(|choice| {
            matches!(&choice.value, ChoiceValue::Text(text) if text.trim().is_empty())
                || !unique.insert(&choice.value)
        }) {
            return Err(format!("单选题 {name} 的候选值须有效且互不重复。"));
        }
        Ok(())
    }

    fn validate_answer(&self, answer: &mut DecisionAnswer) -> bool {
        match (self, answer) {
            (Self::Predicate { .. }, DecisionAnswer::Predicate { probability, .. }) => {
                valid_probability(*probability)
            }
            (
                Self::Choice { choices, .. },
                DecisionAnswer::Choice {
                    choice,
                    probabilities,
                    confidence,
                    ..
                },
            ) => {
                valid_probability(*confidence)
                    && choices.iter().any(|option| option.value == *choice)
                    && align_choices(choices, probabilities)
            }
            (
                Self::Score { levels, .. },
                DecisionAnswer::Score {
                    score,
                    probabilities,
                    confidence,
                    ..
                },
            ) => {
                valid_probability(*confidence)
                    && (0.0..=(levels.len() - 1) as f64).contains(score)
                    && align_levels(levels, probabilities)
            }
            (_, DecisionAnswer::Refusal { .. }) => true,
            _ => false,
        }
    }
}

impl DecisionAnswer {
    fn name(&self) -> &str {
        match self {
            Self::Predicate { name, .. }
            | Self::Choice { name, .. }
            | Self::Score { name, .. }
            | Self::Refusal { name } => name,
        }
    }
}

fn validate_levels(name: &str, levels: &[ScoreLevel]) -> Result<(), String> {
    if !(2..=MAX_SCORE_LEVELS).contains(&levels.len()) {
        return Err(format!(
            "评分题 {name} 须有 2 到 {MAX_SCORE_LEVELS} 个有序等级。"
        ));
    }
    let mut labels = HashSet::new();
    if levels
        .iter()
        .any(|level| level.label.trim().is_empty() || !labels.insert(level.label.trim()))
    {
        return Err(format!("评分题 {name} 的等级标签须有效且互不重复。"));
    }
    Ok(())
}

fn align_levels(levels: &[ScoreLevel], probabilities: &mut [ScoreProbability]) -> bool {
    if probabilities.len() != levels.len() {
        return false;
    }
    probabilities.sort_by_key(|probability| probability.value);
    levels
        .iter()
        .zip(probabilities.iter())
        .enumerate()
        .all(|(index, (level, probability))| {
            probability.value == index
                && probability.label == level.label
                && valid_probability(probability.probability)
        })
}

fn align_choices(choices: &[ChoiceOption], probabilities: &mut Vec<ChoiceProbability>) -> bool {
    if probabilities.len() != choices.len() {
        return false;
    }
    let mut remaining = HashMap::with_capacity(probabilities.len());
    for probability in probabilities.drain(..) {
        if !valid_probability(probability.probability)
            || remaining
                .insert(probability.value.clone(), probability)
                .is_some()
        {
            return false;
        }
    }
    for choice in choices {
        let Some(probability) = remaining.remove(&choice.value) else {
            return false;
        };
        probabilities.push(probability);
    }
    true
}

fn valid_probability(value: f64) -> bool {
    (0.0..=1.0).contains(&value)
}

impl DecisionRequest {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_QUESTIONS).contains(&self.questions.len()) {
            return Err(format!("一次可提交 1 到 {MAX_QUESTIONS} 道判断题。"));
        }
        let mut names = HashSet::new();
        for (index, question) in self.questions.iter().enumerate() {
            let (name, instructions) = question.header();
            if name.trim().is_empty() || !names.insert(name.trim()) {
                return Err(format!("第 {} 题须使用唯一且非空的名称。", index + 1));
            }
            if instructions.trim().is_empty() {
                return Err(format!("题目 {name} 须提供判断说明。"));
            }
            question.validate_options()?;
        }
        Ok(())
    }

    pub(crate) async fn decide(
        self,
        id: Uuid,
        config: &ApiConfig,
        store: Arc<SessionStore>,
    ) -> DecisionStatus {
        let result = async {
            if !config.snapshot().enabled {
                return Ok(DecisionStatus::Disabled { reason: "OpenAI API 已关闭。".into() });
            }
            let input = tokio::task::spawn_blocking(move || self.material.input(&store))
                .await.unwrap_or_else(|error| panic!("Decisions input task failed: {error}"))?;
            let route = OpenAiApi::route(config).await.map_err(safe_error)?;
            let ApiRoute::OpenAi { api, .. } = route else {
                return Ok(DecisionStatus::Disabled { reason: "OpenAI API 已关闭。".into() });
            };
            tracing::info!(%id, model = MODEL, questions = self.questions.len(), "已发送 Decisions 请求");
            let mut response: ServiceResponse = api.send(api.post("decisions").json(&json!({
                "model": MODEL, "input": input, "questions": self.questions,
            }))).await.map_err(safe_error)?;
            if response.answers.len() != self.questions.len() || !self.questions.iter().zip(&mut response.answers)
                .all(|(question, answer)| question.header().0 == answer.name() && question.validate_answer(answer))
            {
                return Err("Decisions 响应与提交的题目或答案结构不符。".into());
            }
            Ok(DecisionStatus::Succeeded { answers: response.answers })
        }.await;
        match result {
            Ok(status) => status,
            Err(reason) => DecisionStatus::Failed { reason },
        }
    }
}

fn safe_error(error: ApiError) -> String {
    match error {
        ApiError::Service { status, code, .. } => {
            let mut reason = format!("Decisions API 返回 HTTP {status}");
            if let Some(code) = code.filter(|code| {
                code.len() <= 100
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            }) {
                reason.push_str(&format!(" ({code})"));
            }
            reason
        }
        other => other.to_string(),
    }
}

impl DecisionJobs {
    pub(crate) fn insert(&self, id: Uuid) {
        let previous = self.lock().insert(id, DecisionStatus::Pending);
        assert!(previous.is_none(), "Duplicate Decisions request {id}");
    }

    pub(crate) fn finish(&self, id: Uuid, status: DecisionStatus) {
        let previous = self.lock().insert(id, status);
        assert!(
            matches!(previous, Some(DecisionStatus::Pending)),
            "Decisions request {id} is not pending"
        );
    }

    pub(crate) fn get(&self, id: Uuid) -> Option<DecisionStatus> {
        self.lock().get(&id).cloned()
    }

    pub(crate) fn remove(&self, id: Uuid) {
        self.lock().remove(&id);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, DecisionStatus>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Decisions state lock was poisoned"))
    }
}
