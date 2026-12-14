use bevy::prelude::*;
use bevy_widgetry::{
    button::{WidgetryButton, WidgetryButtonColorOverrides, WidgetryButtonStateColorOverrides},
    text::{WidgetryTextColorOverrides, WidgetryTextStateColorOverrides},
    theme::{
        WIDGETRY_DARK_THEME, WidgetryButtonColors, WidgetryButtonStateColors,
        WidgetryCheckBoxColors, WidgetryCheckBoxInteractionColors, WidgetryCheckBoxStateColors,
        WidgetryCollapsibleColors, WidgetryComboBoxColors, WidgetryComboBoxFieldColors,
        WidgetryComboBoxFieldStateColors, WidgetryComboBoxPopupColors,
        WidgetryComboBoxPopupStateColors, WidgetryFileDialogBodyColors,
        WidgetryFileDialogBodyStateColors, WidgetryFileDialogColors, WidgetryFileDialogEntryColors,
        WidgetryFileDialogEntryStateColors, WidgetryFileDialogStatusColors,
        WidgetryFileDialogStatusStateColors, WidgetryIconColors, WidgetryIconStateColors,
        WidgetryListViewColors, WidgetryListViewContainerColors,
        WidgetryListViewContainerStateColors, WidgetryListViewItemColors,
        WidgetryListViewItemStateColors, WidgetryMessageBoxBodyColors,
        WidgetryMessageBoxBodyStateColors, WidgetryMessageBoxColors, WidgetryScrollAreaColors,
        WidgetryScrollThumbColors, WidgetryScrollThumbStateColors, WidgetrySegmentedColors,
        WidgetrySegmentedContainerColors, WidgetrySegmentedContainerStateColors,
        WidgetrySegmentedOptionColors, WidgetrySegmentedOptionInteractionColors,
        WidgetrySegmentedOptionStateColors, WidgetrySliderColors, WidgetrySliderStateColors,
        WidgetryTextColors, WidgetryTextFieldColors, WidgetryTextFieldInteractionColors,
        WidgetryTextFieldStateColors, WidgetryTextStateColors, WidgetryTheme, WidgetryThemePlugin,
        WidgetryTooltipColors, WidgetryTooltipPopupColors, WidgetryTooltipStateColors,
        WidgetryWindowButtonColors, WidgetryWindowButtonStateColors, WidgetryWindowColors,
        WidgetryWindowStateColors, WidgetryWindowSurfaceColors,
    },
    window::{
        WidgetryWindowColorOverrides, WidgetryWindowStateColorOverrides,
        WidgetryWindowSurfaceColorOverrides,
    },
};

const TITLE_BAR_LEFT: Color = Color::srgba_u8(0x18, 0x18, 0x18, 0xB3);
const TITLE_BAR_RIGHT: Color = Color::srgba_u8(0x46, 0x46, 0x46, 0x00);
const TITLE_BAR_DIVIDER_FADE_START: f32 = 25.0;
const TITLE_BAR_FADE_END: f32 = 50.0;
pub const SIDEBAR: Color = Color::srgb_u8(0x29, 0x26, 0x40);
pub const WORKSPACE: Color = Color::srgb_u8(0x30, 0x2C, 0x4B);
pub const DIVIDER: Color = Color::srgb_u8(0x56, 0x4E, 0x71);
pub const DIALOG: Color = Color::srgb_u8(0x33, 0x2F, 0x4D);
pub const CONTROL: Color = Color::srgb_u8(0x39, 0x34, 0x53);
const CONTROL_BORDER: Color = Color::srgb_u8(0x83, 0x74, 0x9D);
pub const TEXT: Color = Color::srgb_u8(0xFF, 0xF5, 0xEC);
pub const MUTED: Color = Color::srgb_u8(0xD1, 0xC4, 0xDF);
pub const HOVER: Color = Color::srgb_u8(0x49, 0x43, 0x63);
pub const SELECTED: Color = Color::srgb_u8(0x62, 0x54, 0x7D);
pub const FOCUS: Color = Color::srgb_u8(0xFF, 0xCE, 0x81);
const DISABLED: Color = Color::srgb_u8(0x37, 0x33, 0x4C);
const DISABLED_TEXT: Color = Color::srgb_u8(0xA4, 0x9A, 0xB8);
pub const PRIMARY: Color = Color::srgb_u8(0xFF, 0xC1, 0xAC);
const PRIMARY_HOVER: Color = Color::srgb_u8(0xFF, 0xDB, 0xBA);
const PRIMARY_PRESSED: Color = Color::srgb_u8(0xEF, 0x9F, 0x98);
const PRIMARY_TEXT: Color = Color::srgb_u8(0x43, 0x25, 0x3C);
const DANGER: Color = Color::srgb_u8(0xA3, 0x3E, 0x59);
const DANGER_HOVER: Color = Color::srgb_u8(0xB5, 0x43, 0x60);
const DANGER_PRESSED: Color = Color::srgb_u8(0x86, 0x2E, 0x4B);
const DANGER_TEXT: Color = Color::srgb_u8(0xFF, 0xF5, 0xF1);
const DANGER_ACCENT_TEXT: Color = Color::srgb_u8(0xFF, 0x9F, 0xAC);

