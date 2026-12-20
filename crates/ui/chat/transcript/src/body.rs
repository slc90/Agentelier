use crate::artifacts::{self, Part};
use agentelier_bridge_connection::{Session, TurnId};
use agentelier_ui_theme::{Wash, surface};
use bevy::{prelude::*, text::ComputedTextBlock};
use bevy_widgetry::scene::WidgetrySceneCommandsExt;

const STATIONERY: Color = Color::srgba_u8(255, 242, 220, 142);
pub(super) const HORIZONTAL_PADDING: f32 = 16.0;

#[derive(Component, Clone)]
pub(super) struct ReplyBody {
    pub raw: String,
    pub formatted: bool,
    pub parts: Vec<Part>,
    address: String,
    turn: TurnId,
}

impl ReplyBody {
    pub fn scene(
        raw: &str,
        formatted: bool,
        font: &Handle<Font>,
        address: String,
        session: &Session,
        turn: TurnId,
    ) -> impl Scene + use<> {
        let parts = artifacts::parts(raw, formatted, session, turn);
        let children = parts
            .iter()
            .enumerate()
            .map(|(index, part)| content(part, raw, formatted, font, &address, index, session))
            .collect::<Vec<_>>();
        let copy = crate::copy::scene(address.clone());
        let display = display(raw);
        let body = Self {
            raw: raw.to_owned(),
            formatted,
            parts,
            address,
            turn,
        };
        bsn! {
            Name("ChatReplyBody")
            template(move |_| Ok(body.clone()))
            Node { display, width: percent(100), max_width: percent(100), min_width: px(0),
                flex_direction: FlexDirection::Column, padding: UiRect::axes(px(HORIZONTAL_PADDING), px(13)),
                border_radius: BorderRadius { top_left: px(7), top_right: px(23), bottom_right: px(17), bottom_left: px(21) } }
            BackgroundColor(STATIONERY)
            @surface(Wash::Letter)
            Children [
                Node { width: percent(100), min_width: px(0), flex_direction: FlexDirection::Column, row_gap: px(6) }
                Children [{children}]--
                @copy
            ]
        }
    }

    pub fn update(
        &mut self,
        raw: &str,
        formatted: bool,
        session: &Session,
        font: &Handle<Font>,
        content_root: Entity,
        children: &Children,
        node: &mut Node,
        texts: &mut Query<&mut Text>,
        commands: &mut Commands,
    ) {
        let parts = artifacts::parts(raw, formatted, session, self.turn);
        if self.formatted == formatted && self.raw == raw && self.parts == parts {
            return;
        }
        let mut ordered = Vec::with_capacity(parts.len());
        for (index, part) in parts.iter().enumerate() {
            if let Some(previous) = self.parts.get(index) {
                let entity = children[index];
                match (previous, part) {
                    (Part::Markdown(old), Part::Markdown(new)) if self.formatted == formatted => {
                        if self.raw[old.clone()] == raw[new.clone()]
                            && (!formatted || self.raw == raw)
                        {
                            ordered.push(entity);
                            continue;
                        }
                        if !formatted {
                            texts
                                .get_mut(entity)
                                .unwrap_or_else(|error| {
                                    panic!("Missing streaming reply text: {error}")
                                })
                                .0 = raw[new.clone()].to_owned();
                            ordered.push(entity);
                            continue;
                        }
                    }
                    (Part::Media { .. } | Part::Slider { .. } | Part::Interactive { .. }, _)
                        if previous == part =>
                    {
                        ordered.push(entity);
                        continue;
                    }
                    _ => {}
                }
                commands.entity(entity).despawn();
            }
            let replacement = content(part, raw, formatted, font, &self.address, index, session);
            ordered.push(
                commands
                    .spawn_scene_with_error_handler(bsn! { @{replacement} })
                    .id(),
            );
        }
        for entity in children.iter().skip(parts.len()) {
            commands.entity(entity).despawn();
        }
        if !children.iter().eq(ordered.iter().copied()) {
            commands.entity(content_root).replace_children(&ordered);
        }
        if self.formatted != formatted {
            tracing::debug!(turn = ?self.turn, ?content_root, formatted, parts = parts.len(), "回复正文切换排版模式");
        }
        self.parts = parts;
        self.raw = raw.to_owned();
        self.formatted = formatted;
        node.display = display(raw);
    }
}

