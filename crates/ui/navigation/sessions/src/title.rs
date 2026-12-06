use agentelier_ui_navigation_sidebar::row_colors;
use agentelier_ui_shell::flat_button::label;
use bevy::{
    prelude::*,
    text::{ComputedTextBlock, LineBreak},
    ui::UiSystems,
};
use bevy_widgetry::{
    text::WidgetryText,
    tooltip::{
        TooltipContentFactory, WidgetryTooltip, WidgetryTooltipColorOverrides,
        WidgetryTooltipPlugin, WidgetryTooltipPopupColorOverrides,
        WidgetryTooltipStateColorOverrides,
    },
};

const TOOLTIP_MAX_WIDTH: f32 = 360.0;

#[derive(Component, FromTemplate, Clone, Copy)]
struct SessionTitle {
    clip: Entity,
    text: Entity,
    ellipsis: Entity,
}

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryTooltipPlugin>() {
        app.add_plugins(WidgetryTooltipPlugin);
    }
    app.add_systems(PostUpdate, fit.after(UiSystems::PostLayout));
}

pub(super) fn scene(title: &str) -> impl Scene + use<> {
    let single_line = title.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
    let full_title = title.to_owned();
    let content = TooltipContentFactory::new(move || {
        let title = full_title.clone();
        bsn_list! {
            Name("SidebarSessionTitleTooltip") Text({title.clone()}) WidgetryText
            TextLayout { linebreak: LineBreak::WordOrCharacter }
            Node { max_width: px(TOOLTIP_MAX_WIDTH) }
        }
    });
    let colors = WidgetryTooltipColorOverrides {
        popup: WidgetryTooltipPopupColorOverrides {
            normal: WidgetryTooltipStateColorOverrides {
                background: row_colors(true).normal.background,
                ..default()
            },
        },
    };

    bsn! {
        Name("SidebarSessionTitle")
        SessionTitle { clip: #Clip, text: #Text, ellipsis: #Ellipsis }
        @WidgetryTooltip { @content: content, @colors: colors }
        Node { min_width: px(0), flex_grow: 1.0, align_items: AlignItems::Center, overflow: Overflow::clip() }
        Pickable::IGNORE
        Children [
            #Clip Node { flex_shrink: 0.0, overflow: Overflow::clip() } Pickable::IGNORE
            Children [
                #Text @label(&single_line) Node { flex_shrink: 0.0 }
            ]--
            #Ellipsis @label("…") Node { flex_shrink: 0.0 } Visibility::Hidden
        ]
    }
}

fn fit(
    titles: Query<(&SessionTitle, Ref<ComputedNode>, &mut Pickable)>,
    layouts: Query<Ref<ComputedTextBlock>>,
    mut clips: Query<&mut Node>,
    mut ellipses: Query<(Ref<ComputedNode>, &mut Visibility)>,
) {
    for (title, slot, mut pickable) in titles {
        let text = layouts
            .get(title.text)
            .unwrap_or_else(|reason| panic!("Missing session title layout: {reason}"));
        let (ellipsis, mut visibility) = ellipses
            .get_mut(title.ellipsis)
            .unwrap_or_else(|reason| panic!("Missing session title ellipsis: {reason}"));
        if !slot.is_changed() && !text.is_changed() && !ellipsis.is_changed() {
            continue;
        }

        let layout = text.buffer();
        let truncated = layout.full_width() > slot.size().x;
        let width = if truncated {
            let line = layout
                .get(0)
                .unwrap_or_else(|| panic!("Missing first line of overflowing session title"));
            let available = slot.size().x - ellipsis.size().x;
            // Keep the clipping edge between shaped clusters so the ellipsis follows a complete character.
            let mut prefix = 0.0;
            'prefix: for run in line.runs() {
                for cluster in run.visual_clusters() {
                    let next = prefix + cluster.advance();
                    if next > available {
                        break 'prefix;
                    }
                    prefix = next;
                }
            }
            px(prefix * slot.inverse_scale_factor())
        } else {
            Val::Auto
        };
        clips
            .get_mut(title.clip)
            .unwrap_or_else(|reason| panic!("Missing session title clip: {reason}"))
            .map_unchanged(|node| &mut node.max_width)
            .set_if_neq(width);
        visibility.set_if_neq(if truncated {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        pickable.set_if_neq(if truncated {
            Pickable::default()
        } else {
            Pickable::IGNORE
        });
    }
}
