use crate::{
    artifacts::{Part, UNAVAILABLE},
    body::{HORIZONTAL_PADDING, ReplyBody},
    projection::{EntryKey, ReplyLine},
};
use agentelier_bridge_connection::{ArtifactMedia, AssistantPhase};
use bevy::{clipboard::Clipboard, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    icon::WidgetryIcon,
};

const BUTTON_SIZE: f32 = 32.0;
const BUTTON_INSET: f32 = 8.0;
const ICON_SIZE: u32 = 19;

#[derive(Component)]
pub(super) struct CopyReply;

pub(super) fn scene(address: String) -> impl Scene {
    let state = |background, foreground| WidgetryButtonStateColorOverrides {
        background: Some(background),
        border: Some(Color::NONE),
        foreground: Some(foreground),
    };
    let colors = WidgetryButtonColorOverrides {
        normal: state(
            Color::srgba_u8(255, 248, 228, 170),
            agentelier_ui_theme::CONTROL,
        ),
        hovered: state(agentelier_ui_theme::SELECTED, agentelier_ui_theme::TEXT),
        pressed: state(agentelier_ui_theme::HOVER, agentelier_ui_theme::FOCUS),
        ..default()
    };
    bsn! {
        Name("ChatCopyReply")
        @WidgetryButton {
            @colors: colors,
            @children: bsn_list! {
                @WidgetryIcon {
                    @path: {agentelier_ui_assets::copy_reply_icon()},
                    @max_size: {Some(UVec2::splat(ICON_SIZE))}
                }
                Pickable::IGNORE
            }
        }
        Node { display: Display::None, position_type: PositionType::Absolute,
            top: px(BUTTON_INSET), right: px(BUTTON_INSET), width: px(BUTTON_SIZE),
            height: px(BUTTON_SIZE), min_height: px(BUTTON_SIZE),
            border_radius: BorderRadius::MAX, border: UiRect::ZERO, padding: UiRect::ZERO }
        @agentelier_ui_theme::surface(agentelier_ui_theme::Wash::Glaze)
        template(|_| Ok(AccessibleLabel::new("复制整条回复")))
        template(|_| Ok(CopyReply))
        @button_address(address)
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
        let (display, right_padding, min_height) = if copyable(reply) {
            let reserved = px(BUTTON_SIZE + 2.0 * BUTTON_INSET);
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

fn copyable(reply: &ReplyLine) -> bool {
    reply.terminal && reply.phase == Some(AssistantPhase::FinalAnswer)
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
        .unwrap_or_else(|error| panic!("Missing source for the final answer: {error}"));
    if rows.get(parent.parent()).is_ok_and(copyable) {
        clipboard
            .set_text(clipboard_text(body))
            .unwrap_or_else(|error| panic!("Could not copy the final answer: {error}"));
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

fn button_address(_address: String) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat", format!("{_address}/copy"),
        )))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}
