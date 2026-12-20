#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod compaction;
mod context;
mod estimate;
mod progress;
mod view_images;

pub use compaction::{CompactionHistory, RebuiltContext};
pub use context::{
    CHAT_DEVELOPER_MESSAGE, COMPUTER_TOOL, ContextUsage, EffectiveContext, MemoryTool,
    MemoryToolOutput, SPEAK_TOOL, repeats_speech,
};
pub use progress::{ProgressSnapshot, TaskProgress};
pub use view_images::ViewDetail;
