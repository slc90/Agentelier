#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod skills;
mod tools;
pub mod worker;

pub use skills::references::{SelectedSkill, SkillReferenceError};
pub use skills::{Skill, SkillCatalog, SkillDiagnostic, SkillEntry, SkillLookupError};
