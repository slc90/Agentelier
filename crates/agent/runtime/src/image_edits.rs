use agentelier_agent_codex_client::ApiConfig;
use schemars::JsonSchema;
use serde::Deserialize;
mod drawing;
use agentelier_agent_session_store::{
    ArtifactId, HistoryMessage, MessageId, Session, SessionImage, SessionStore, TurnId, UserMessage,
};
pub use drawing::{
    DEFAULT_ERASE_WIDTH, ImageComment, ImagePoint, ImageStroke, MAX_ERASE_WIDTH,
    MAX_IMAGE_COMMENTS, MIN_ERASE_WIDTH, MarkupColor, paint_comments, paint_erase_preview,
    paint_markup,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

pub(crate) use drawing::paint_mask;

pub(crate) const TOOL: &str = "edit_session_image";

#[derive(Clone, Default, Deserialize, JsonSchema, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImageEditOperation {
    #[default]
    Text,
    Markup {
        strokes: Vec<ImageStroke>,
        #[serde(default)]
        colors: Vec<MarkupColor>,
        #[serde(default)]
        labels: Vec<ImageComment>,
    },
    RemoveBackground,
    Reframe {
        ratio: ImageRatio,
    },
    Erase {
        strokes: Vec<ImageStroke>,
        #[serde(default)]
        brush_widths: Vec<f32>,
    },
    Comments {
        comments: Vec<ImageComment>,
    },
}

impl ImageEditOperation {
    pub fn requires_prompt(&self) -> bool {
        matches!(self, Self::Text | Self::Markup { .. })
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Text | Self::RemoveBackground | Self::Reframe { .. } => Ok(()),
            Self::Markup {
                strokes,
                colors,
                labels,
            } => {
                if !colors.is_empty() && colors.len() != strokes.len() {
                    return Err("标注笔画和颜色数量不一致。".into());
                }
                if !strokes.is_empty() || labels.is_empty() {
                    drawing::validate_strokes(strokes)?;
                }
                if !labels.is_empty() {
                    drawing::validate_comments(labels)?;
                }
                Ok(())
            }
            Self::Erase {
                strokes,
                brush_widths,
            } => {
                if !brush_widths.is_empty()
                    && (brush_widths.len() != strokes.len()
                        || !brush_widths
                            .iter()
                            .all(|width| (MIN_ERASE_WIDTH..=MAX_ERASE_WIDTH).contains(width)))
                {
                    return Err("擦除笔画的画笔尺寸不匹配或超出范围。".into());
                }
                drawing::validate_strokes(strokes)
            }
            Self::Comments { comments } => drawing::validate_comments(comments),
        }
    }
}

#[derive(Clone, Copy, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImageRatio {
    Square,
    Portrait,
    Landscape,
    ThreeFour,
    FourThree,
    Wide,
    Tall,
}

impl ImageRatio {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Square => "1:1",
            Self::Portrait => "2:3",
            Self::Landscape => "3:2",
            Self::ThreeFour => "3:4",
            Self::FourThree => "4:3",
            Self::Wide => "16:9",
            Self::Tall => "9:16",
        }
    }

    pub(crate) const fn size(self) -> (u32, u32) {
        match self {
            Self::Square => (1024, 1024),
            Self::Portrait => (1024, 1536),
            Self::Landscape => (1536, 1024),
            Self::ThreeFour => (1152, 1536),
            Self::FourThree => (1536, 1152),
            Self::Wide => (1536, 864),
            Self::Tall => (864, 1536),
        }
    }
}

pub struct ImageEditRequest {
    pub source: SessionImage,
    pub prompt: String,
    pub operation: ImageEditOperation,
}

#[derive(Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ImageEditStatus {
    Pending,
    Running,
    Succeeded { artifact: ArtifactId },
    Failed { reason: String },
}

enum EditState {
    Pending(ImageEditRequest),
    Running,
    Finished(ImageEditStatus),
}

pub(crate) struct ImageEdits {
    pub(crate) store: Arc<SessionStore>,
    pub(crate) api_config: Arc<ApiConfig>,
    jobs: Mutex<HashMap<MessageId, EditState>>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl ImageEdits {
    pub(crate) fn new(
        store: Arc<SessionStore>,
        api_config: Arc<ApiConfig>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            api_config,
            jobs: Mutex::default(),
            wake: Box::new(wake),
        }
    }

