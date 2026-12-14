#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

use agentelier_agent_audio::voice;
mod chat_files;
mod expression;
pub use expression::{ExpressionRequest, ExpressionSample, Gesture};
mod image_edits;
mod mcp;
mod memory;
mod openai_api;
mod reference_image;
mod reference_text;
mod skills;
use agentelier_agent_library as space;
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
pub use agentelier_agent_turns::SelectedSkill;
pub use chat_files::{
    ChatFileCandidate, ChatFileQuery, ChatFileScope, ChatFileUpdate, FileReference,
    FileReferenceError,
};
pub use mcp::{
    McpCatalog, McpConnection, McpDirectory, McpEntry, McpServer, McpTransport,
    is_mcp_name_character, is_mcp_reference_start,
};
pub use memory::jobs::MemoryJobState;
pub use memory::schedule::MemoryScheduleStatus;
pub use memory::{MemoryEdit, MemoryEntry, MemoryScanRange, MemoryTopic, MemoryWiki};
pub use skills::references::SkillReferenceError;
pub use skills::{
    Skill, SkillCatalog, SkillDiagnostic, SkillEntry, SkillLookupError, is_skill_name_character,
};
pub use tools::speech_receipts;
#[cfg(feature = "brp")]
pub use tools::voice_reading;
#[cfg(feature = "brp")]
pub use worker::DoodlePreview;
