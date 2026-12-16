use agentelier_bridge_connection::{
    BackgroundOutcome as Outcome, BackgroundUpdate, ConnectionEvent, SessionId, TaskId, TurnId,
};
use agentelier_ui_agent_host::AgentMessage;
use agentelier_ui_chat_session::{Chat, History};
use bevy::prelude::*;
use std::time::{Duration, Instant};

const NOTICE: Duration = Duration::from_secs(5);

#[derive(Default, Resource)]
pub(super) struct Board {
    pub open: bool,
    pub groups: Vec<Group>,
}

pub(super) struct Group {
    pub id: SessionId,
    pub title: String,
    pub archived: bool,
    pub selected: bool,
    pub collapsed: bool,
    pub tasks: Vec<Task>,
}

pub(super) struct Task {
    pub id: TaskId,
    pub turn: TurnId,
    pub action: &'static str,
    pub detail: String,
    pub intent: Option<String>,
    pub started: Instant,
    pub finished: Option<(Outcome, Instant)>,
    pub acknowledged: bool,
}

impl Task {
    pub fn elapsed(&self, now: Instant) -> u64 {
        self.finished
            .as_ref()
            .map_or(now, |(_, at)| *at)
            .saturating_duration_since(self.started)
            .as_secs()
    }

    pub fn failed(&self) -> bool {
        matches!(
            self.finished,
            Some((Outcome::Failed(_) | Outcome::Unconfirmed, _))
        )
    }

    fn expired(&self, now: Instant) -> bool {
        self.acknowledged
            || (!self.failed()
                && self
                    .finished
                    .as_ref()
                    .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= NOTICE))
    }
}

impl Board {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if !self.open {
            for task in self.groups.iter_mut().flat_map(|g| &mut g.tasks) {
                task.acknowledged |= task.finished.is_some() && !task.failed();
            }
        }
    }

    pub fn fold(&mut self, id: SessionId) {
        if let Some(group) = self.groups.iter_mut().find(|g| g.id == id) {
            group.collapsed = !group.collapsed;
        }
    }

    pub fn target(&self, id: TaskId) -> Option<(SessionId, TurnId)> {
        self.groups
            .iter()
            .filter(|g| self.open && !g.collapsed && !g.archived)
            .find_map(|g| {
                g.tasks
                    .iter()
                    .find(|task| task.id == id)
                    .map(|task| (g.id, task.turn))
            })
    }

    pub fn tasks(&self) -> impl Iterator<Item = &Task> {
        self.groups.iter().flat_map(|g| &g.tasks)
    }

    fn receive(&mut self, update: &BackgroundUpdate, history: &History) {
        match update {
            BackgroundUpdate::Started {
                origin,
                name,
                command,
                intent,
                at,
            } => {
                // Delegated agents have private sessions without a navigable chat.
                let Some(entry) = history.entries().iter().find(|s| s.id == origin.session) else {
                    return;
                };
                let group = match self.groups.iter_mut().find(|g| g.id == entry.id) {
                    Some(group) => group,
                    None => {
                        self.groups.push(Group {
                            id: entry.id,
                            title: entry.title.clone(),
                            archived: entry.archived,
                            selected: false,
                            collapsed: false,
                            tasks: Vec::new(),
                        });
                        self.groups
                            .last_mut()
                            .unwrap_or_else(|| panic!("Missing new background group"))
                    }
                };
                assert!(
                    !group.tasks.iter().any(|t| t.id == origin.task),
                    "Duplicate background task {}",
                    origin.task
                );
                group.tasks.push(Task {
                    id: origin.task,
                    turn: origin.turn,
                    action: agentelier_ui_chat_transcript::tool_action(name, command.as_deref()),
                    detail: command.as_ref().unwrap_or(name).clone(),
                    intent: intent.clone(),
                    started: *at,
                    finished: None,
                    acknowledged: false,
                });
            }
            BackgroundUpdate::Finished { task, outcome, at } => {
                if let Some(row) = self
                    .groups
                    .iter_mut()
                    .flat_map(|g| &mut g.tasks)
                    .find(|t| t.id == *task)
                {
                    row.finished = Some((outcome.clone(), *at));
                }
            }
        }
    }
}

pub(super) fn collect(
    mut events: MessageReader<AgentMessage>,
    history: Res<History>,
    chat: Res<Chat>,
    mut board: ResMut<Board>,
    motion: Query<&super::Curtain>,
) {
    for event in events.read() {
        if let ConnectionEvent::Background(update) = &event.0 {
            board.receive(update, &history);
        }
    }
    let now = Instant::now();
    if !board.open
        && motion.iter().all(|c| c.progress == 0.)
        && board.tasks().any(|t| t.expired(now))
    {
        for group in &mut board.groups {
            group.tasks.retain(|t| !t.expired(now));
        }
        board.groups.retain(|g| !g.tasks.is_empty());
    }
    if history.is_changed() {
        let mut changed = false;
        board.bypass_change_detection().groups.retain_mut(|group| {
            let Some(entry) = history.entries().iter().find(|s| s.id == group.id) else {
                changed = true;
                return false;
            };
            if entry.title != group.title || entry.archived != group.archived {
                group.title.clone_from(&entry.title);
                group.archived = entry.archived;
                changed = true;
            }
            true
        });
        if changed {
            board.set_changed();
        }
    }
    if chat.is_changed() || board.is_changed() {
        let selected = chat.session().map(|s| s.id);
        if board
            .groups
            .iter()
            .any(|g| g.selected != (Some(g.id) == selected))
        {
            for group in &mut board.groups {
                group.selected = Some(group.id) == selected;
            }
            board.groups.sort_by_key(|g| !g.selected);
        }
    }
}
