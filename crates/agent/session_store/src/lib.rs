#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod image_sequence;
mod questions;
pub use questions::{Answer, Answers, Choice, QUESTION_TOOL, Question, QuestionSet};
mod sessions;
mod slider_script;
pub mod tool_redaction;

pub use image_sequence::ImageSequence;
pub use sessions::{DocumentId, StoredText};
pub use slider_script::{SliderInput, SliderScript, SliderScriptError};

pub use sessions::{
    Artifact, ArtifactId, ArtifactMedia, AttachmentCopy, AudioFormat, CollaborationContent,
    CollaborationInput, Collaborator, ContextEvent, ContextSource, DelegatedTask, DelegationKind,
    DelegationStatus, ExecutionId, HistoryMessage, ImageFormat, MessageId, NameSource, ProcessExit,
    Reply, ReplyStatus, RequestDelivery, ResponseResult, ResultPersistence, SendRestriction,
    Session, SessionId, SessionImage, SessionImageSource, SessionPrepareError, SessionStore,
    SessionSummary, StickerPlacement, TaskExecution, TaskId, TaskOrigin, TaskResources,
    ToolAttachment, ToolCompletion, ToolHistoryPosition, ToolOutput, ToolResult, ToolTask, Turn,
    TurnId, UserAudio, UserDocument, UserMessage, UserScreenshot, WebCitation, expect_execution,
};
pub use sessions::{
    ArtifactColor, CANVAS_2D_SIZE, Canvas2dDrawing, ProjectedCanvasGeometry, ProjectedCanvasItem,
    ReplyArtifactDrawing, ReplyArtifactDrawings, ReplyArtifactOutput,
};
pub use sessions::{Canvas3dDrawing, Canvas3dView, ProjectedSpatialGeometry, ProjectedSpatialItem};
pub use sessions::{LoadedSlider, SliderArtifact, SliderDefinition, SliderVersion};
pub use sessions::{
    PreparedReplyArtifact, PreparedReplyArtifactNode, ReplyArtifact, ReplyArtifactCondition,
    ReplyArtifactDefinition, ReplyArtifactEvent, ReplyArtifactInteraction, ReplyArtifactNode,
    ReplyArtifactOption, ReplyArtifactParameter, ReplyArtifactScript, ReplyArtifactSkillScript,
    ReplyArtifactState, ReplyArtifactValue, ReplyArtifactValues, ReplyArtifactVersion,
    ReplyButtonCommand, ReplyButtonRole, ReplyPlaybackSpec,
};
pub use sessions::{PreparedReplyArtifactRevision, ReplyArtifactRevision, ReplyArtifactUpdate};
pub use sessions::{SavedExchange, SavedTurn, SavedTurnRange};
pub use sessions::{SliderRevision, SliderUpdate};
