use super::{Choice, PROJECT_FILTER_WIDTH};
use bevy::{prelude::*, text::ComputedTextBlock};
use bevy_widgetry::text::WidgetryText;

const INDICATOR_AND_PADDING: f32 = 44.0;

#[derive(Component, FromTemplate, Clone, Copy)]
pub(super) struct ProjectName {
    clip: Entity,
    text: Entity,
    ellipsis: Entity,
}

pub(super) fn scene(choice: &Choice) -> impl SceneList + use<> {
    let name = choice.1.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
    bsn_list! {
        ProjectName { clip: #Clip, text: #Name, ellipsis: #Ellipsis }
        Node { width: px(PROJECT_FILTER_WIDTH - INDICATOR_AND_PADDING), max_width: percent(100),
            min_width: px(0), align_items: AlignItems::Center, overflow: Overflow::clip() }
        Pickable::IGNORE
        Children [
            #Clip Node { flex_shrink: 0.0, overflow: Overflow::clip() } Pickable::IGNORE
            Children [
                #Name Text({name.clone()}) WidgetryText
                TextLayout { linebreak: bevy::text::LineBreak::NoWrap }
                Node { flex_shrink: 0.0 } Pickable::IGNORE
            ]--
            #Ellipsis Text("…") WidgetryText Visibility::Hidden
            Node { flex_shrink: 0.0 } Pickable::IGNORE
        ]
    }
}

pub(super) fn fit(
    names: Query<(&ProjectName, Ref<ComputedNode>)>,
    layouts: Query<Ref<ComputedTextBlock>>,
    mut clips: Query<&mut Node>,
    mut ellipses: Query<(Ref<ComputedNode>, &mut Visibility)>,
) {
    for (name, slot) in &names {
        let text = layouts
            .get(name.text)
            .unwrap_or_else(|reason| panic!("Missing project name layout: {reason}"));
        let (ellipsis, mut visibility) = ellipses
            .get_mut(name.ellipsis)
            .unwrap_or_else(|reason| panic!("Missing project ellipsis: {reason}"));
        if !slot.is_changed() && !text.is_changed() && !ellipsis.is_changed() {
            continue;
        }
        let layout = text.buffer();
        let Some(line) = layout.get(0) else { continue };
        let truncated = layout.full_width() > slot.size().x;
        let width = if truncated {
            let available = slot.size().x - ellipsis.size().x;
            // Clip at a shaped cluster boundary so the ellipsis follows a complete glyph.
            let mut prefix = 0.0;
            'prefix: for run in line.runs() {
                for cluster in run.visual_clusters() {
                    if prefix + cluster.advance() > available {
                        break 'prefix;
                    }
                    prefix += cluster.advance();
                }
            }
            px(prefix * slot.inverse_scale_factor())
        } else {
            Val::Auto
        };
        clips
            .get_mut(name.clip)
            .unwrap_or_else(|reason| panic!("Missing project name clip: {reason}"))
            .map_unchanged(|node| &mut node.max_width)
            .set_if_neq(width);
        visibility.set_if_neq(if truncated {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}
