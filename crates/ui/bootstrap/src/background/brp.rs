use super::{Board, Curtain};
use agentelier_bridge_connection::{BackgroundOutcome as Outcome, SessionId, TaskId};
use agentelier_ui_runtime::brp::{BrpError, Request, register_method, track_named_entities};
use bevy::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Instant;

pub(super) fn install(app: &mut App) {
    track_named_entities(
        app,
        "main",
        &[
            ("BackgroundPendant", "background.toggle"),
            ("BackgroundPanel", "background.panel"),
            ("BackgroundScroll", "background.scroll"),
        ],
    );
    register_method(
        app,
        "background_tasks",
        "Read the task curtain, session groups, source turns, outcome and elapsed seconds without command text or output.",
        report,
    );
    register_method(
        app,
        "background_toggle",
        "Toggle the task curtain when the pendant is available.",
        toggle,
    );
    register_method(
        app,
        "background_fold",
        "Toggle a session group in the open task curtain.",
        fold,
    );
    register_method(
        app,
        "background_locate",
        "Locate a task's original work log from an expanded session group.",
        locate,
    );
}

#[derive(Serialize, JsonSchema)]
struct Report {
    open: bool,
    progress: f32,
    groups: Vec<Group>,
}

#[derive(Serialize, JsonSchema)]
struct Group {
    session: String,
    selected: bool,
    archived: bool,
    collapsed: bool,
    tasks: Vec<Row>,
}

#[derive(Serialize, JsonSchema)]
struct Row {
    task: String,
    turn: String,
    status: &'static str,
    seconds: u64,
}

fn report(
    In(params): Request,
    board: Res<Board>,
    curtains: Query<&Curtain>,
) -> Result<Report, BrpError> {
    params?;
    let now = Instant::now();
    Ok(Report {
        open: board.open,
        progress: curtains.single().map_or(0., |c| c.progress),
        groups: board
            .groups
            .iter()
            .map(|group| Group {
                session: group.id.to_string(),
                selected: group.selected,
                archived: group.archived,
                collapsed: group.collapsed,
                tasks: group
                    .tasks
                    .iter()
                    .map(|task| Row {
                        task: task.id.to_string(),
                        turn: task.turn.to_string(),
                        status: match task.finished.map(|(state, _)| state) {
                            None => "running",
                            Some(Outcome::Completed) => "completed",
                            Some(Outcome::Failed) => "failed",
                            Some(Outcome::Stopped) => "stopped",
                            Some(Outcome::Unconfirmed) => "unconfirmed",
                        },
                        seconds: task.elapsed(now),
                    })
                    .collect(),
            })
            .collect(),
    })
}

fn toggle(In(params): Request, mut board: ResMut<Board>) -> Result<bool, BrpError> {
    params?;
    if !board.open && board.groups.is_empty() {
        return Ok(false);
    }
    board.toggle();
    Ok(true)
}

#[derive(Deserialize, JsonSchema)]
struct Session {
    #[schemars(with = "String")]
    session: SessionId,
}

fn fold(In(params): Request<Session>, mut board: ResMut<Board>) -> Result<bool, BrpError> {
    let id = params?.session;
    if !board.open || !board.groups.iter().any(|g| g.id == id) {
        return Ok(false);
    }
    board.fold(id);
    Ok(true)
}

#[derive(Deserialize, JsonSchema)]
struct Task {
    #[schemars(with = "String")]
    task: TaskId,
}

fn locate(In(params): Request<Task>, world: &mut World) -> Result<bool, BrpError> {
    let board = world.resource::<Board>();
    let Some((session, turn)) = board.target(params?.task) else {
        return Ok(false);
    };
    Ok(agentelier_ui_chat_session::open_work_log(
        world, session, turn,
    ))
}
