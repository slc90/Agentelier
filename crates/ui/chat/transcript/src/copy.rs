use crate::{body::ReplyBody, projection::ReplyLine};
use agentelier_bridge_connection::AssistantPhase;
use bevy::{clipboard::Clipboard, prelude::*, ui_widgets::Activate};
use bevy_widgetry::{button::WidgetryButton, text::WidgetryText};

#[derive(Component)]
pub(super) struct CopyReply;

pub(super) fn scene(address: String) -> impl Scene {
    bsn! {
        Name("ChatCopyReply")
        @WidgetryButton {
            @children: bsn_list! { Text("复制") WidgetryText }
        }
        Node { display: Display::None, position_type: PositionType::Absolute,
            top: px(6), right: px(0), min_height: px(28), padding: UiRect::axes(px(8), px(2)) }
        template(|_| Ok(CopyReply))
        @button_address(address)
        on(copy)
    }
}

pub(super) fn visibility(
    rows: Query<(&ReplyLine, &Children), Changed<ReplyLine>>,
    mut buttons: Query<&mut Node, With<CopyReply>>,
) {
    for (reply, children) in &rows {
        let display = if copyable(reply) {
            Display::Flex
        } else {
            Display::None
        };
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
    rows: Query<(&ReplyLine, &Children)>,
    bodies: Query<&ReplyBody>,
    mut clipboard: ResMut<Clipboard>,
) {
    let row = parents
        .get(event.entity)
        .unwrap_or_else(|error| panic!("Missing copy button parent: {error}"))
        .parent();
    if let Ok((reply, children)) = rows.get(row)
        && copyable(reply)
    {
        let body = children
            .iter()
            .find_map(|entity| bodies.get(entity).ok())
            .unwrap_or_else(|| panic!("Missing source for the final answer"));
        clipboard
            .set_text(&body.raw)
            .unwrap_or_else(|error| panic!("Could not copy the final answer: {error}"));
    }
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