fn content(
    part: &Part,
    raw: &str,
    formatted: bool,
    font: &Handle<Font>,
    address: &str,
    index: usize,
    session: &Session,
) -> Box<dyn Scene> {
    let range = match part {
        Part::Markdown(range) => range,
        Part::Media { artifact, .. } => {
            return Box::new(artifacts::scene(
                artifact.clone(),
                format!("{address}/artifact/{index}"),
            ));
        }
        Part::Slider { reference, .. } => {
            return Box::new(agentelier_ui_chat_interactive::slider_scene(
                *reference,
                format!("{address}/artifact/{index}"),
            ));
        }
        Part::Interactive { reference, .. } => {
            return Box::new(agentelier_ui_chat_interactive::scene(
                *reference,
                session,
                font,
                format!("{address}/artifact/{index}"),
            ));
        }
    };
    if formatted {
        let occurrence = std::cell::Cell::new(0);
        let scope = format!("{address}/part/{index}");
        Box::new(agentelier_markdown::embedded_scene(
            raw,
            range.clone(),
            font,
            &|text| artifacts::sticker(text, session, &scope, &occurrence),
        ))
    } else {
        let raw = raw[range.clone()].to_owned();
        Box::new(bsn! {
            Name("ChatReplyRaw") Text(raw) @agentelier_markdown::message_ink()
            TextLayout::linebreak(bevy::text::LineBreak::WordOrCharacter)
            // Keep intrinsic text overflow out of the transcript's scroll extent.
            Node { width: percent(100), min_width: px(0), overflow: Overflow::clip_y() }
        })
    }
}

#[derive(Component)]
pub(super) struct PlainBubble;

// Measure the shaped line before flex layout so a short reply does not fill the entire row.
// Rich blocks and media keep their available width. The row caps long lines for wrapping.
pub(super) fn fit_text(
    mut bodies: Query<
        (Option<Ref<ReplyBody>>, &Children, &mut Node),
        Or<(With<PlainBubble>, With<ReplyBody>)>,
    >,
    children: Query<&Children>,
    paragraphs: Query<(), With<agentelier_markdown::SingleParagraph>>,
    text: Query<(Ref<ComputedTextBlock>, &ComputedUiRenderTargetInfo)>,
) {
    for (body, slots, mut node) in &mut bodies {
        let content = slots[0];
        if let Some(body) = &body
            && body.is_added()
        {
            tracing::debug!(turn = ?body.turn, content_root = ?content, formatted = body.formatted,
                parts = body.parts.len(), "挂载回复正文");
        }
        let line = body.as_ref().map_or_else(
            || {
                text.get(content).ok().or_else(|| {
                    children
                        .iter_descendants(content)
                        .find_map(|e| text.get(e).ok())
                })
            },
            |body| {
                let parts = children.get(content).ok()?;
                if parts.len() != 1 || !matches!(body.parts.as_slice(), [Part::Markdown(_)]) {
                    return None;
                }
                let part = parts[0];
                if !body.formatted {
                    return text.get(part).ok();
                }
                if !paragraphs.contains(part) {
                    return None;
                }
                children
                    .iter_descendants(part)
                    .find_map(|entity| text.get(entity).ok())
            },
        );
        let width = if let Some((block, target)) = line {
            if !body.as_ref().is_some_and(|body| body.is_changed())
                && !block.is_changed()
                && !node.is_changed()
            {
                continue;
            }
            let measure = block.buffer().calculate_content_widths().max;
            let (Val::Px(left), Val::Px(right)) = (node.padding.left, node.padding.right) else {
                continue;
            };
            // Leave one physical pixel for glyph and UI rounding.
            px((measure.ceil() + 1.0) / target.scale_factor() + left + right)
        } else {
            percent(100)
        };
        node.reborrow()
            .map_unchanged(|node| &mut node.width)
            .set_if_neq(width);
    }
}

fn display(raw: &str) -> Display {
    if raw.is_empty() {
        Display::None
    } else {
        Display::Flex
    }
}
