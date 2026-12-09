use crate::artifact_slider::SliderReference;
use agentelier_bridge_connection::{Artifact, ArtifactId, ArtifactMedia, Session};
use bevy::prelude::*;
use std::ops::Range;

const PREFIX: &str = "::artifact[";
pub(super) const UNAVAILABLE: &str = "［产物不可用］";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Markdown(Range<usize>),
    Media {
        range: Range<usize>,
        artifact: Option<Artifact>,
    },
    Slider {
        range: Range<usize>,
        reference: SliderReference,
    },
}

#[derive(Component, Clone)]
pub(super) struct MediaBlock(pub Option<Artifact>);

pub(super) fn parts(raw: &str, complete: bool, session: &Session) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut offset = 0;
    if raw.contains(PREFIX) {
        for range in agentelier_markdown::top_level_paragraphs(raw) {
            let source = &raw[range.clone()];
            let Some(id) = marker_id(source.trim()) else {
                continue;
            };
            let start = range.start;
            let end = start + source.trim_end_matches(['\r', '\n']).len();
            let rest = &raw[end..];
            if !complete
                && rest.trim().is_empty()
                && rest.bytes().filter(|&byte| byte == b'\n').take(2).count() < 2
            {
                continue;
            }
            if start != offset {
                parts.push(Part::Markdown(offset..start));
            }
            let id = id.parse::<ArtifactId>().ok();
            let range = start..end;
            if let Some(slider) = id.and_then(|id| session.slider(id)) {
                parts.push(Part::Slider {
                    range,
                    reference: SliderReference {
                        session: session.id,
                        artifact: slider.id,
                        version: slider.version,
                    },
                });
            } else {
                parts.push(Part::Media {
                    range,
                    artifact: id.and_then(|id| session.artifact(id)).cloned(),
                });
            }
            offset = end;
        }
    }
    if offset < raw.len() || parts.is_empty() {
        parts.push(Part::Markdown(offset..raw.len()));
    }
    parts
}

fn marker_id(paragraph: &str) -> Option<&str> {
    let id = paragraph.strip_prefix(PREFIX)?.strip_suffix(']')?;
    (!id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')))
    .then_some(id)
}

pub(super) fn scene(artifact: Option<Artifact>, address: String) -> impl Scene {
    let block = MediaBlock(artifact);
    let (kind, width, content): (_, _, Box<dyn Scene>) =
        match block.0.as_ref().map(|artifact| artifact.media) {
            Some(ArtifactMedia::Image { .. }) => (
                "ChatArtifactImage",
                Val::Auto,
                Box::new(label("正在加载图片…")),
            ),
            Some(ArtifactMedia::Audio { duration, .. }) => (
                "ChatArtifactAudio",
                percent(100),
                Box::new(crate::artifact_audio::scene(duration, &address)),
            ),
            None => (
                "ChatArtifactUnavailable",
                Val::Auto,
                Box::new(label(UNAVAILABLE)),
            ),
        };
    bsn! {
        Name(kind)
        template(move |_| Ok(block.clone()))
        @address_scene(address)
        @crate::artifact_export::interaction()
        Node { width, min_width: px(0), max_width: percent(100), flex_direction: FlexDirection::Column, align_self: AlignSelf::Start }
        Children [@{content}-- @crate::artifact_export::status()]
    }
}

fn label(text: &'static str) -> impl Scene {
    bsn! { Text(text) @crate::transcript::message_ink() }
}

pub(super) fn address_scene(_address: String) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! { template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new("chat", _address.clone()))) };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}
