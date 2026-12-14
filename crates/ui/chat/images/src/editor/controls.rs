use super::{ImageEditor, drawing::Control, markup::Tool};
use agentelier_bridge_connection::{
    DEFAULT_ERASE_WIDTH, ImageRatio, MAX_ERASE_WIDTH, MIN_ERASE_WIDTH, MarkupColor,
};
use agentelier_ui_assets::ImageEditorIcon as Icon;
use agentelier_ui_shell::flat_button::{flat_button_colors, flat_colors};
use agentelier_ui_theme::{SELECTED, Wash, surface};
use bevy::{prelude::*, ui_widgets::ValueChange};
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides},
    icon::WidgetryIcon,
    slider::{WidgetrySlider, WidgetrySliderOrientation},
    text::WidgetryText,
};

const ICON_SIZE: u32 = 18;
const MENU_OFFSET: f32 = 6.0;

#[derive(Clone, Component)]
pub(super) struct Swatch;

#[derive(Clone, Component, Default)]
pub(super) struct SelectedControl(bool);

pub(super) fn tool_group() -> impl Scene {
    bsn! {
        Node { display: Display::None, column_gap: px(3), row_gap: px(3), flex_wrap: FlexWrap::Wrap,
            min_width: px(0), padding: UiRect::all(px(4)), align_items: AlignItems::Center,
            justify_content: JustifyContent::Center, border_radius: BorderRadius::all(px(9)), border: UiRect::all(px(1)) }
        @surface(Wash::Glaze) BackgroundColor({agentelier_ui_theme::SIDEBAR})
        BorderColor::all(agentelier_ui_theme::DIVIDER)
    }
}

pub(super) fn divider() -> impl Scene {
    bsn! {
        Pickable::IGNORE Node { width: px(1), height: px(18), margin: UiRect::horizontal(px(3)) }
        BackgroundColor({agentelier_ui_theme::DIVIDER})
    }
}

fn icon(symbol: Icon) -> impl Scene {
    bsn! {
        @WidgetryIcon { @path: {symbol.path()}, @max_size: {Some(UVec2::splat(ICON_SIZE))} }
        Pickable::IGNORE
        Node { flex_shrink: 0.0 }
    }
}

pub(super) fn button(label: &'static str, symbol: Icon, control: Control) -> impl Scene {
    control_button(label, control, bsn_list! { @icon(symbol) })
}

pub(super) fn labeled_button(label: &'static str, symbol: Icon, control: Control) -> impl Scene {
    control_button(
        label,
        control,
        bsn_list! { @icon(symbol)-- @label_text(label) },
    )
}

pub(super) fn text_button(label: &'static str, control: Control) -> impl Scene {
    control_button(label, control, bsn_list! { @label_text(label) })
}

fn label_text(label: &'static str) -> impl Scene {
    bsn! { Text({label}) WidgetryText Pickable::IGNORE }
}

fn control_button(
    label: &'static str,
    control: Control,
    content: impl SceneList + 'static,
) -> impl Scene {
    bsn! {
        Name({format!("ChatImageEditor{label}")})
        SelectedControl
        template(move |_| Ok(control))
        template(move |_| Ok(AccessibleLabel::new(label)))
        @WidgetryButton {
            @colors: {flat_button_colors()},
            @content: {Some(Box::new(bsn! { Node { column_gap: px(6) } }) as Box<dyn Scene>)},
            @children: {Some(Box::new(content) as Box<dyn SceneList>)}
        }
        Node { min_height: px(32), min_width: px(32), padding: UiRect::horizontal(px(7)),
            border_radius: BorderRadius::all(px(5)), border: UiRect::ZERO }
        on(super::drawing::activate)
    }
}

pub(super) fn swatch_button() -> impl Scene {
    control_button(
        "标注颜色",
        Control::PaletteMenu,
        bsn_list! {
            Name("ChatImageMarkupSwatch") Pickable::IGNORE
            template(|_| Ok(Swatch))
            Node { width: px(17), height: px(17), border_radius: BorderRadius::all(percent(50)) }
            BackgroundColor({markup_color(MarkupColor::Red)})
        },
    )
}

pub(super) fn markup_color(color: MarkupColor) -> Color {
    let [r, g, b] = color.rgb();
    Color::srgb_u8(r, g, b)
}

pub(super) fn sync_active_controls(
    editors: Query<&ImageEditor, Changed<ImageEditor>>,
    parents: Query<&ChildOf>,
    mut buttons: Query<(Entity, &Control, &mut SelectedControl)>,
    mut swatches: Query<(Entity, &mut BackgroundColor), With<Swatch>>,
    mut commands: Commands,
) {
    for (entity, control, mut selection) in &mut buttons {
        if !matches!(
            control,
            Control::MarkupTool(_) | Control::ShapeMenu | Control::ResizeMenu
        ) {
            continue;
        }
        let Some(editor) = parents
            .iter_ancestors(entity)
            .find_map(|entity| editors.get(entity).ok())
        else {
            continue;
        };
        let highlighted = editor.drawing.highlighted(*control);
        if selection.0 == highlighted {
            continue;
        }
        selection.0 = highlighted;
        let colors = if highlighted {
            flat_colors(SELECTED, SELECTED, agentelier_ui_theme::DIVIDER)
        } else {
            flat_button_colors()
        };
        WidgetryButtonColorOverrides::set(&mut commands, entity, colors);
    }
    for (entity, mut background) in &mut swatches {
        if let Some(editor) = parents
            .iter_ancestors(entity)
            .find_map(|entity| editors.get(entity).ok())
        {
            background.set_if_neq(BackgroundColor(markup_color(editor.drawing.markup.color)));
        }
    }
}

