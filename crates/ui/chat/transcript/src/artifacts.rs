use agentelier_bridge_connection::SliderVersion;
use agentelier_bridge_connection::{
    Artifact, ArtifactId, ArtifactMedia, ReplyArtifactVersion, Session, TurnId,
};
use agentelier_ui_chat_session::address_scene;
use bevy::prelude::*;
use std::{collections::HashSet, ops::Range};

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
        reference: SliderVersion,
    },
    Interactive {
        range: Range<usize>,
        reference: ReplyArtifactVersion,
    },
}

#[derive(Component, Clone)]
pub(super) struct MediaBlock(pub Option<Artifact>);

pub(super) fn parts(raw: &str, complete: bool, session: &Session, turn: TurnId) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut offset = 0;
    let mut interactive = HashSet::new();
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
            let id = id.parse::<ArtifactId>().ok();
            let range = start..end;
            let part = if let Some(artifact) = id.and_then(|id| session.reply_artifact(id)) {
                if turn != artifact.origin.turn || !interactive.insert(artifact.id) {
                    continue;
                }
                Part::Interactive {
                    range,
                    reference: ReplyArtifactVersion {
                        session: session.id,
                        artifact: artifact.id,
                        version: artifact.version,
                    },
                }
            } else if let Some(slider) = id.and_then(|id| session.slider(id)) {
                Part::Slider {
                    range,
                    reference: SliderVersion {
                        session: session.id,
                        artifact: slider.id,
                        version: slider.version,
                    },
                }
            } else {
                Part::Media {
                    range,
                    artifact: id.and_then(|id| session.artifact(id)).cloned(),
                }
            };
            if start != offset {
                parts.push(Part::Markdown(offset..start));
            }
            parts.push(part);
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
    let (kind, width, content): (_, _, Box<dyn Scene>) = match block.0.as_ref() {
        Some(Artifact {
            media: ArtifactMedia::Image { .. },
            ..
        }) => (
            "ChatArtifactImage",
            Val::Auto,
            Box::new(label("正在加载图片…")),
        ),
        Some(audio) => (
            "ChatArtifactAudio",
            percent(100),
            Box::new(crate::artifact_audio::scene(
                crate::artifact_audio::AudioSource::Artifact(audio.clone()),
                &address,
            )),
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
    bsn! { Text(text) @agentelier_markdown::message_ink() }
}

#[derive(Component)]
pub(super) struct InlineSticker;

pub(super) fn sticker(
    text: &str,
    session: &Session,
    address: &str,
    occurrence: &std::cell::Cell<usize>,
) -> Option<(Range<usize>, Box<dyn Scene>)> {
    for (start, _) in text.match_indices(PREFIX) {
        let end = start + text[start..].find(']')? + 1;
        let Some(image) = marker_id(&text[start..end])
            .and_then(|id| id.parse().ok())
            .and_then(|id| session.artifact(id))
            .filter(|a| a.sticker && matches!(a.media, ArtifactMedia::Image { .. }))
        else {
            continue;
        };
        let number = occurrence.get();
        occurrence.set(number + 1);
        let address = format!("{address}/sticker/{}/{number}", image.id);
        let block = MediaBlock(Some(image.clone()));
        return Some((
            start..end,
            Box::new(bsn! {
                Name("ChatInlineSticker") @address_scene(address)
                template(move |_|Ok(block.clone())) template(|_|Ok(InlineSticker))
                @crate::artifact_export::interaction()
                Node { width:percent(100),height:percent(100),align_items:AlignItems::Center,justify_content:JustifyContent::Center,overflow:Overflow::clip() }
                Children [@label("…")-- @crate::artifact_export::status()]
            }),
        ));
    }
    None
}
