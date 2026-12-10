use agentelier_ui_theme as theme;
use bevy::prelude::*;

const SIDEBAR_SHARE: f32 = 1.0;
const CONTENT_SHARE: f32 = 3.0;
const DIVIDER_WIDTH: f32 = 1.0;
// Match the inside of Widgetry's 8 px window corner and 1 px frame border.
const SIDEBAR_CORNER_RADIUS: f32 = 7.0;

pub(super) fn workspace(sidebar: impl SceneList, content: impl SceneList) -> impl Scene {
    bsn! {
        Name("Workspace")
        Node {
            width: percent(100), height: percent(100), min_height: px(0),
            display: Display::Grid,
            grid_template_columns: {vec![GridTrack::flex(SIDEBAR_SHARE), GridTrack::px(DIVIDER_WIDTH), GridTrack::flex(CONTENT_SHARE)]},
            grid_template_rows: {vec![GridTrack::flex(1.0)]},
        }
        Children [
            Name("WorkspaceSidebar")
            BackgroundColor(theme::SIDEBAR)
            Node {
                min_width: px(0), min_height: px(0), overflow: Overflow::clip(),
                border_radius: BorderRadius::bottom_left(px(SIDEBAR_CORNER_RADIUS)),
            }
            Children [{sidebar}]--
            Name("WorkspaceDivider")
            Node {}
            BackgroundColor(theme::DIVIDER)
            template(|_| Ok(Pickable::IGNORE))--
            Name("WorkspaceContent")
            Node { min_width: px(0), min_height: px(0), overflow: Overflow::clip() }
            Children [{content}]
        ]
    }
}
