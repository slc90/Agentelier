use super::{
    Entry, ReplyArtifact, ReplyArtifactDefinition, ReplyArtifactEvent, ReplyArtifactNode,
    ReplyArtifactParameter, ReplyArtifactState, ReplyArtifactValues, ReplyArtifactVersion,
    ReplyPlaybackSpec, Session, SessionStore,
};
use agentelier_agent_records::temporary_write;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
};
use uuid::Uuid;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactUpdate {
    pub root: Option<ReplyArtifactNode>,
    #[schemars(
        description = "Parameter definitions to add or replace by name. Use null for a name to remove it."
    )]
    #[serde(default)]
    pub parameters: BTreeMap<String, Option<ReplyArtifactParameter>>,
    pub script: Option<ReplyArtifactScriptUpdate>,
    pub playback: Option<ReplyArtifactPlaybackUpdate>,
    #[serde(default)]
    pub replacement_values: ReplyArtifactValues,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactScriptUpdate {
    Replace { source: String },
    Remove,
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactPlaybackUpdate {
    Set(ReplyPlaybackSpec),
    Remove,
}

pub struct PreparedReplyArtifactRevision {
    target: ReplyArtifactVersion,
    previous_saved: Option<Value>,
    from_live: bool,
    artifact: ReplyArtifact,
    source: Option<String>,
    effective: ReplyArtifactState,
}

pub struct ReplyArtifactRevision {
    pub session: Session,
    pub version: ReplyArtifactVersion,
    pub effective: ReplyArtifactState,
}

impl SessionStore {
    pub fn prepare_reply_artifact_revision(
        &self,
        target: ReplyArtifactVersion,
        update: ReplyArtifactUpdate,
        mounted: Option<ReplyArtifactState>,
    ) -> io::Result<PreparedReplyArtifactRevision> {
        let session = self.load(target.session)?;
        let previous = artifact_for_revision(&session, target)?;
        let from_live = mounted.is_some();
        let current = match mounted {
            Some(current) => current,
            None => previous.prepare(self, target.session)?.effective,
        };
        let mut definition = if update.script.is_some() {
            previous.definition()?
        } else {
            previous.load_definition(self)?
        };
        if let Some(root) = update.root {
            definition.root = root;
        }
        for (name, parameter) in update.parameters {
            if let Some(parameter) = parameter {
                definition.parameters.insert(name, parameter);
            } else {
                definition.parameters.remove(&name);
            }
        }
        if let Some(playback) = update.playback {
            definition.playback = match playback {
                ReplyArtifactPlaybackUpdate::Set(spec) => Some(spec),
                ReplyArtifactPlaybackUpdate::Remove => None,
            };
        }
        let mut artifact = previous.clone();
        artifact.version = target
            .version
            .checked_add(1)
            .ok_or_else(|| invalid_update("交互产物定义版本已达上限"))?;
        let source = match update.script {
            Some(ReplyArtifactScriptUpdate::Replace { source }) => {
                definition.script = Some(source.clone());
                artifact.script_attachment = Some(Uuid::new_v4());
                Some(source)
            }
            Some(ReplyArtifactScriptUpdate::Remove) => {
                definition.script = None;
                artifact.script_attachment = None;
                None
            }
            None => None,
        };
        let (saved, effective) = self
            .revision_state(&definition, target, &current, update.replacement_values)
            .map_err(invalid_update)?;
        if artifact.script_attachment.is_some() {
            definition.script = None;
        }
        artifact.definition = serde_json::to_value(definition)?;
        artifact.saved_state = Some(serde_json::to_value(saved)?);
        Ok(PreparedReplyArtifactRevision {
            target,
            previous_saved: previous.saved_state.clone(),
            from_live,
            artifact,
            source,
            effective,
        })
    }

    fn revision_state(
        &self,
        definition: &ReplyArtifactDefinition,
        target: ReplyArtifactVersion,
        current: &ReplyArtifactState,
        replacements: ReplyArtifactValues,
    ) -> Result<(ReplyArtifactState, ReplyArtifactState), String> {
        let prepared = definition.prepare(self, target.session, None)?;
        let mut values = prepared.effective.values;
        for (name, value) in &current.values {
            let Some(parameter) = definition.parameters.get(name) else {
                continue;
            };
            if parameter.accepts(value) {
                values.insert(name.clone(), value.clone());
            } else {
                values.remove(name);
            }
        }
        for (name, value) in replacements {
            let accepted = definition
                .parameters
                .get(&name)
                .is_some_and(|parameter| parameter.accepts(&value));
            if !accepted {
                return Err(format!(
                    "替换值 {name:?} 不符合新定义的参数类型、范围或取值约束"
                ));
            }
            values.insert(name, value);
        }
        let elapsed_ms = definition
            .playback
            .map(|_| current.elapsed_ms.unwrap_or_default());
        let script = prepared.script.as_ref().map(|(script, _)| script);
        if let Some(script) = script {
            values = script
                .evaluate(
                    &current.values,
                    values,
                    &ReplyArtifactEvent::Revise { elapsed_ms },
                    None,
                )?
                .values;
        }
        if let Some(name) = definition
            .parameters
            .keys()
            .find(|name| !values.contains_key(*name))
        {
            return Err(format!(
                "已生效参数 {name:?} 不符合新定义，请提供有效替换值或在 revise 事件中转换"
            ));
        }
        let saved = ReplyArtifactState {
            values,
            elapsed_ms,
            camera_views: current
                .camera_views
                .iter()
                .filter(|(id, _)| definition.root.has_spatial_canvas(id))
                .map(|(id, view)| (id.clone(), *view))
                .collect(),
        };
        definition.validate_state(&saved)?;
        let effective = if let Some(script) = script {
            ReplyArtifactState {
                values: script
                    .run(
                        &saved.values,
                        &ReplyArtifactEvent::Restore { elapsed_ms },
                        None,
                    )?
                    .values,
                elapsed_ms,
                camera_views: saved.camera_views.clone(),
            }
        } else {
            saved.clone()
        };
        Ok((saved, effective))
    }

    pub fn commit_reply_artifact_revision(
        &self,
        prepared: PreparedReplyArtifactRevision,
    ) -> io::Result<ReplyArtifactRevision> {
        let PreparedReplyArtifactRevision {
            target,
            previous_saved,
            from_live,
            artifact,
            source,
            effective,
        } = prepared;
        let _guard = self.lock();
        let mut session = self.load_unlocked(target.session)?;
        let previous = artifact_for_revision(&session, target)?;
        if !from_live && previous.saved_state != previous_saved {
            return Err(invalid_update(
                "准备更新期间已存交互状态发生变化，请读取当前状态后重试",
            ));
        }
        let mut new_attachment = None;
        if let Some(source) = source {
            let path = artifact
                .script_path(self)
                .unwrap_or_else(|| panic!("Revised reply artifact has no script attachment path"));
            let directory = path
                .parent()
                .unwrap_or_else(|| panic!("Reply artifact script attachment has no parent"));
            let save = || {
                fs::create_dir_all(directory)?;
                temporary_write(directory, |file| file.write_all(source.as_bytes()))?
                    .persist_noclobber(&path)
                    .map_err(|error| error.error)?;
                Ok::<_, io::Error>(())
            };
            save().map_err(|error| {
                io::Error::new(error.kind(), format!("无法保存交互产物 Rhai 附件：{error}"))
            })?;
            new_attachment = Some(path);
        }
        let version = ReplyArtifactVersion {
            version: artifact.version,
            ..target
        };
        if let Err(error) =
            self.commit_entry(&mut session, Entry::ReplyArtifactRevised { artifact })
        {
            if let Some(path) = new_attachment
                && let Err(cleanup) = fs::remove_file(path)
            {
                return Err(io::Error::new(
                    error.kind(),
                    format!("无法保存交互产物新版本：{error}（清理候选附件失败：{cleanup}）"),
                ));
            }
            return Err(io::Error::new(
                error.kind(),
                format!("无法保存交互产物新版本：{error}"),
            ));
        }
        Ok(ReplyArtifactRevision {
            session,
            version,
            effective,
        })
    }
}

fn artifact_for_revision(
    session: &Session,
    target: ReplyArtifactVersion,
) -> io::Result<&ReplyArtifact> {
    let artifact = session
        .reply_artifact(target.artifact)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "所属会话没有该组合产物"))?;
    if artifact.version != target.version {
        return Err(invalid_update(format!(
            "交互产物定义已变更，预期版本 {}，当前为 {}",
            target.version, artifact.version,
        )));
    }
    Ok(artifact)
}

fn invalid_update(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}
