use agentelier_ui_shell::flat_button::label;
use bevy::{
    prelude::*,
    text::{ComputedTextBlock, LineBreak},
    ui::{OverrideClip, UiSystems},
};
use bevy_widgetry::{
    scene::{SceneFailure, spawn_scene},
    style::z_index,
    text::{WidgetryText, WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
    tooltip::{ShowTooltip, WidgetryTooltipHeadless, WidgetryTooltipHeadlessPlugin},
};

const TOOLTIP_PADDING_X: f32 = 5.0;
const TOOLTIP_PADDING_Y: f32 = 3.0;
const TOOLTIP_BORDER: f32 = 1.0;
const TOOLTIP_RADIUS: f32 = 5.0;
const TOOLTIP_WINDOW_MARGIN: f32 = 14.0;
const TOOLTIP_TOP: Color = Color::srgb_u8(0xce, 0xe3, 0xc2);
const TOOLTIP_BOTTOM: Color = Color::srgb_u8(0x83, 0xaf, 0x89);
const TOOLTIP_TEXT: Color = Color::srgb_u8(0x20, 0x38, 0x2a);
const TOOLTIP_HIGHLIGHT: Color = Color::srgba_u8(0xf0, 0xff, 0xe7, 0xa0);
const TOOLTIP_SHADE: Color = Color::srgba_u8(0x33, 0x58, 0x3d, 0x88);
const TOOLTIP_CAST_SHADOW: ShadowStyle = ShadowStyle {
    color: Color::srgba_u8(0, 0, 0, 0xb8),
    x_offset: Val::Px(0.0),
    y_offset: Val::Px(6.0),
    spread_radius: Val::Px(1.0),
    blur_radius: Val::Px(11.0),
};
const TOOLTIP_CONTACT_SHADOW: ShadowStyle = ShadowStyle {
    color: Color::srgba_u8(0, 0, 0, 0x88),
    x_offset: Val::Px(0.0),
    y_offset: Val::Px(2.0),
    spread_radius: Val::Px(0.0),
    blur_radius: Val::Px(3.0),
};

#[derive(Component, FromTemplate, Clone)]
struct SessionTitle {
    clip: Entity,
    text: Entity,
    ellipsis: Entity,
    full: String,
}

#[derive(Component, Clone, Copy, Default)]
struct SessionTitleTooltip;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<WidgetryTooltipHeadlessPlugin>() {
        app.add_plugins(WidgetryTooltipHeadlessPlugin);
    }
    #[cfg(feature = "brp")]
    agentelier_ui_runtime::brp::track_named_entities(
        app,
        "chat",
        &[("SidebarSessionTitleTooltip", "session.title_tooltip")],
    );
    app.add_observer(show_tooltip).add_systems(
        PostUpdate,
        (
            fit.after(UiSystems::PostLayout),
            keep_tooltip_in_window
                .after(UiSystems::Layout)
                .before(UiSystems::PostLayout),
        ),
    );
}

pub(super) fn scene(title: &str) -> impl Scene + use<> {
    let single_line = title.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
    let full_title = title.to_owned();

    bsn! {
        Name("SidebarSessionTitle")
        SessionTitle { clip: #Clip, text: #Text, ellipsis: #Ellipsis, full: {full_title.clone()} }
        @WidgetryTooltipHeadless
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

fn show_tooltip(event: On<ShowTooltip>, titles: Query<&SessionTitle>, mut commands: Commands) {
    let show = *event;
    let Ok(title) = titles.get(show.source) else {
        return;
    };
    let full = title.full.clone();
    commands.queue(move |world: &mut World| -> Result {
        if !show.is_current(world) || show.popup(world).is_some() {
            return Ok(());
        }
        let popup = spawn_scene(world, tooltip(show.source, full))
            .map_err(SceneFailure::into_bevy_error)?;
        show.register_popup(world, popup)
            .map_err(|error| error.into_bevy_error())?;
        Ok(())
    });
}

fn tooltip(anchor: Entity, title: String) -> impl Scene {
    let inset_x = TOOLTIP_PADDING_X + TOOLTIP_BORDER;
    let inset_y = TOOLTIP_PADDING_Y + TOOLTIP_BORDER;
    let colors = WidgetryTextColorOverrides {
        normal: WidgetryTextStateColorOverrides {
            foreground: Some(TOOLTIP_TEXT),
        },
        ..default()
    };
    bsn! {
        Name("SidebarSessionTitleTooltip") SessionTitleTooltip
        template(move |_| Ok(ChildOf(anchor)))
        GlobalZIndex({z_index::TOOLTIP}) OverrideClip Pickable::IGNORE
        Text({title.clone()}) @WidgetryText { @colors: colors }
        TextLayout { linebreak: LineBreak::WordOrCharacter }
        Node {
            position_type: PositionType::Absolute,
            left: px(-inset_x), right: px(-inset_x), top: px(-inset_y),
            padding: UiRect::axes(px(TOOLTIP_PADDING_X), px(TOOLTIP_PADDING_Y)),
            border: UiRect::all(px(TOOLTIP_BORDER)), border_radius: BorderRadius::all(px(TOOLTIP_RADIUS)),
        }
        template(|_| Ok(BackgroundGradient::from(LinearGradient::to_bottom_right(vec![
            ColorStop::auto(TOOLTIP_TOP), ColorStop::auto(TOOLTIP_BOTTOM),
        ]))))
        BorderColor { top: TOOLTIP_HIGHLIGHT, left: TOOLTIP_HIGHLIGHT, right: TOOLTIP_SHADE, bottom: TOOLTIP_SHADE }
        BoxShadow({vec![TOOLTIP_CAST_SHADOW, TOOLTIP_CONTACT_SHADOW]})
    }
}

fn keep_tooltip_in_window(
    mut tooltips: Query<
        (
            &ComputedNode,
            &ComputedUiRenderTargetInfo,
            &mut UiGlobalTransform,
        ),
        With<SessionTitleTooltip>,
    >,
) {
    for (node, target, mut transform) in &mut tooltips {
        let margin = TOOLTIP_WINDOW_MARGIN * target.scale_factor();
        let half_height = node.size().y * 0.5;
        let bottom = target.physical_size().y as f32 - margin;
        let max_center = (bottom - half_height).max(margin + half_height);
        if transform.translation.y > max_center {
            let mut affine = transform.affine();
            affine.translation.y = max_center;
            *transform = affine.into();
        }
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
