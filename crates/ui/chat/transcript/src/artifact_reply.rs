use crate::{artifacts::address_scene, transcript};
use agentelier_bridge_connection::{ArtifactId, ReplyArtifactNode, Session, SessionId};
use agentelier_ui_agent_host::InteractiveArtifactRoot;
use bevy::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReplyArtifactReference {
    pub session: SessionId,
    pub artifact: ArtifactId,
    pub version: u32,
}

pub(super) fn scene(
    reference: ReplyArtifactReference,
    session: &Session,
    font: &Handle<Font>,
    address: String,
) -> impl Scene + use<> {
    let address = format!("{}/{}/{address}", reference.session, reference.artifact);
    let definition = (session.id == reference.session)
        .then(|| session.reply_artifact(reference.artifact))
        .flatten()
        .filter(|artifact| artifact.version == reference.version)
        .ok_or_else(|| "找不到所属会话的产物定义版本".to_owned())
        .and_then(|artifact| artifact.definition().map_err(|error| error.to_string()));
    let (content, error): (Box<dyn Scene>, Option<String>) = match definition {
        Ok(definition) => match definition.root {
            ReplyArtifactNode::Markdown { markdown } => {
                (Box::new(agentelier_markdown::scene(&markdown, font)), None)
            }
        },
        Err(reason) => {
            let message = format!("交互产物无法恢复：{reason}");
            let label = message.clone();
            (
                Box::new(bsn! {
                    Text(label) @transcript::message_ink()
                    TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
                    Node { width: percent(100), min_width: px(0) }
                }),
                Some(message),
            )
        }
    };
    bsn! {
        Name("ChatReplyArtifact")
        InteractiveArtifactRoot
        @address_scene(address)
        @debug_mount(reference, error)
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column }
        Children [@{content}]
    }
}

#[cfg(feature = "brp")]
#[derive(Component, Clone)]
pub(super) struct DebugMount {
    pub reference: ReplyArtifactReference,
    pub error: Option<String>,
}

fn debug_mount(_reference: ReplyArtifactReference, _error: Option<String>) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(DebugMount { reference: _reference, error: _error.clone() }))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}
