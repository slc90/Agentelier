use crate::theme;
use bevy::{
    asset::AssetPath,
    input_focus::{
        InputFocus,
        tab_navigation::{TabIndex, TabNavigationPlugin},
    },
    prelude::*,
    ui::{InteractionDisabled, UiSystems},
};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    disabled::WidgetryEffectiveDisabled,
    icon::{WidgetryIcon, WidgetryIconColorOverrides, WidgetryIconStateColorOverrides},
    theme::WidgetryButtonStateColors,
};

const DIAMETER: f32 = 28.0;
const CIRCLE_RADIUS: f32 = 50.0;
const FOCUS_WIDTH: f32 = 2.0;
const TABBABLE: i32 = 0;
const SKIP_TAB: i32 = -1;

#[derive(Component)]
struct CircleButton;

pub(super) fn install(app: &mut App) {
    if !app.is_plugin_added::<TabNavigationPlugin>() {
        app.add_plugins(TabNavigationPlugin);
    }
    app.add_systems(
        PostUpdate,
        sync_focus
            .after(UiSystems::Content)
            .before(UiSystems::Layout),
    );
}

pub(super) fn button(children: impl SceneList + 'static) -> impl Scene {
    let colors = theme::secondary_button();
    let state = |colors: WidgetryButtonStateColors| WidgetryButtonStateColorOverrides {
        background: Some(colors.background),
        border: Some(colors.border),
        foreground: Some(colors.foreground),
    };
    let colors = WidgetryButtonColorOverrides {
        normal: state(colors.normal),
        hovered: state(colors.hovered),
        pressed: state(colors.pressed),
        disabled: state(colors.disabled),
    };
    bsn! {
        @WidgetryButton {
            @children: {Some(Box::new(children) as Box<dyn SceneList>)},
            @colors: colors,
        }
        template(|_| Ok(CircleButton))
        template(|_| Ok(Outline::new(px(FOCUS_WIDTH), px(-FOCUS_WIDTH), Color::NONE)))
        TabIndex(TABBABLE)
        Node {
            width: px(DIAMETER), height: px(DIAMETER),
            min_width: px(0), min_height: px(0), flex_shrink: 0.0,
            padding: UiRect::ZERO, border_radius: BorderRadius::all(percent(CIRCLE_RADIUS)),
        }
    }
}

pub(super) fn icon(path: AssetPath<'static>, size: u32) -> impl Scene {
    bsn! {
        @WidgetryIcon {
            @path: path,
            @max_size: {Some(UVec2::splat(size))},
            @colors: {WidgetryIconColorOverrides {
                normal: WidgetryIconStateColorOverrides {foreground: Some(Color::WHITE)},
                ..default()
            }},
        }
        template(|_| Ok(Pickable::IGNORE))
    }
}

fn sync_focus(
    focus: Res<InputFocus>,
    mut buttons: Query<
        (
            Entity,
            Has<InteractionDisabled>,
            Option<&WidgetryEffectiveDisabled>,
            &mut Outline,
            &mut TabIndex,
        ),
        With<CircleButton>,
    >,
) {
    for (entity, disabled, inherited, mut outline, mut tab_order) in &mut buttons {
        let enabled = !disabled && !inherited.is_some_and(WidgetryEffectiveDisabled::is_disabled);
        let color = if enabled && focus.get() == Some(entity) {
            theme::FOCUS
        } else {
            Color::NONE
        };
        if outline.color != color {
            outline.color = color;
        }
        let tab = if enabled { TABBABLE } else { SKIP_TAB };
        if tab_order.0 != tab {
            tab_order.0 = tab;
        }
    }
}
