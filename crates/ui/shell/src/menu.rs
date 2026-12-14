use agentelier_ui_theme::{Wash, surface};
use bevy::prelude::*;

pub const WIDTH: f32 = 144.0;
pub const ITEM_HEIGHT: f32 = 32.0;
pub const ITEM_INSET: f32 = 8.0;
const PADDING: f32 = 4.0;
const BORDER: f32 = 1.0;
pub const SINGLE_ITEM_HEIGHT: f32 = ITEM_HEIGHT + 2.0 * (PADDING + BORDER);

pub fn panel(children: impl SceneList) -> impl Scene {
    bsn! {
        Node { position_type: PositionType::Absolute, width: px(WIDTH), flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(PADDING)), border: UiRect::all(px(BORDER)), border_radius: BorderRadius::all(px(10)) }
        @surface(Wash::Glaze) BackgroundColor(agentelier_ui_theme::DIALOG)
        template(|_| Ok(BorderColor::all(agentelier_ui_theme::DIVIDER)))
        Children [{children}]
    }
}
