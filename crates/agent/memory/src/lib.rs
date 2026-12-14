#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod memory;

pub use memory::{
    Memory, MemoryEdit, MemoryEntry, MemoryScanRange, MemoryTopic, MemoryWiki,
    consolidation::process as consolidate,
    dialogue,
    jobs::{MemoryJobState, MemoryJobs},
    observation::extract,
    schedule::{CHECK_INTERVAL, MemorySchedule, MemoryScheduleStatus},
};
