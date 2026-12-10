use super::{ArtifactId, Entry, Session, SessionStore, TaskOrigin};
use pulldown_cmark::{Event, Options, Parser, Tag};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyArtifactDefinition {
    pub root: ReplyArtifactNode,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyArtifactNode {
    Markdown {
        #[schemars(
            description = "Displayable Markdown text with formatting and lists. Embedded images and raw HTML are unavailable here."
        )]
        markdown: String,
    },
}

impl ReplyArtifactDefinition {
    fn validate(&self) -> Result<(), &'static str> {
        match &self.root {
            ReplyArtifactNode::Markdown { markdown } => validate_markdown(markdown),
        }
    }
}

fn validate_markdown(markdown: &str) -> Result<(), &'static str> {
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_MATH;
    let mut visible = false;
    for event in Parser::new_ext(markdown, options) {
        match event {
            Event::Start(Tag::Image { .. }) => return Err("root.markdown 不能嵌入图片"),
            Event::Html(_) | Event::InlineHtml(_) => return Err("root.markdown 不能嵌入 HTML"),
            Event::Text(text)
            | Event::Code(text)
            | Event::InlineMath(text)
            | Event::DisplayMath(text) => visible |= !text.trim().is_empty(),
            Event::Rule | Event::TaskListMarker(_) => visible = true,
            _ => (),
        }
    }
    if !visible {
        return Err("root.markdown 必须包含可显示的内容");
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReplyArtifact {
    pub id: ArtifactId,
    pub origin: TaskOrigin,
    pub version: u32,
    // Decode at the reply marker so a malformed definition only affects its own mount.
    #[serde(default)]
    definition: serde_json::Value,
}

impl ReplyArtifact {
    pub fn definition(&self) -> io::Result<ReplyArtifactDefinition> {
        let definition: ReplyArtifactDefinition =
            serde_json::from_value(self.definition.clone())
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        definition
            .validate()
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
        Ok(definition)
    }
}

impl Session {
    pub fn reply_artifact(&self, id: ArtifactId) -> Option<&ReplyArtifact> {
        self.reply_artifacts.get(&id)
    }
}

impl SessionStore {
    pub fn publish_reply_artifact(
        &self,
        session: &mut Session,
        origin: TaskOrigin,
        definition: ReplyArtifactDefinition,
    ) -> io::Result<ReplyArtifact> {
        assert_eq!(
            session.id, origin.session,
            "Reply artifact belongs to another session"
        );
        definition
            .validate()
            .map_err(|reason| io::Error::new(io::ErrorKind::InvalidInput, reason))?;
        let artifact = ReplyArtifact {
            id: ArtifactId::new(),
            origin,
            version: 1,
            definition: serde_json::to_value(definition)?,
        };
        let _guard = self.lock();
        self.commit_entry(
            session,
            Entry::ReplyArtifactDefined {
                artifact: artifact.clone(),
            },
        )
        .map_err(|error| io::Error::new(error.kind(), format!("无法保存交互产物：{error}")))?;
        Ok(artifact)
    }
}
