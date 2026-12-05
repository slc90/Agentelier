use agentelier_ui_chat_session::{Chat, History};
use bevy::{prelude::*, text::LineBreak};

const READOUT_COLORS: [Color; 8] = [
    Color::srgb_u8(0xce, 0xb9, 0xed),
    Color::srgb_u8(0xb2, 0xd7, 0xb2),
    Color::srgb_u8(0xad, 0xd4, 0xf4),
    Color::srgb_u8(0xff, 0xcd, 0xa6),
    Color::srgb_u8(0xf3, 0xb9, 0xd2),
    Color::srgb_u8(0xf3, 0xda, 0xa1),
    Color::srgb_u8(0x9e, 0xdd, 0xd7),
    Color::srgb_u8(0xc3, 0xca, 0xf6),
];
const TITLE_BASIS_PERCENT: f32 = 25.0;

#[derive(Default)]
pub(super) struct ReadoutColor(Option<(u64, Color)>);

impl ReadoutColor {
    pub(super) fn for_opening(&mut self, revision: u64) -> Color {
        if let Some((previous_revision, color)) = self.0
            && previous_revision == revision
        {
            return color;
        }
        let previous = self.0.map(|(_, color)| color);
        let color = loop {
            let random = getrandom::u32()
                .unwrap_or_else(|error| panic!("Cannot select a chat readout color: {error}"));
            let color = READOUT_COLORS[random as usize % READOUT_COLORS.len()];
            if Some(color) != previous {
                break color;
            }
        };
        self.0 = Some((revision, color));
        color
    }
}

#[derive(Component, FromTemplate)]
pub(super) struct SessionTitle {
    label: Entity,
}

pub(super) fn title() -> impl Scene {
    bsn! {
        SessionTitle { label: #Label } Pickable::IGNORE
        Node {
            flex_basis: percent(TITLE_BASIS_PERCENT), flex_grow: 1.0, min_width: px(0),
            justify_content: JustifyContent::Center, overflow: Overflow::clip(), display: Display::None,
        }
        Children [
            #Label Name("ChatSessionTitle") Pickable::IGNORE
            Text("") TextLayout { linebreak: LineBreak::NoWrap }
            Node { min_width: px(0), max_width: percent(100) }
        ]
    }
}

pub(super) fn display_title(
    chat: Res<Chat>,
    history: Res<History>,
    mut readout: Local<ReadoutColor>,
    mut titles: Query<(Ref<SessionTitle>, &mut Node)>,
    mut labels: Query<(&mut Text, &mut TextColor)>,
) {
    for (marker, mut node) in &mut titles {
        if !(chat.is_changed() || history.is_changed() || marker.is_added()) {
            continue;
        }
        let (mut text, mut text_color) = labels
            .get_mut(marker.label)
            .unwrap_or_else(|reason| panic!("Missing session title label: {reason}"));
        let title = chat.session().and_then(|session| {
            history
                .entries()
                .iter()
                .find(|entry| entry.id == session.id)
                .map(|entry| entry.title.as_str())
        });
        let value = title.unwrap_or_default();
        if text.0 != value {
            text.0 = value.to_owned();
        }
        let display = if title.is_some() {
            text_color.set_if_neq(TextColor(readout.for_opening(chat.session_open_revision())));
            Display::Flex
        } else {
            Display::None
        };
        node.reborrow()
            .map_unchanged(|node| &mut node.display)
            .set_if_neq(display);
    }
}
