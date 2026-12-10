use crate::{artifacts::address_scene, transcript};
use agentelier_bridge_connection::{ArtifactId, PreparedReplyArtifactNode, Session, SessionId};
use agentelier_ui_agent_host::InteractiveArtifactRoot;
use agentelier_ui_theme::{REPLY_ARTIFACT_COLUMN_WIDTH, REPLY_ARTIFACT_GAP};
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
        .and_then(|artifact| artifact.prepare().map_err(|error| error.to_string()));
    let (content, error): (Box<dyn Scene>, Option<String>) = match definition {
        Ok(root) => (node_scene(root, font, &format!("{address}/root")), None),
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

fn node_scene(
    node: PreparedReplyArtifactNode,
    font: &Handle<Font>,
    address: &str,
) -> Box<dyn Scene> {
    match node {
        PreparedReplyArtifactNode::Markdown(markdown) => {
            let text = agentelier_markdown::scene(&markdown, font);
            Box::new(bsn! { @address_scene(address.to_owned()) @text })
        }
        PreparedReplyArtifactNode::Row(children) => {
            let children = children
                .into_iter()
                .enumerate()
                .map(|(index, child)| {
                    let width = match &child {
                        PreparedReplyArtifactNode::Column {
                            preferred_width, ..
                        } => preferred_width.unwrap_or(REPLY_ARTIFACT_COLUMN_WIDTH),
                        _ => REPLY_ARTIFACT_COLUMN_WIDTH,
                    };
                    let scene = node_scene(child, font, &format!("{address}/{index}"));
                    bsn! {
                        Node { flex_basis: px(width), min_width: px(0), max_width: percent(100),
                            flex_grow: 1.0 }
                        Children [@{scene}]
                    }
                })
                .collect::<Vec<_>>();
            Box::new(bsn! {
                Name("ChatReplyArtifactRow")
                @address_scene(address.to_owned())
                Node { width: percent(100), min_width: px(0), flex_wrap: FlexWrap::Wrap,
                    column_gap: px(REPLY_ARTIFACT_GAP), row_gap: px(REPLY_ARTIFACT_GAP) }
                Children [{children}]
            })
        }
        PreparedReplyArtifactNode::Column { children, .. } => {
            column_scene("ChatReplyArtifactColumn", children, font, address)
        }
        PreparedReplyArtifactNode::List(children) => {
            column_scene("ChatReplyArtifactList", children, font, address)
        }
    }
}

fn column_scene(
    name: &'static str,
    children: Vec<PreparedReplyArtifactNode>,
    font: &Handle<Font>,
    address: &str,
) -> Box<dyn Scene> {
    let children = children
        .into_iter()
        .enumerate()
        .map(|(index, child)| node_scene(child, font, &format!("{address}/{index}")))
        .collect::<Vec<_>>();
    Box::new(bsn! {
        Name(name)
        @address_scene(address.to_owned())
        Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column,
            row_gap: px(REPLY_ARTIFACT_GAP) }
        Children [{children}]
    })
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
