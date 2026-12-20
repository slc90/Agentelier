use crate::{body::ReplyBody, reading::ScrollRoot};
use bevy::{
    camera::NormalizedRenderTarget,
    picking::{events::PointerPress, pointer::PointerButton},
    prelude::*,
    text::TextReadWriteMode,
    ui::{CalculatedClip, UiGlobalTransform},
    window::PrimaryWindow,
};

// A press intercepted by an overlay never bubbles through the transcript.
pub(super) fn observe_press(
    event: On<PointerPress>,
    windows: Query<&Window, With<PrimaryWindow>>,
    roots: Query<(Entity, &ComputedNode, &UiGlobalTransform), With<ScrollRoot>>,
    parents: Query<&ChildOf>,
    bodies: Query<(Entity, &ReplyBody, &Children)>,
    nodes: Query<(&ComputedNode, &UiGlobalTransform, Option<&CalculatedClip>)>,
    texts: Query<Entity, With<TextReadWriteMode>>,
    spans: Query<(), With<TextSpan>>,
    names: Query<&Name>,
) {
    if event.button != PointerButton::Primary
        || event.entity != event.original_event_target()
        || !tracing::enabled!(tracing::Level::DEBUG)
    {
        return;
    }
    let NormalizedRenderTarget::Window(window) = event.pointer.target else {
        return;
    };
    let Ok(window) = windows.get(window.entity()) else {
        return;
    };
    let Ok((root, viewport, transform)) = roots.single() else {
        return;
    };
    let point = event.pointer.position * window.scale_factor();
    if !viewport.contains_point(*transform, point) {
        return;
    }
    let target = event.entity;
    let in_chat = target == root || parents.iter_ancestors(target).any(|id| id == root);
    let hit = |id: Entity| {
        nodes.get(id).is_ok_and(|(node, transform, clip)| {
            node.contains_point(*transform, point)
                && clip.is_none_or(|clip| clip.contains_point(point))
        })
    };
    let text = texts
        .iter()
        .find(|&id| hit(id) && parents.iter_ancestors(id).any(|id| id == root));
    let bounds = text
        .and_then(|id| nodes.get(id).ok())
        .map(|(node, transform, _)| {
            Rect::from_center_size(transform.transform_point2(Vec2::ZERO), node.size())
        });
    let reply = bodies.iter().find(|(id, ..)| hit(*id));
    let role = match names.get(target).map(Name::as_str) {
        Ok(
            name @ ("MarkdownParagraph"
            | "MarkdownTableCell"
            | "MarkdownTable"
            | "ChatReplyRaw"
            | "ChatReplyBody"
            | "ChatTranscriptScroll"
            | "ChatTranscript"),
        ) => name,
        _ if spans.contains(target) => "TextSpan",
        _ if texts.contains(target) => "text",
        _ => "other",
    };
    tracing::debug!(pointer = ?event.pointer.id, ?target, role, in_chat, ?point, ?text, ?bounds,
        content_root = ?reply.map(|(_, _, slots)| slots[0]), formatted = ?reply.map(|(_, body, _)| body.formatted),
        "聊天区主键按下（物理像素）");
}