pub fn danger_text_colors() -> WidgetryTextColorOverrides {
    let state = WidgetryTextStateColorOverrides {
        foreground: Some(DANGER_ACCENT_TEXT),
    };
    WidgetryTextColorOverrides {
        normal: state.clone(),
        disabled: state,
    }
}

pub fn destructive_button_colors() -> WidgetryButtonColorOverrides {
    button_color_overrides(secondary_button_colors(
        DANGER_ACCENT_TEXT,
        DANGER_ACCENT_TEXT,
    ))
}

pub struct ThemePlugin;

impl Plugin for ThemePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(WidgetryThemePlugin);
        crate::wash::install(app);
        WidgetryTheme::set_in_world(app.world_mut(), app_theme())
            .unwrap_or_else(|error| panic!("Invalid application theme: {error}"));
    }
}

pub fn main_window_colors() -> WidgetryWindowColorOverrides {
    let title_bar = WidgetryWindowStateColorOverrides {
        background: Some(Color::NONE),
        border: Some(Color::NONE),
        ..default()
    };
    WidgetryWindowColorOverrides {
        frame: WidgetryWindowSurfaceColorOverrides {
            normal: WidgetryWindowStateColorOverrides {
                background: Some(WORKSPACE),
                ..default()
            },
            ..default()
        },
        title_bar: WidgetryWindowSurfaceColorOverrides {
            normal: title_bar.clone(),
            disabled: title_bar,
        },
        ..default()
    }
}

pub fn main_window_title_bar_gradients() -> (BackgroundGradient, BorderGradient) {
    let background = BackgroundGradient::from(LinearGradient::to_right(vec![
        ColorStop::auto(TITLE_BAR_LEFT),
        ColorStop::percent(TITLE_BAR_RIGHT, TITLE_BAR_FADE_END),
        ColorStop::auto(TITLE_BAR_RIGHT),
    ]));
    let transparent_divider = DIVIDER.with_alpha(0.0);
    let border = BorderGradient::from(LinearGradient::to_right(vec![
        ColorStop::auto(DIVIDER),
        ColorStop::percent(DIVIDER, TITLE_BAR_DIVIDER_FADE_START),
        ColorStop::percent(transparent_divider, TITLE_BAR_FADE_END),
        ColorStop::auto(transparent_divider),
    ]));
    (background, border)
}

