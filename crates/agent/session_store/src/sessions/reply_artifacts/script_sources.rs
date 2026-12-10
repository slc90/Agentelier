use super::{Entry, ReplyArtifact, ReplyArtifactDefinition, Session, SessionStore, invalid_data};
use agentelier_agent_records::temporary_write;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactSkillScript {
    #[schemars(description = "The installed Skill name from SKILL.md.")]
    pub skill: String,
    #[schemars(description = "A UTF-8 Rhai script path relative to that Skill's directory.")]
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct SavedSkillScript {
    link: ReplyArtifactSkillScript,
    backup: Uuid,
}

impl SavedSkillScript {
    pub(super) fn new(link: ReplyArtifactSkillScript) -> Self {
        Self {
            link,
            backup: Uuid::new_v4(),
        }
    }
}

impl ReplyArtifact {
    pub(super) fn load_definition(
        &self,
        store: &SessionStore,
    ) -> io::Result<ReplyArtifactDefinition> {
        let mut definition = self.definition()?;
        let local = self.script_path(store);
        let backup = self.skill_backup_path(store);
        if local.is_some() && backup.is_some()
            || definition.script.is_some() && (local.is_some() || backup.is_some())
        {
            return Err(invalid_data("交互产物记录了多个脚本来源"));
        }
        let source = local
            .map(|path| (path, "Rhai 附件"))
            .or_else(|| backup.map(|path| (path, "Skill 脚本备份")));
        if let Some((path, label)) = source {
            definition.script = Some(fs::read_to_string(path).map_err(|error| {
                io::Error::new(error.kind(), format!("无法读取交互产物 {label}：{error}"))
            })?);
        }
        Ok(definition)
    }

    pub(super) fn script_path(&self, store: &SessionStore) -> Option<PathBuf> {
        self.script_attachment.map(|id| self.rhai_path(store, id))
    }

    pub(super) fn skill_backup_path(&self, store: &SessionStore) -> Option<PathBuf> {
        self.skill_script
            .as_ref()
            .map(|source| self.rhai_path(store, source.backup))
    }

    fn rhai_path(&self, store: &SessionStore, attachment: Uuid) -> PathBuf {
        store
            .session_dir(self.origin.session)
            .join(super::super::attachments::ATTACHMENTS)
            .join(format!("{}-{attachment}.rhai", self.id))
    }
}

impl SessionStore {
    pub(super) fn commit_artifact_definition(
        &self,
        session: &mut Session,
        entry: Entry,
        script: Option<(&Path, &str)>,
        action: &str,
    ) -> io::Result<()> {
        if let Some((path, source)) = script {
            let save = || {
                let directory = path
                    .parent()
                    .unwrap_or_else(|| panic!("Rhai file has no parent: {}", path.display()));
                fs::create_dir_all(directory)?;
                temporary_write(directory, |file| file.write_all(source.as_bytes()))?
                    .persist_noclobber(path)
                    .map_err(|error| error.error)?;
                Ok::<_, io::Error>(())
            };
            save().map_err(|error| {
                io::Error::new(error.kind(), format!("无法{action}的 Rhai 文件：{error}"))
            })?;
        }
        if let Err(error) = self.commit_entry(session, entry) {
            let cleanup = script
                .and_then(|(path, _)| fs::remove_file(path).err())
                .map(|error| format!("（清理候选 Rhai 文件失败：{error}）"))
                .unwrap_or_default();
            return Err(io::Error::new(
                error.kind(),
                format!("无法{action}：{error}{cleanup}"),
            ));
        }
        Ok(())
    }
}