    pub(crate) fn register(&self, request: ImageEditRequest) -> Result<UserMessage, String> {
        request.operation.validate()?;
        let prompt = request.prompt.trim();
        if request.operation.requires_prompt() && prompt.is_empty() {
            return Err("请输入图片修改说明。".into());
        }
        let id = MessageId::new_v4();
        let text = if matches!(request.operation, ImageEditOperation::RemoveBackground) {
            "移除所选图片的背景。".into()
        } else if let ImageEditOperation::Reframe { ratio } = request.operation {
            format!("将所选图片调整为 {} 构图。", ratio.label())
        } else if prompt.is_empty() {
            match request.operation {
                ImageEditOperation::Erase { .. } => "擦除所选区域并补齐图片。".into(),
                _ => "按位置评论编辑所选图片。".into(),
            }
        } else {
            format!("编辑所选图片：{prompt}")
        };
        let previous = self.jobs().insert(id, EditState::Pending(request));
        assert!(previous.is_none(), "Duplicate image edit request {id}");
        Ok(UserMessage {
            id,
            text,
            screenshots: Vec::new(),
        })
    }

    pub(crate) fn instruction(&self, id: MessageId) -> Option<String> {
        self.jobs().contains_key(&id).then(|| format!(
            "\nThe user submitted an image edit in Agentelier. Call {TOOL} once with request_id {id}. It contains the exact selected source image and user edit. If it succeeds, copy the returned artifact marker verbatim in its own ordinary Markdown paragraph. If it fails, describe the error in the reply.\n"
        ))
    }

    pub(crate) fn begin(
        &self,
        id: MessageId,
        session: &Session,
        turn: TurnId,
    ) -> Result<ImageEditRequest, String> {
        let belongs_to_turn = session.turns.iter().any(|active| {
            active.id == turn
                && active
                    .messages
                    .iter()
                    .any(|message| matches!(message, HistoryMessage::User(user) if user.id == id))
        });
        if !belongs_to_turn {
            return Err("此图片编辑请求不属于当前轮次。".into());
        }
        let mut jobs = self.jobs();
        let Some(state @ EditState::Pending(_)) = jobs.get_mut(&id) else {
            return Err("找不到待执行的图片编辑请求，或该请求已处理。".into());
        };
        let EditState::Pending(request) = std::mem::replace(state, EditState::Running) else {
            unreachable!("Image edit request changed under the lock");
        };
        assert_eq!(
            request.source.session, session.id,
            "Image edit source session changed"
        );
        Ok(request)
    }

    pub(crate) fn status(&self, id: MessageId) -> Option<ImageEditStatus> {
        Some(match self.jobs().get(&id)? {
            EditState::Pending(_) => ImageEditStatus::Pending,
            EditState::Running => ImageEditStatus::Running,
            EditState::Finished(status) => status.clone(),
        })
    }

    pub(crate) fn remove(&self, id: MessageId) {
        self.jobs().remove(&id);
    }

    pub(crate) fn finish(&self, id: MessageId, result: Result<ArtifactId, String>) {
        let status = match result {
            Ok(artifact) => ImageEditStatus::Succeeded { artifact },
            Err(reason) => ImageEditStatus::Failed { reason },
        };
        self.jobs().insert(id, EditState::Finished(status));
        (self.wake)();
    }

    pub(crate) fn finish_turn(&self, session: &Session, discarded: &[MessageId]) {
        let mut jobs = self.jobs();
        for id in discarded
            .iter()
            .copied()
            .chain(session.turns.iter().flat_map(|turn| {
                turn.messages.iter().filter_map(|message| match message {
                    HistoryMessage::User(user) => Some(user.id),
                    _ => None,
                })
            }))
        {
            if let Some(state @ (EditState::Pending(_) | EditState::Running)) = jobs.get_mut(&id) {
                *state = EditState::Finished(ImageEditStatus::Failed {
                    reason: "来源会话的轮次结束，图片编辑未完成。".into(),
                });
            }
        }
    }

    fn jobs(&self) -> MutexGuard<'_, HashMap<MessageId, EditState>> {
        self.jobs
            .lock()
            .unwrap_or_else(|_| panic!("Image edit state lock was poisoned"))
    }
}
