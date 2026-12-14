#[cfg(not(all(target_os = "windows", target_pointer_width = "64")))]
compile_error!("This application supports Windows x64 only");

mod skills;

pub use skills::{
    Skill, SkillCatalog, SkillDiagnostic, SkillEntry, SkillLookupError, is_skill_name_character,
    library::{InstalledSkill, SkillChangeError, SkillDraft, SkillLibrary},
    references::{SkillReferenceError, resolve as resolve_references},
};
