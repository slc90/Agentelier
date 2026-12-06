use agentelier_bridge_connection::LoadedInstruction;
use agentelier_ui_chat_session::{Chat, ProjectInstructionState, SessionSystems};
use agentelier_ui_shell::flat_button::flat_button;
use bevy::{
    prelude::*, scene::RelatedScenes, text::LineBreak, ui::InteractionDisabled,
    ui_widgets::Activate,
};
use bevy_widgetry::{
    path_display::display_path, scene::WidgetrySceneCommandsExt, scroll_area::WidgetryScrollArea,
    text::WidgetryText,
};

const PANEL_HEIGHT: f32 = 220.0;

#[derive(Default, Resource)]
struct OpenInstructions(Option<u64>);

#[derive(Component)]
struct Entry;

#[derive(Component)]
struct EntryLabel;

#[derive(Component, Default)]
struct Panel {
    session_revision: Option<u64>,
}

#[derive(Component, FromTemplate)]
struct SourceToggle {
    body: Entity,
}

#[derive(Component)]
struct SourceArrow;

pub(super) fn install(app: &mut App) {
    app.init_resource::<OpenInstructions>()
        .add_systems(Update, sync.after(SessionSystems));
    #[cfg(feature = "brp")]
    {
        use agentelier_ui_runtime::brp::{register_method, track_named_entities};
        track_named_entities(
            app,
            "chat",
            &[
                ("ChatProjectInstructions", "instructions.entry"),
                ("ChatProjectInstructionPanel", "instructions.panel"),
            ],
        );
        register_method(
            app,
            "chat_project_instructions",
            "Read the current chat's project instruction loading and disclosure state.",
            brp_state,
        );
    }
}

pub(super) fn entry() -> impl Scene {
    bsn! {
        Name("ChatProjectInstructions")
        @flat_button(JustifyContent::Center, bsn_list! {
            template(|_| Ok(EntryLabel))
            Text("项目指令 · 待加载") WidgetryText Pickable::IGNORE
            TextLayout { linebreak: LineBreak::NoWrap }
        })
        template(|_| Ok(Entry)) InteractionDisabled
        Node { width: Val::Auto }
        on(toggle_entry)
    }
}

pub(super) fn panel() -> impl Scene {
    bsn! {
        Name("ChatProjectInstructionPanel")
        template(|_| Ok(Panel::default()))
        Node { width: percent(100), display: Display::None }
        BackgroundColor(Color::srgba_u8(28, 28, 28, 232))
    }
}

fn toggle_entry(_: On<Activate>, chat: Res<Chat>, mut open: ResMut<OpenInstructions>) {
    if matches!(
        chat.project_instruction_state(),
        ProjectInstructionState::Loaded(_)
    ) {
        let revision = chat.session_open_revision();
        open.0 = (open.0 != Some(revision)).then_some(revision);
    }
}

fn sync(
    chat: Res<Chat>,
    open: Res<OpenInstructions>,
    entries: Query<(Entity, Has<InteractionDisabled>), With<Entry>>,
    mut panels: Query<(Entity, &mut Panel, &mut Node, Option<&Children>)>,
    mut labels: Query<&mut Text, With<EntryLabel>>,
    mut commands: Commands,
) {
    let revision = chat.session_open_revision();
    let state = chat.project_instruction_state();
    let expanded = open.0 == Some(revision) && matches!(state, ProjectInstructionState::Loaded(_));
    let label = match state {
        ProjectInstructionState::Pending => "项目指令 · 待加载",
        ProjectInstructionState::Empty => "项目指令 · 无指令",
        ProjectInstructionState::Failed(_) => "项目指令 · 加载失败",
        ProjectInstructionState::Loaded(_) if expanded => "项目指令 · 已加载 -",
        ProjectInstructionState::Loaded(_) => "项目指令 · 已加载 +",
    };
    let enabled = matches!(state, ProjectInstructionState::Loaded(_));
    for mut text in &mut labels {
        if text.0 != label {
            text.0 = label.to_owned();
        }
    }
    for (entity, disabled) in &entries {
        if enabled && disabled {
            commands.entity(entity).remove::<InteractionDisabled>();
        } else if !enabled && !disabled {
            commands.entity(entity).insert(InteractionDisabled);
        }
    }
    let visible_revision = expanded.then_some(revision);
    for (entity, mut panel, mut node, children) in &mut panels {
        if panel.session_revision == visible_revision {
            continue;
        }
        panel.session_revision = visible_revision;
        for child in children.into_iter().flatten() {
            commands.entity(*child).despawn();
        }
        node.display = Display::None;
        if let ProjectInstructionState::Loaded(sources) = state
            && expanded
        {
            commands
                .spawn_scene_with_error_handler(scroll(sources))
                .insert(ChildOf(entity));
            node.display = Display::Flex;
        }
    }
}

