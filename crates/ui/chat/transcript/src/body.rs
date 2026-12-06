use bevy::prelude::*;
use bevy_widgetry::scene::WidgetrySceneCommandsExt;

const BACKGROUND: Color = Color::srgb_u8(0xD8, 0xEB, 0xDF);

#[derive(Component, Clone)]
pub(super) struct ReplyBody {
    pub raw: String,
    pub formatted: bool,
}

impl ReplyBody {
    pub fn scene(raw: &str, formatted: bool, font: &Handle<Font>) -> impl Scene + use<> {
        let content = content(raw, formatted, font);
        let display = display(raw);
        let body = Self {
            raw: raw.to_owned(),
            formatted,
        };
        bsn! {
            Name("ChatReplyBody")
            template(move |_| Ok(body.clone()))
            Node { display, width: percent(100), max_width: percent(100), min_width: px(0),
                flex_direction: FlexDirection::Column, padding: UiRect::axes(px(12), px(8)),
                border_radius: BorderRadius::all(px(8)) }
            BackgroundColor(BACKGROUND)
            Children [@{content}]
        }
    }

    pub fn update(
        &mut self,
        raw: &str,
        formatted: bool,
        font: &Handle<Font>,
        entity: Entity,
        children: &Children,
        node: &mut Node,
        texts: &mut Query<&mut Text>,
        commands: &mut Commands,
    ) {
        if self.formatted == formatted && self.raw == raw {
            return;
        }
        if self.formatted || formatted {
            let replacement = content(raw, formatted, font);
            commands.entity(children[0]).despawn();
            commands.spawn_scene_with_error_handler(bsn! { ChildOf(entity) @{replacement} });
            self.raw = raw.to_owned();
        } else {
            self.update_raw(raw, children, texts);
        }
        self.formatted = formatted;
        node.display = display(raw);
    }

    pub fn update_raw(&mut self, raw: &str, children: &Children, texts: &mut Query<&mut Text>) {
        if self.raw != raw {
            self.raw = raw.to_owned();
            let mut text = texts
                .get_mut(children[0])
                .unwrap_or_else(|reason| panic!("Missing streaming reply text: {reason}"));
            text.0.clone_from(&self.raw);
        }
    }
}

fn content(raw: &str, formatted: bool, font: &Handle<Font>) -> Box<dyn Scene> {
    if formatted {
        Box::new(agentelier_markdown::scene(raw, font))
    } else {
        let raw = raw.to_owned();
        Box::new(bsn! {
            Name("ChatReplyRaw") Text(raw) @crate::transcript::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            // Keep intrinsic text overflow out of the transcript's scroll extent.
            Node { width: percent(100), min_width: px(0), overflow: Overflow::clip_y() }
        })
    }
}

fn display(raw: &str) -> Display {
    if raw.is_empty() {
        Display::None
    } else {
        Display::Flex
    }
}
