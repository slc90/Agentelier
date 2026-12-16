use agentelier_bridge_connection::SessionId;
use agentelier_ui_chat_activity::ChatActivity;
use agentelier_ui_chat_session::{Chat, SessionSystems};
use bevy::{prelude::*, window::RequestRedraw};

const DUSK: Color = Color::srgb_u8(54, 42, 83);
const CREAM: Color = Color::srgb_u8(255, 244, 224);
const GOLD: Color = Color::srgb_u8(255, 218, 128);
const FADE_SECONDS: f32 = 0.22;
const PULSE_SECONDS: f32 = 2.6;

#[derive(Component, FromTemplate)]
struct Badge {
    star: Entity,
    label: Entity,
    session: Option<SessionId>,
    opacity: f32,
}

pub(super) fn install(app: &mut App) {
    app.add_systems(Update, animate.after(SessionSystems));
}

pub(super) fn scene() -> impl Scene {
    bsn! {
        Name("ChatWritingBadge") Pickable::IGNORE ZIndex(1)
        Badge { star: #Star, label: #Label, session: None, opacity: 0. }
        Node { display: Display::None, position_type: PositionType::Absolute, bottom: px(10),
            align_self: AlignSelf::Center, align_items: AlignItems::Center, column_gap: px(7),
            padding: UiRect::axes(px(15), px(6)), border_radius: BorderRadius::MAX }
        BackgroundColor(Color::NONE)
        Children [
            #Star Text("✦") @ink(19.)--
            #Label Text("") @ink(17.)
            TextLayout { linebreak: bevy::text::LineBreak::NoWrap }
        ]
    }
}

fn ink(size: f32) -> impl Scene {
    bsn! {
        Pickable::IGNORE TextColor(Color::NONE)
        TextFont { font_size: FontSize::Px(size) }
    }
}

fn animate(
    chat: Res<Chat>,
    activity: Res<ChatActivity>,
    time: Res<Time<Real>>,
    mut badges: Query<(&mut Badge, &mut Node, &mut BackgroundColor)>,
    mut labels: Query<(&mut Text, &mut TextColor)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let session = chat.session().map(|session| session.id);
    let message = session.and_then(|id| {
        activity
            .reconnect_notice(id)
            .or_else(|| activity.is_writing(id).then_some("还在写呢…"))
    });
    for (mut badge, mut node, mut background) in &mut badges {
        if badge.session != session {
            badge.session = session;
            badge.opacity = 0.;
        }
        if message.is_none() && badge.opacity == 0. {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        }
        let step = time.delta_secs() / FADE_SECONDS;
        let alpha = if message.is_some() {
            (badge.opacity + step).min(1.)
        } else {
            (badge.opacity - step).max(0.)
        };
        badge.opacity = alpha;
        let display = if alpha > 0. {
            Display::Flex
        } else {
            Display::None
        };
        node.map_unchanged(|node| &mut node.display)
            .set_if_neq(display);
        background.set_if_neq(BackgroundColor(DUSK.with_alpha(0.84 * alpha)));
        let phase = time.elapsed_secs() * std::f32::consts::TAU / PULSE_SECONDS;
        let [(_, mut star), (mut text, mut label)] = labels
            .get_many_mut([badge.star, badge.label])
            .unwrap_or_else(|error| panic!("Missing writing badge text: {error}"));
        if let Some(message) = message
            && text.0 != message
        {
            message.clone_into(&mut text.0);
        }
        star.0 = GOLD.with_alpha(alpha * (0.68 + 0.32 * phase.sin()));
        label.set_if_neq(TextColor(CREAM.with_alpha(alpha)));
        redraw.write(RequestRedraw);
    }
}
