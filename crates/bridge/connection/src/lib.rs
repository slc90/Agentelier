#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod connection;

use agentelier_agent_codex_oauth::CredentialStore;
pub use agentelier_agent_session_store::{
    ArtifactColor, CANVAS_2D_SIZE, Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem,
    ReplyArtifactDrawing, ReplyArtifactDrawings, ReplyArtifactOutput,
};
pub use agentelier_agent_session_store::{
    Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem,
};
use std::path::Path;

pub use agentelier_agent_projects::{Project, ProjectId, ProjectStore};
pub use agentelier_agent_runtime::PendingQuestion;
pub use agentelier_agent_session_store::SliderUpdate;
pub use agentelier_agent_session_store::{
    Answer, Answers, Choice, DocumentId, QUESTION_TOOL, Question, QuestionSet, TaskExecution,
    TaskId, TaskOrigin, TaskResources, ToolTask,
};
pub use agentelier_agent_session_store::{
    Artifact, ArtifactId, ArtifactMedia, AttachmentCopy, AudioFormat, HistoryMessage, ImageFormat,
    ImageSequence, MessageId, NameSource, Reply, ReplyStatus, ResponseResult, SendRestriction,
    Session, SessionId, SessionImage, SessionImageSource, SessionPrepareError, SessionStore,
    SessionSummary, StickerPlacement, Turn, TurnId, UserAudio, UserDocument, UserMessage,
    UserScreenshot, WebCitation,
};
pub use agentelier_agent_session_store::{
    PreparedReplyArtifact, PreparedReplyArtifactNode, ReplyArtifact, ReplyArtifactCondition,
    ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactOption, ReplyArtifactParameter,
    ReplyArtifactScript, ReplyArtifactState, ReplyArtifactValue, ReplyArtifactValues,
    ReplyArtifactVersion, ReplyButtonCommand, ReplyButtonRole, ReplyPlaybackSpec, SliderInput,
};
pub use agentelier_agent_session_store::{PreparedReplyArtifactRevision, ReplyArtifactUpdate};
pub use agentelier_agent_session_store::{SliderDefinition, SliderScript, SliderVersion};
pub use connection::Connection;

pub use agentelier_agent_account::{AccountState, AccountUnavailable, LoginError};
pub use agentelier_agent_codex_oauth::CredentialDirectoryError;
pub use agentelier_agent_models::file_input;
pub use agentelier_agent_models::{
    AssistantMessage, AssistantPhase, ChatChannel, Model, ModelEdit, ModelSelection,
    SubagentSelection,
};
pub use agentelier_agent_runtime::DoodleCue;
pub use agentelier_agent_runtime::MemoryScheduleStatus;
pub use agentelier_agent_runtime::worker::{
    BackgroundOutcome, BackgroundUpdate, ChatEvent, CodexUsage, CodexUsageWindow, ContextPhase,
    ContextStatus, DEFAULT_ERASE_WIDTH, ImageComment, ImageEditOperation, ImageEditRequest,
    ImageEditStatus, ImagePoint, ImageRatio, ImageStroke, MAX_ERASE_WIDTH, MAX_IMAGE_COMMENTS,
    MIN_ERASE_WIDTH, MarkupColor, ReplyUpdate, SessionTarget, SubmitChatError, SubmitError,
    ToolActivity, WorkerEvent as ConnectionEvent, WorldOperation, WorldReply, WorldRequest,
    paint_comments, paint_erase_preview, paint_markup,
};
pub use agentelier_agent_runtime::{
    ChatFileCandidate, ChatFileQuery, ChatFileScope, ChatFileUpdate, FileReference,
    FileReferenceError, McpCatalog, McpConnection, McpDirectory, McpEntry, McpServer, McpTransport,
    MemoryEdit, MemoryEntry, MemoryScanRange, MemoryTopic, MemoryWiki, SelectedSkill, Skill,
    SkillCatalog, SkillDiagnostic, SkillEntry, SkillLookupError, SkillReferenceError,
    is_mcp_name_character, is_mcp_reference_start, is_skill_name_character,
};
#[cfg(feature = "brp")]
pub use agentelier_agent_runtime::{DoodleLayer, DoodlePreview, voice_reading};
pub use agentelier_agent_runtime::{ExpressionRequest, ExpressionSample, Gesture};
pub use agentelier_agent_runtime::{MemoryJobState, SPEAK_TOOL, repeats_speech, speech_receipts};
pub use agentelier_agent_runtime::{
    Microphone, MicrophoneEvent, MicrophoneMode, VoiceEmotion, VoiceModel, VoiceSample,
};
#[cfg(feature = "brp")]
pub use agentelier_agent_runtime::{SpaceChange, SpacePage, SpaceQuery};
pub use agentelier_bridge_delivery::{DeliveryError, WakeFailed};

pub fn check_login_directory(directory: &Path) -> Result<(), CredentialDirectoryError> {
    CredentialStore::check_directory(directory)
}
