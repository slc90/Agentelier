use crate::{
    artifacts::{Part, UNAVAILABLE},
    body::{HORIZONTAL_PADDING, ReplyBody},
    projection::{EntryKey, ReplyLine},
};
use agentelier_bridge_connection::ArtifactMedia;
use agentelier_markdown::COPY_SPACE;
use bevy::{clipboard::Clipboard, prelude::*, ui_widgets::Activate};

#[derive(Component)]
pub(super) struct CopyReply;

pub(super) fn scene(address: String) -> impl Scene {
    bsn! {
        @agentelier_markdown::copy_button(address, Display::None)
        template(|_| Ok(CopyReply))
        on(copy)
    }
}

pub(super) fn visibility(
    rows: Query<(&EntryKey, &ReplyLine, &Children), Changed<ReplyLine>>,
    mut bodies: Query<(&Children, &mut Node), (With<ReplyBody>, Without<CopyReply>)>,
    mut buttons: Query<&mut Node, (With<CopyReply>, Without<ReplyBody>)>,
) {
    for (key, reply, children) in &rows {
        let (children, mut body) = bodies
            .get_mut(children[key.body_index()])
            .unwrap_or_else(|error| panic!("Missing reply body: {error}"));
        let (display, right_padding, min_height) = if reply.terminal {
            let reserved = px(COPY_SPACE);
            (Display::Flex, reserved, reserved)
        } else {
            (Display::None, px(HORIZONTAL_PADDING), Val::Auto)
        };
        body.reborrow()
            .map_unchanged(|node| &mut node.padding.right)
            .set_if_neq(right_padding);
        body.map_unchanged(|node| &mut node.min_height)
            .set_if_neq(min_height);
        for child in children.iter() {
            if let Ok(button) = buttons.get_mut(child) {
                button
                    .map_unchanged(|node| &mut node.display)
                    .set_if_neq(display);
            }
        }
    }
}

fn copy(
    event: On<Activate>,
    parents: Query<&ChildOf, With<CopyReply>>,
    rows: Query<&ReplyLine>,
    bodies: Query<(&ReplyBody, &ChildOf)>,
    mut clipboard: ResMut<Clipboard>,
) {
    let body_entity = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing copy button parent: {error}"))
        .parent();
    let (body, parent) = bodies
        .get(body_entity)
        .unwrap_or_else(|error| panic!("Missing source for the reply: {error}"));
    if rows.get(parent.parent()).is_ok_and(|reply| reply.terminal) {
        clipboard
            .set_text(clipboard_text(body))
            .unwrap_or_else(|error| panic!("Could not copy the reply: {error}"));
    }
}

fn clipboard_text(body: &ReplyBody) -> String {
    let mut result = String::with_capacity(body.raw.len());
    for part in &body.parts {
        match part {
            Part::Markdown(range) => result.push_str(&body.raw[range.clone()]),
            Part::Slider { .. } => result.push_str("［滑块］"),
            Part::Interactive { .. } => result.push_str("［交互产物］"),
            Part::Media { artifact: None, .. } => result.push_str(UNAVAILABLE),
            Part::Media {
                artifact: Some(artifact),
                ..
            } => {
                let label = match artifact.media {
                    ArtifactMedia::Image { .. } => "图片",
                    ArtifactMedia::Audio { .. } => "音频",
                };
                result.push('［');
                result.push_str(label);
                if let Some(name) = &artifact.name {
                    result.push('：');
                    let line = name
                        .lines()
                        .map(str::trim)
                        .filter(|line| !line.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    result.push_str(&line);
                }
                result.push('］');
            }
        }
    }
    result
}
