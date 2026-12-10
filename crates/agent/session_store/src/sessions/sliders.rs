use super::{
    ArtifactId, Entry, Session, SessionId, SessionStore, TaskOrigin, attachments::ATTACHMENTS,
};
use crate::{SliderInput, SliderScript};
use agentelier_agent_records::temporary_write;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};
use uuid::Uuid;

mod update;
pub use update::{SliderRevision, SliderUpdate};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SliderDefinition {
    pub input: SliderInput,
}

impl SliderDefinition {
    pub fn validate(&self) -> io::Result<()> {
        self.input.validate().map_err(invalid_input)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct SliderVersion {
    pub session: SessionId,
    pub artifact: ArtifactId,
    pub version: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SliderArtifact {
    pub id: ArtifactId,
    pub origin: TaskOrigin,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_value: Option<f64>,
    // Decode the definition at its reference so invalid data remains a local error.
    definition: serde_json::Value,
    script: Uuid,
}

pub struct LoadedSlider {
    pub artifact: SliderArtifact,
    pub definition: SliderDefinition,
    pub source: String,
}

impl Session {
    pub fn slider(&self, id: ArtifactId) -> Option<&SliderArtifact> {
        self.sliders.get(&id)
    }
}

impl SessionStore {
    pub fn publish_slider(
        &self,
        session: &mut Session,
        origin: TaskOrigin,
        definition: SliderDefinition,
        source: &str,
    ) -> io::Result<(SliderArtifact, String)> {
        assert_eq!(
            session.id, origin.session,
            "Slider belongs to another session"
        );
        definition.validate()?;
        let result = SliderScript::compile(definition.input.clone(), source)
            .and_then(|script| script.initial())
            .map_err(invalid_input)?;
        let artifact = SliderArtifact {
            id: ArtifactId::new(),
            origin,
            version: 1,
            saved_value: None,
            definition: serde_json::to_value(definition)?,
            script: Uuid::new_v4(),
        };
        let _guard = self.lock();
        let _base = self.base_for_write(session.id)?;
        self.save_slider_script(&artifact, source)?;
        self.commit_entry(
            session,
            Entry::SliderDefined {
                artifact: artifact.clone(),
            },
        )
        .map_err(|error| io::Error::new(error.kind(), format!("无法保存滑块定义：{error}")))?;
        Ok((artifact, result))
    }

    pub fn load_slider(
        &self,
        session: SessionId,
        id: ArtifactId,
    ) -> io::Result<Option<LoadedSlider>> {
        let _guard = self.lock();
        let mut session = self.read_base(session)?;
        self.replay_log(&mut session)?;
        session
            .slider(id)
            .cloned()
            .map(|artifact| {
                let definition = artifact.definition()?;
                let source = self.read_slider_script(&artifact)?;
                Ok(LoadedSlider {
                    artifact,
                    definition,
                    source,
                })
            })
            .transpose()
    }

    pub fn slider_value(
        &self,
        session: SessionId,
        id: ArtifactId,
    ) -> io::Result<Option<(u32, f64)>> {
        let _guard = self.lock();
        let mut session = self.read_base(session)?;
        self.replay_log(&mut session)?;
        let Some(artifact) = session.slider(id) else {
            return Ok(None);
        };
        let definition = artifact.definition()?;
        let value = artifact.saved_value.unwrap_or(definition.input.initial);
        if !definition.input.contains(value) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "已保存的滑块值超出当前定义",
            ));
        }
        Ok(Some((artifact.version, value)))
    }

    pub fn save_slider_value(
        &self,
        version: SliderVersion,
        value: f64,
    ) -> io::Result<Option<Session>> {
        let _guard = self.lock();
        let mut session = match self.load_unlocked(version.session) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let Some(artifact) = session
            .slider(version.artifact)
            .filter(|artifact| artifact.version == version.version)
        else {
            return Ok(None);
        };
        if artifact.saved_value == Some(value) {
            return Ok(None);
        }
        let definition = artifact.definition()?;
        if !definition.input.contains(value) {
            return Err(invalid_input("待保存的滑块值超出当前定义"));
        }
        self.commit_entry(&mut session, Entry::SliderValueSaved { version, value })?;
        Ok(Some(session))
    }

    fn save_slider_script(&self, artifact: &SliderArtifact, source: &str) -> io::Result<()> {
        let directory = self.session_dir(artifact.origin.session).join(ATTACHMENTS);
        let save = || {
            fs::create_dir_all(&directory)?;
            temporary_write(&directory, |file| file.write_all(source.as_bytes()))?
                .persist_noclobber(self.slider_script_path(artifact))
                .map_err(|error| error.error)?;
            Ok::<_, io::Error>(())
        };
        save().map_err(|error| io::Error::new(error.kind(), format!("无法保存 Rhai 附件：{error}")))
    }

    fn slider_script_path(&self, artifact: &SliderArtifact) -> PathBuf {
        self.session_dir(artifact.origin.session)
            .join(ATTACHMENTS)
            .join(format!("{}-{}.rhai", artifact.id, artifact.script))
    }

    fn read_slider_script(&self, artifact: &SliderArtifact) -> io::Result<String> {
        fs::read_to_string(self.slider_script_path(artifact))
            .map_err(|error| io::Error::new(error.kind(), format!("无法读取 Rhai 附件：{error}")))
    }
}

fn invalid_input(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error.to_string())
}

impl SliderArtifact {
    fn definition(&self) -> io::Result<SliderDefinition> {
        let mut stored = self.definition.clone();
        if let Some(fields) = stored.as_object_mut() {
            fields.remove("appearance");
        }
        let definition: SliderDefinition = serde_json::from_value(stored).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidData, format!("滑块定义无效：{error}"))
        })?;
        definition.validate()?;
        Ok(definition)
    }
}
