//! BRP diagnostics for the first presented text and subsequent growth of a live reply.

use crate::{
    artifacts::Part,
    body::ReplyBody,
    projection::{EntryKey, ReplyLine},
};
use agentelier_bridge_connection::{ChatEvent, ConnectionEvent, MessageId, SessionId};
use agentelier_ui_agent_host::AgentMessage;
use agentelier_ui_chat_session::Chat;
use bevy::{
    camera::{CameraOutputMode, NormalizedRenderTarget},
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        camera::ExtractedCamera,
        sync_world::MainEntity,
        view::{ViewTarget, window::ExtractedWindow},
    },
    ui_render::{ExtractedUiItem, ExtractedUiNodes},
    window::PrimaryWindow,
};
use std::time::Instant;

#[derive(Clone, Copy)]
struct ReplyFrame {
    response: MessageId,
    window: Entity,
    text: Entity,
    bytes: usize,
    complete: bool,
}

#[derive(Resource, Default)]
struct Candidate(Option<ReplyFrame>);

#[derive(Resource, Default)]
struct Pending {
    frame: Option<ReplyFrame>,
    acquired: bool,
}

struct Stream {
    response: MessageId,
    first: Instant,
    changed: Instant,
    bytes: usize,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<agentelier_ui_runtime::brp::BrpRegistrationPlugin>() {
        return;
    }
    app.init_resource::<Candidate>().add_systems(Last, observe);
    app.sub_app_mut(RenderApp)
        .init_resource::<Pending>()
        .add_systems(ExtractSchedule, extract)
        .add_systems(
            Render,
            acquire
                .after(RenderSystems::Prepare)
                .before(RenderSystems::Render),
        )
        .add_systems(
            Render,
            present
                .after(RenderSystems::Render)
                .before(RenderSystems::Cleanup),
        );
}

fn observe(
    mut events: MessageReader<AgentMessage>,
    mut active: Local<Option<(SessionId, MessageId)>>,
    chat: Res<Chat>,
    windows: Query<(Entity, &Window), With<PrimaryWindow>>,
    rows: Query<(&EntryKey, &ReplyLine, &Children)>,
    bodies: Query<(&ReplyBody, &Children)>,
    children: Query<&Children>,
    texts: Query<(), With<Text>>,
    mut candidate: ResMut<Candidate>,
) {
    candidate.0 = None;
    let selected = chat.session().map(|session| session.id);
    let mut complete = false;
    for event in events.read() {
        let ConnectionEvent::Chat(event) = &event.0 else {
            continue;
        };
        match event {
            ChatEvent::ResponseStarted {
                session, response, ..
            } if Some(*session) == selected => {
                *active = Some((*session, *response));
                complete = false;
            }
            ChatEvent::ResponseRecorded { response, .. }
            | ChatEvent::ResponseRejected { response, .. }
                if active.is_some_and(|(_, id)| id == *response) =>
            {
                complete = true
            }
            ChatEvent::Finished { session, .. } if Some(session.id) == selected => complete = true,
            _ => {}
        }
    }
    let Some((session, response)) = *active else {
        return;
    };
    if complete || Some(session) != selected {
        *active = None;
    }
    let Ok((window, target)) = windows.single() else {
        return;
    };
    if Some(session) != selected || !target.visible {
        return;
    }
    candidate.0 = rows.iter().find_map(|(key, line, parts)| {
        if line.speech
            || !line
                .sources
                .iter()
                .any(|source| source.response == response)
        {
            return None;
        }
        let (body, slots) = bodies.get(*parts.get(key.body_index())?).ok()?;
        if body.raw.is_empty() || !matches!(body.parts.as_slice(), [Part::Markdown(_)]) {
            return None;
        }
        // The first slot contains the reply itself, excluding copy actions and status labels.
        let text = children
            .iter_descendants(slots[0])
            .find(|&node| texts.contains(node))?;
        Some(ReplyFrame {
            response,
            window,
            text,
            bytes: body.raw.len(),
            complete,
        })
    });
}

fn extract(candidate: Extract<Res<Candidate>>, mut pending: ResMut<Pending>) {
    pending.frame = candidate.0;
    pending.acquired = false;
}

fn acquire(mut pending: ResMut<Pending>, windows: Query<(&MainEntity, &ExtractedWindow)>) {
    if let Some(frame) = pending.frame {
        pending.acquired = windows
            .iter()
            .any(|(id, window)| id.id() == frame.window && window.swap_chain_texture.is_some());
    }
}

fn present(
    pending: Res<Pending>,
    windows: Query<(&MainEntity, &ExtractedWindow)>,
    cameras: Query<(&ViewTarget, &ExtractedCamera)>,
    nodes: Res<ExtractedUiNodes>,
    mut stream: Local<Option<Stream>>,
) {
    let Some(frame) = pending.frame.filter(|_| pending.acquired) else {
        return;
    };
    let Some((camera, nodes)) = nodes.uinodes.get(&MainEntity::from(frame.text)) else {
        return;
    };
    let Ok((view, camera)) = cameras.get(*camera) else {
        return;
    };
    if !view.needs_present()
        || !matches!(camera.output_mode, CameraOutputMode::Write { .. })
        || !matches!(camera.target, Some(NormalizedRenderTarget::Window(window)) if window.entity() == frame.window)
        || !windows
            .iter()
            .any(|(id, window)| id.id() == frame.window && window.swap_chain_texture.is_none())
    {
        return;
    }
    let Some(size) = camera.physical_target_size else {
        return;
    };
    let bounds = Rect::from_corners(Vec2::ZERO, size.as_vec2());
    let visible = nodes.values().any(|node| {
        let ExtractedUiItem::Glyphs { glyphs } = &node.item else {
            return false;
        };
        glyphs.iter().any(|glyph| {
            let point = node.transform.transform_point2(glyph.translation);
            glyph.color.alpha > 0.0
                && bounds.contains(point)
                && node
                    .clip
                    .as_ref()
                    .is_none_or(|clip| clip.contains_point(point))
        })
    });
    if !visible {
        return;
    }
    let now = Instant::now();
    if stream
        .as_ref()
        .is_some_and(|current| current.response != frame.response)
    {
        *stream = None;
    }
    let current = stream.get_or_insert_with(|| {
        tracing::debug!(response = %frame.response, bytes = frame.bytes, "主窗口已呈现回复首个正文帧");
        Stream {response:frame.response, first:now, changed:now, bytes:frame.bytes}
    });
    if current.bytes != frame.bytes {
        current.changed = now;
        current.bytes = frame.bytes;
    }
    if frame.complete {
        tracing::debug!(response = %frame.response, bytes = frame.bytes,
            stream_ms = current.changed.duration_since(current.first).as_millis(),
            "主窗口已呈现回复完成帧");
        *stream = None;
    }
}
