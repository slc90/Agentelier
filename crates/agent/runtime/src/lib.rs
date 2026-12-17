#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_agent_audio::voice;
mod expression;
pub use expression::{ExpressionRequest, ExpressionSample, Gesture};
mod image_edits;
mod openai_api;
mod reference_image;
use agentelier_agent_library as space;
pub use space::Space;
#[cfg(feature = "brp")]
pub use space::{SpaceChange, SpacePage, SpaceQuery};
mod tools;
pub mod worker;

pub use agentelier_agent_audio::{
    Microphone, MicrophoneEvent, MicrophoneMode,
    voice::{VoiceEmotion, VoiceSample},
};
pub use agentelier_agent_context::{SPEAK_TOOL, repeats_speech};
pub use agentelier_agent_desktop::doodle::DoodleCue;
#[cfg(feature = "brp")]
pub use agentelier_agent_desktop::doodle::LayerState as DoodleLayer;
pub use agentelier_agent_mcp::{
    McpCatalog, McpConnection, McpDirectory, McpEntry, McpServer, McpTransport,
    is_mcp_name_character, is_mcp_reference_start,
};
pub use agentelier_agent_memory::{
    MemoryEdit, MemoryEntry, MemoryJobState, MemoryScanRange, MemoryScheduleStatus, MemoryTopic,
    MemoryWiki,
};
pub use agentelier_agent_references::{
    ChatFileCandidate, ChatFileQuery, ChatFileScope, ChatFileUpdate, FileReference,
    FileReferenceError,
};
pub use agentelier_agent_skills::{
    Skill, SkillCatalog, SkillDiagnostic, SkillEntry, SkillLookupError, SkillReferenceError,
    is_skill_name_character,
};
pub use agentelier_agent_turns::SelectedSkill;
#[cfg(feature = "brp")]
pub use tools::voice_reading;
pub use tools::{PendingQuestion, speech_receipts};
#[cfg(feature = "brp")]
pub use worker::DoodlePreview;