fn app_theme() -> WidgetryTheme {
    let window = window_colors();
    let primary = filled_button(PRIMARY, PRIMARY_HOVER, PRIMARY_PRESSED, PRIMARY_TEXT);
    let secondary = secondary_button_colors(TEXT, DISABLED_TEXT);
    let list_view = list_colors();
    let text_field = text_field_colors();
    let combo_box = combo_box_colors(list_view);
    let check_box = check_box_colors();
    let mut scroll_axis = WIDGETRY_DARK_THEME.scroll_area.vertical;
    scroll_axis.track.normal.background = Color::NONE;
    scroll_axis.track.disabled.background = Color::NONE;
    let thumb = |background| WidgetryScrollThumbStateColors { background };
    scroll_axis.thumb = WidgetryScrollThumbColors {
        normal: thumb(CONTROL_BORDER),
        hovered: thumb(MUTED),
        dragged: thumb(FOCUS),
        disabled: thumb(DISABLED),
    };
    let scroll_area = WidgetryScrollAreaColors {
        horizontal: scroll_axis,
        vertical: scroll_axis,
    };
    let message_box = WidgetryMessageBoxColors {
        window,
        body: WidgetryMessageBoxBodyColors {
            normal: WidgetryMessageBoxBodyStateColors {
                background: DIALOG,
                foreground: TEXT,
            },
            disabled: WidgetryMessageBoxBodyStateColors {
                background: DIALOG,
                foreground: DISABLED_TEXT,
            },
        },
        action_button: primary,
    };
    let file_dialog = WidgetryFileDialogColors {
        window,
        body: WidgetryFileDialogBodyColors {
            normal: WidgetryFileDialogBodyStateColors {
                background: DIALOG,
                foreground: TEXT,
            },
            disabled: WidgetryFileDialogBodyStateColors {
                background: DIALOG,
                foreground: DISABLED_TEXT,
            },
        },
        entry: file_entries(),
        status: WidgetryFileDialogStatusColors {
            normal: WidgetryFileDialogStatusStateColors { foreground: MUTED },
            disabled: WidgetryFileDialogStatusStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        sidebar_button: secondary,
        toolbar_button: secondary,
        accept_button: primary,
        cancel_button: secondary,
        folder_create_button: primary,
        folder_cancel_button: secondary,
        overwrite_accept_button: filled_button(DANGER, DANGER_HOVER, DANGER_PRESSED, DANGER_TEXT),
        overwrite_cancel_button: secondary,
        path_field: text_field,
        search_field: text_field,
        filename_field: text_field,
        folder_name_field: text_field,
        filter: combo_box,
        sort: combo_box,
        hidden_option: check_box,
        system_option: check_box,
        sidebar_scroll: scroll_area,
        entries_scroll: scroll_area,
        confirmation: message_box,
    };
    WidgetryTheme {
        window,
        text: WidgetryTextColors {
            normal: WidgetryTextStateColors { foreground: TEXT },
            disabled: WidgetryTextStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        icon: WidgetryIconColors {
            normal: WidgetryIconStateColors { foreground: TEXT },
            disabled: WidgetryIconStateColors {
                foreground: DISABLED_TEXT,
            },
        },
        button: primary,
        segmented: segmented_colors(),
        slider: slider_colors(),
        collapsible: WidgetryCollapsibleColors {
            background: DIALOG,
            header_background: CONTROL,
            content_background: DIALOG,
            border: DIVIDER,
            separator: DIVIDER,
        },
        tooltip: WidgetryTooltipColors {
            popup: WidgetryTooltipPopupColors {
                normal: WidgetryTooltipStateColors {
                    background: PRIMARY_HOVER,
                    border: PRIMARY,
                    foreground: PRIMARY_TEXT,
                },
            },
        },
        check_box,
        text_field,
        list_view,
        combo_box,
        scroll_area,
        message_box,
        file_dialog,
        ..WIDGETRY_DARK_THEME
    }
}

fn window_colors() -> WidgetryWindowColors {
    let surface = |background| WidgetryWindowSurfaceColors {
        normal: WidgetryWindowStateColors {
            background,
            border: DIVIDER,
            foreground: TEXT,
        },
        disabled: WidgetryWindowStateColors {
            background,
            border: DIVIDER,
            foreground: DISABLED_TEXT,
        },
    };
    let control = |background, foreground| WidgetryWindowButtonStateColors {
        background,
        foreground,
    };
    let neutral = WidgetryWindowButtonColors {
        normal: control(Color::NONE, TEXT),
        hovered: control(HOVER, TEXT),
        pressed: control(SELECTED, TEXT),
        disabled: control(Color::NONE, DISABLED_TEXT),
    };
    WidgetryWindowColors {
        frame: surface(DIALOG),
        title_bar: surface(SIDEBAR),
        minimize: neutral,
        maximize: neutral,
        close: WidgetryWindowButtonColors {
            hovered: control(DANGER_HOVER, DANGER_TEXT),
            pressed: control(DANGER_PRESSED, DANGER_TEXT),
            ..neutral
        },
        image_tint: Color::WHITE,
    }
}

fn button_state(background: Color, border: Color, foreground: Color) -> WidgetryButtonStateColors {
    WidgetryButtonStateColors {
        background,
        border,
        foreground,
    }
}

fn secondary_button_colors(foreground: Color, disabled_foreground: Color) -> WidgetryButtonColors {
    WidgetryButtonColors {
        normal: button_state(CONTROL, CONTROL_BORDER, foreground),
        hovered: button_state(HOVER, MUTED, foreground),
        pressed: button_state(SELECTED, CONTROL_BORDER, foreground),
        disabled: button_state(DISABLED, DIVIDER, disabled_foreground),
    }
}

fn button_color_overrides(colors: WidgetryButtonColors) -> WidgetryButtonColorOverrides {
    let state = |colors: WidgetryButtonStateColors| WidgetryButtonStateColorOverrides {
        background: Some(colors.background),
        border: Some(colors.border),
        foreground: Some(colors.foreground),
    };
    WidgetryButtonColorOverrides {
        normal: state(colors.normal),
        hovered: state(colors.hovered),
        pressed: state(colors.pressed),
        disabled: state(colors.disabled),
    }
}

pub fn secondary_button(children: impl SceneList + 'static) -> impl Scene {
    bsn! {
        @WidgetryButton {
            @colors: {secondary_button_color_overrides()},
            @children: {Some(Box::new(children) as Box<dyn SceneList>)},
        }
        @crate::wash::surface(crate::Wash::Glaze)
        Node { border_radius: BorderRadius::all(px(10)) }
    }
}

pub fn secondary_button_color_overrides() -> WidgetryButtonColorOverrides {
    button_color_overrides(secondary_button_colors(TEXT, DISABLED_TEXT))
}

fn filled_button(
    normal: Color,
    hovered: Color,
    pressed: Color,
    foreground: Color,
) -> WidgetryButtonColors {
    WidgetryButtonColors {
        normal: button_state(normal, normal, foreground),
        hovered: button_state(hovered, hovered, foreground),
        pressed: button_state(pressed, pressed, foreground),
        disabled: button_state(DISABLED, DIVIDER, DISABLED_TEXT),
    }
}

fn text_field_colors() -> WidgetryTextFieldColors {
    let state = |background, border, foreground| WidgetryTextFieldStateColors {
        background,
        border,
        foreground,
        caret: foreground,
        selection_background: SELECTED,
        unfocused_selection_background: HOVER,
        selection_foreground: foreground,
    };
    let interaction = WidgetryTextFieldInteractionColors {
        normal: state(CONTROL, CONTROL_BORDER, TEXT),
        hovered: state(HOVER, MUTED, TEXT),
        focused: state(CONTROL, FOCUS, TEXT),
        disabled: state(DISABLED, DIVIDER, DISABLED_TEXT),
    };
    WidgetryTextFieldColors {
        editable: interaction,
        read_only: interaction,
        hint_warning: FOCUS,
    }
}

fn list_colors() -> WidgetryListViewColors {
    let container = |border, foreground| WidgetryListViewContainerStateColors {
        background: DIALOG,
        border,
        foreground,
    };
    let item = |background, foreground| WidgetryListViewItemStateColors {
        background,
        border: Color::NONE,
        foreground,
    };
    WidgetryListViewColors {
        container: WidgetryListViewContainerColors {
            normal: container(DIVIDER, TEXT),
            focused: container(FOCUS, TEXT),
            disabled: container(DIVIDER, DISABLED_TEXT),
        },
        item: WidgetryListViewItemColors {
            normal: item(Color::NONE, TEXT),
            hovered: item(HOVER, TEXT),
            pressed: item(SELECTED, TEXT),
            selected: item(SELECTED, TEXT),
            disabled: item(DISABLED, DISABLED_TEXT),
            active_border: FOCUS,
            disabled_active_border: Color::NONE,
        },
    }
}

fn combo_box_colors(list: WidgetryListViewColors) -> WidgetryComboBoxColors {
    let field =
        |background, border, foreground, indicator_foreground| WidgetryComboBoxFieldStateColors {
            background,
            border,
            foreground,
            indicator_foreground,
        };
    let popup = |foreground| WidgetryComboBoxPopupStateColors {
        background: DIALOG,
        border: DIVIDER,
        foreground,
    };
    WidgetryComboBoxColors {
        field: WidgetryComboBoxFieldColors {
            normal: field(CONTROL, CONTROL_BORDER, TEXT, MUTED),
            hovered: field(HOVER, MUTED, TEXT, MUTED),
            pressed: field(SELECTED, CONTROL_BORDER, TEXT, TEXT),
            open: field(CONTROL, FOCUS, TEXT, TEXT),
            disabled: field(DISABLED, DIVIDER, DISABLED_TEXT, DISABLED_TEXT),
        },
        popup: WidgetryComboBoxPopupColors {
            normal: popup(TEXT),
            disabled: popup(DISABLED_TEXT),
        },
        list,
    }
}

fn check_box_colors() -> WidgetryCheckBoxColors {
    let state = |background, border, foreground, mark| WidgetryCheckBoxStateColors {
        background,
        border,
        foreground,
        mark,
    };
    let checked = WidgetryCheckBoxInteractionColors {
        normal: state(PRIMARY, PRIMARY, TEXT, PRIMARY_TEXT),
        hovered: state(PRIMARY_HOVER, PRIMARY_HOVER, TEXT, PRIMARY_TEXT),
        pressed: state(PRIMARY_PRESSED, PRIMARY_PRESSED, TEXT, PRIMARY_TEXT),
        disabled: state(DISABLED, DIVIDER, DISABLED_TEXT, DISABLED_TEXT),
    };
    WidgetryCheckBoxColors {
        unchecked: WidgetryCheckBoxInteractionColors {
            normal: state(CONTROL, CONTROL_BORDER, TEXT, Color::NONE),
            hovered: state(HOVER, MUTED, TEXT, Color::NONE),
            pressed: state(SELECTED, CONTROL_BORDER, TEXT, Color::NONE),
            disabled: state(DISABLED, DIVIDER, DISABLED_TEXT, Color::NONE),
        },
        checked,
        indeterminate: checked,
    }
}

fn file_entries() -> WidgetryFileDialogEntryColors {
    let state = |background, foreground| WidgetryFileDialogEntryStateColors {
        background,
        border: Color::NONE,
        foreground,
    };
    WidgetryFileDialogEntryColors {
        normal: state(Color::NONE, TEXT),
        selected: state(SELECTED, TEXT),
        disabled: state(Color::NONE, DISABLED_TEXT),
        active_border: FOCUS,
        disabled_active_border: Color::NONE,
    }
}

fn segmented_colors() -> WidgetrySegmentedColors {
    let frame = |border| WidgetrySegmentedContainerStateColors {
        background: SIDEBAR,
        border,
    };
    let state = |background, foreground| WidgetrySegmentedOptionStateColors {
        background,
        foreground,
    };
    WidgetrySegmentedColors {
        container: WidgetrySegmentedContainerColors {
            normal: frame(DIVIDER),
            focused: frame(FOCUS),
            disabled: frame(DISABLED),
        },
        option: WidgetrySegmentedOptionColors {
            unchecked: WidgetrySegmentedOptionInteractionColors {
                normal: state(Color::NONE, MUTED),
                hovered: state(HOVER, TEXT),
                disabled: state(Color::NONE, DISABLED_TEXT),
            },
            checked: WidgetrySegmentedOptionInteractionColors {
                normal: state(PRIMARY, PRIMARY_TEXT),
                hovered: state(PRIMARY_HOVER, PRIMARY_TEXT),
                disabled: state(SELECTED, TEXT),
            },
        },
    }
}

fn slider_colors() -> WidgetrySliderColors {
    let state = |fill, thumb| WidgetrySliderStateColors {
        track: DIVIDER,
        fill,
        thumb,
        focus_ring: FOCUS,
    };
    WidgetrySliderColors {
        normal: state(PRIMARY, PRIMARY_HOVER),
        hovered: state(PRIMARY_HOVER, TEXT),
        pressed: state(PRIMARY_PRESSED, FOCUS),
        disabled: state(DISABLED, DISABLED_TEXT),
    }
}