fn scroll(sources: &[LoadedInstruction]) -> impl Scene + use<> {
    let rows = sources
        .iter()
        .enumerate()
        .map(|(index, source)| row(index, source))
        .collect::<Vec<_>>();
    bsn! {
        @WidgetryScrollArea {
            @children: bsn_list! {
                Node { width: percent(100), flex_direction: FlexDirection::Column, row_gap: px(4), padding: UiRect::all(px(8)) }
                @{RelatedScenes::<Children>::new(rows)}
            }
        }
        Node { width: percent(100), height: px(PANEL_HEIGHT) }
    }
}

fn row(index: usize, source: &LoadedInstruction) -> impl Scene + use<> {
    let path = display_path(&source.path);
    let header = if source.truncated {
        format!("已截断  ·  {path}")
    } else {
        path.clone()
    };
    let scope = format!("作用目录  {}", display_path(&source.scope));
    let body = if source.body.is_empty() {
        "无正文".to_owned()
    } else {
        source.body.clone()
    };
    bsn! {
        Node { width: percent(100), flex_direction: FlexDirection::Column }
        Children [
            @flat_button(JustifyContent::Start, bsn_list! {
                template(|_| Ok(SourceArrow))
                Text("+") WidgetryText Pickable::IGNORE
                Node { flex_shrink: 0.0 }--
                Text({header.clone()}) WidgetryText Pickable::IGNORE
                TextLayout { linebreak: LineBreak::NoWrap }
                Node { min_width: px(0), flex_shrink: 1.0 }
            })
            @address(index)
            SourceToggle { body: #Body }
            on(toggle_source)--
            #Body
            Node {
                display: Display::None, flex_direction: FlexDirection::Column, row_gap: px(6),
                padding: UiRect::axes(px(12), px(8)), width: percent(100),
            }
            Children [
                Text({path.clone()}) WidgetryText TextLayout { linebreak: LineBreak::AnyCharacter }--
                Text({scope.clone()}) WidgetryText TextLayout { linebreak: LineBreak::AnyCharacter }--
                Text({body.clone()}) WidgetryText TextLayout { linebreak: LineBreak::AnyCharacter }
            ]
        ]
    }
}

fn address(_index: usize) -> impl Scene {
    #[cfg(feature = "brp")]
    return bsn! {
        template(move |_| Ok(agentelier_ui_runtime::brp::BrpEntity::new(
            "chat", format!("instructions.source/{_index}"),
        )))
    };
    #[cfg(not(feature = "brp"))]
    bsn! {}
}

fn toggle_source(
    event: On<Activate>,
    toggles: Query<&SourceToggle>,
    children: Query<&Children>,
    mut bodies: Query<&mut Node>,
    mut labels: Query<&mut Text, With<SourceArrow>>,
) {
    let Ok(source) = toggles.get(event.entity) else {
        return;
    };
    let mut body = bodies
        .get_mut(source.body)
        .unwrap_or_else(|error| panic!("Missing project instruction body: {error}"));
    let expanded = body.display == Display::None;
    body.display = if expanded {
        Display::Flex
    } else {
        Display::None
    };
    let mut arrow = children
        .iter_descendants(event.entity)
        .find(|&entity| labels.contains(entity))
        .and_then(|entity| labels.get_mut(entity).ok())
        .unwrap_or_else(|| panic!("Missing project instruction arrow"));
    arrow.0 = if expanded { "-" } else { "+" }.to_owned();
}

#[cfg(feature = "brp")]
#[derive(serde::Serialize, schemars::JsonSchema)]
struct InstructionView {
    state: &'static str,
    expanded: bool,
    source_count: usize,
    error: Option<String>,
}

#[cfg(feature = "brp")]
fn brp_state(
    In(params): agentelier_ui_runtime::brp::Request,
    chat: Res<Chat>,
    open: Res<OpenInstructions>,
) -> Result<InstructionView, agentelier_ui_runtime::brp::BrpError> {
    params?;
    let (state, count, error) = match chat.project_instruction_state() {
        ProjectInstructionState::Pending => ("pending", 0, None),
        ProjectInstructionState::Empty => ("empty", 0, None),
        ProjectInstructionState::Loaded(sources) => ("loaded", sources.len(), None),
        ProjectInstructionState::Failed(reason) => ("failed", 0, Some(reason.to_owned())),
    };
    Ok(InstructionView {
        state,
        expanded: count > 0 && open.0 == Some(chat.session_open_revision()),
        source_count: count,
        error,
    })
}