fn menu_group() -> impl Scene {
    bsn! {
        @tool_group()
        GlobalZIndex(4)
        Node { position_type: PositionType::Absolute, flex_direction: FlexDirection::Column,
            bottom: {Val::Percent(100.0)}, margin: UiRect::bottom(px(MENU_OFFSET)), right: px(0),
            align_items: AlignItems::Stretch, flex_wrap: FlexWrap::NoWrap }
    }
}

pub(super) fn ratio_menu() -> impl Scene {
    bsn! {
        Name("ChatImageAspectRatios")
        @menu_group()
        Node { width: px(192) }
        Children [
            @ratio_row("正方形", Icon::Square, ImageRatio::Square)--
            @ratio_row("竖向", Icon::Portrait, ImageRatio::ThreeFour)--
            @ratio_row("故事版式", Icon::Story, ImageRatio::Tall)--
            @ratio_row("横向", Icon::Landscape, ImageRatio::FourThree)--
            @ratio_row("宽屏", Icon::Wide, ImageRatio::Wide)
        ]
    }
}

fn ratio_row(title: &'static str, symbol: Icon, ratio: ImageRatio) -> impl Scene {
    bsn! {
        @control_button(ratio.label(), Control::Reframe(ratio), bsn_list! {
            @icon(symbol)--
            @label_text(title)--
            Node { flex_grow: 1.0 } Pickable::IGNORE--
            @label_text(ratio.label())
        })
        Node { width: percent(100) }
    }
}

pub(super) fn shape_menu() -> impl Scene {
    bsn! {
        Name("ChatImageMarkupShapes")
        @menu_group()
        Node { width: px(110) }
        Children [
            @labeled_button("矩形", Icon::Square, Control::MarkupTool(Tool::Rectangle))--
            @labeled_button("椭圆", Icon::Circle, Control::MarkupTool(Tool::Ellipse))
        ]
    }
}

pub(super) fn palette_menu() -> impl Scene {
    bsn! {
        Name("ChatImageMarkupPalette")
        @menu_group()
        Children [
            @palette_button("红色", MarkupColor::Red)--
            @palette_button("琥珀色", MarkupColor::Amber)--
            @palette_button("绿色", MarkupColor::Green)--
            @palette_button("蓝色", MarkupColor::Blue)--
            @palette_button("白色", MarkupColor::White)
        ]
    }
}

fn palette_button(label: &'static str, color: MarkupColor) -> impl Scene {
    control_button(
        label,
        Control::MarkupColor(color),
        bsn_list! {
            Pickable::IGNORE
            Node { width: px(16), height: px(16), border_radius: BorderRadius::all(percent(50)) }
            BackgroundColor({markup_color(color)})
        },
    )
}

pub(super) fn erase_slider() -> impl Scene {
    bsn! {
        Name("ChatImageEraseSliderPanel") GlobalZIndex(1)
        @tool_group()
        Node { position_type: PositionType::Absolute, top: px(8), left: px(8), height: percent(42),
            width: px(35), min_height: px(64), max_height: px(250), padding: UiRect::vertical(px(10)) }
        Children [
            Name("ChatImageEraseBrushSize")
            @WidgetrySlider { @min: MIN_ERASE_WIDTH, @max: MAX_ERASE_WIDTH, @value: {Some(DEFAULT_ERASE_WIDTH)},
                @orientation: {WidgetrySliderOrientation::Vertical}, @track_thickness: 3.0, @thumb_diameter: 13.0 }
            Node { width: percent(100), height: percent(100) }
            AccessibleLabel::new("擦除画笔大小")
            on(brush_size)
        ]
    }
}

fn brush_size(
    event: On<ValueChange<f32>>,
    parents: Query<&ChildOf>,
    mut editors: Query<&mut ImageEditor>,
) {
    if let Some(entity) = parents
        .iter_ancestors(event.source)
        .find(|entity| editors.contains(*entity))
        && let Ok(mut editor) = editors.get_mut(entity)
    {
        editor
            .drawing
            .set_erase_width(event.value.clamp(MIN_ERASE_WIDTH, MAX_ERASE_WIDTH));
    }
}

pub(super) fn selection_send() -> impl Scene {
    bsn! {
        Name("ChatImageEditorModeSend")
        @agentelier_ui_theme::secondary_button(bsn_list! { @label_text("发送") })
        Node { min_height: px(32), padding: UiRect::horizontal(px(9)) }
        on(super::send)
    }
}
