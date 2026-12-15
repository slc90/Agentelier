#[cfg(feature = "brp")]
mod brp;
mod motion;
mod touch;

use agentelier_bridge_connection::{
    ChatEvent, ConnectionEvent, DoodleCue, ExpressionRequest, ExpressionSample, Gesture,
    ReplyStatus, SessionId, VoiceEmotion, VoiceSample,
};
use agentelier_ui_agent_host::{AgentHost, AgentMessage};
use agentelier_ui_chat_activity::{ChatActivity, Stage};
use agentelier_ui_chat_session::{Chat, Composer, SessionSystems};
use agentelier_ui_workspace_art::PortraitPose;
use bevy::{input_focus::InputFocus, prelude::*, text::EditableText, window::PrimaryWindow};
use bevy_widgetry::text_field::WidgetryTextFieldHeadless;
use motion::{Action, Motion};

pub struct PortraitPlugin;

impl Plugin for PortraitPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Cues>()
            .init_resource::<Motion>()
            .add_systems(
                Update,
                (conversation, typing, touch::interact, perform)
                    .chain()
                    .after(SessionSystems),
            );
        #[cfg(feature = "brp")]
        brp::install(app);
    }
}

#[derive(Resource, Default)]
struct Cues {
    session: Option<SessionId>,
    task: Option<Action>,
    watching: Option<ExpressionRequest>,
    last: Option<ExpressionSample>,
    expression_left: f32,
    voice: Option<VoiceSample>,
    doodle: Option<DoodleCue>,
    spoken_tone: Option<VoiceEmotion>,
    reaction: Option<(Action, f32)>,
    typing_left: f32,
    touch: touch::Touch,
    idle: f32,
}

const REACTION_SECONDS: f32 = 1.85;
const LISTEN_SECONDS: f32 = 2.6;

impl Cues {
    fn gesture(&self) -> Option<Action> {
        if self.expression_left <= 0. {
            return None;
        }
        match self.last?.gesture? {
            Gesture::Still => None,
            Gesture::Nod => Some(Action::Nod),
            Gesture::LeanIn => Some(Action::Look),
            Gesture::Wink => Some(Action::Wink),
            Gesture::Celebrate => Some(Action::Finish),
            Gesture::Comfort => Some(Action::Soothe),
        }
    }

    fn completion(&self) -> Action {
        use VoiceEmotion::*;
        match self
            .spoken_tone
            .or_else(|| self.last.and_then(|s| s.emotion))
        {
            Some(Happy | Excited | Surprised) => Action::Finish,
            _ => Action::Nod,
        }
    }
}

fn conversation(
    mut messages: MessageReader<AgentMessage>,
    host: Res<AgentHost>,
    chat: Res<Chat>,
    activity: Res<ChatActivity>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut cues: ResMut<Cues>,
    mut visible: Local<bool>,
) {
    if window.visible && !*visible {
        host.warm_expression_connection();
    }
    *visible = window.visible;
    let current = chat.session();
    let selected = current.map(|s| s.id);
    if cues.session != selected {
        *cues = Cues {
            session: selected,
            ..default()
        };
    }
    cues.voice = host.voice_sample();
    cues.doodle = host.doodle_cue(selected);
    if let Some(voice) = cues.voice
        && cues.task.is_some()
    {
        cues.spoken_tone = Some(voice.emotion);
    }
    for message in messages.read() {
        let ConnectionEvent::Chat(event) = &message.0 else {
            continue;
        };
        match event {
            ChatEvent::Accepted {
                session, messages, ..
            } if Some(session.id) == selected => {
                cues.last = None;
                cues.spoken_tone = None;
                cues.expression_left = 0.;
                cues.typing_left = 0.;
                cues.reaction = None;
                cues.watching = if window.visible && cues.voice.is_none() {
                    host.request_expression(session, messages)
                } else {
                    None
                };
            }
            ChatEvent::Finished {
                session, status, ..
            } if Some(session.id) == selected => {
                cues.watching = None;
                cues.expression_left = 0.;
                cues.reaction = match status {
                    ReplyStatus::Completed => Some((cues.completion(), REACTION_SECONDS)),
                    ReplyStatus::Failed(_) => Some((Action::Puzzled, REACTION_SECONDS)),
                    ReplyStatus::Interrupted | ReplyStatus::Stopped => {
                        Some((Action::Listen, LISTEN_SECONDS))
                    }
                    ReplyStatus::Pending => unreachable!("A finished reply cannot remain pending"),
                };
            }
            _ => {}
        }
    }
    cues.task = current.and_then(|s| {
        if activity
            .compactions(s.id)
            .any(|a| a.stage == Stage::Compacting)
            || activity.background().using_tools.contains_key(&s.id)
        {
            return Some(Action::Work);
        }
        if !activity.pending(s.id).is_empty() {
            return Some(Action::Listen);
        }
        if !activity.is_working(s.id) {
            return None;
        }
        let stage = s
            .turns
            .last()
            .and_then(|turn| activity.response(s.id, turn.id))
            .map(|(response, text)| activity.stage(s.id, response, text));
        Some(match stage {
            Some(Stage::Reconnecting | Stage::Failure) => Action::Puzzled,
            Some(Stage::Speaking) => Action::Explain,
            _ => Action::Think,
        })
    });
    if !window.visible
        || cues.voice.is_some()
        || cues.task.is_none()
        || selected.is_some_and(|id| !activity.pending(id).is_empty())
    {
        cues.watching = None;
        cues.expression_left = 0.;
    } else if let Some(sample) = cues.watching.as_ref().and_then(ExpressionRequest::sample) {
        cues.last = Some(sample);
        cues.watching = None;
        cues.expression_left = REACTION_SECONDS;
    }
    if cues.task.is_some() || cues.voice.is_some() || !window.visible {
        cues.reaction = None;
    }
}

fn typing(
    host: Res<AgentHost>,
    window: Single<&Window, With<PrimaryWindow>>,
    focus: Res<InputFocus>,
    field: Query<&WidgetryTextFieldHeadless, With<Composer>>,
    editors: Query<&EditableText, Changed<EditableText>>,
    mut previous_length: Local<usize>,
    mut cues: ResMut<Cues>,
) {
    if !window.visible {
        cues.typing_left = 0.;
        return;
    }
    if let Ok(field) = field.single()
        && let Ok(editor) = editors.get(field.editor)
    {
        // The caret also marks the editor as changed while the draft is untouched.
        let length = editor.value().into_iter().map(str::len).sum::<usize>();
        if focus.get() == Some(field.editor) && length != *previous_length && length > 0 {
            if cues.typing_left <= 0. && cues.task.is_none() && cues.voice.is_none() {
                host.warm_expression_connection();
            }
            cues.typing_left = LISTEN_SECONDS;
            cues.reaction = None;
        }
        *previous_length = length;
    }
}

fn perform(
    mut cues: ResMut<Cues>,
    mut motion: ResMut<Motion>,
    mut pose: ResMut<PortraitPose>,
    window: Single<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
) {
    if !window.visible {
        return;
    }
    let dt = time.delta_secs().min(motion::MAX_STEP);
    let action = if matches!(cues.doodle, Some(DoodleCue::Drawing)) {
        Some(Action::Scribble)
    } else if cues.voice.is_some() {
        Some(Action::Talk)
    } else if matches!(cues.doodle, Some(DoodleCue::Expectant)) {
        Some(Action::Look)
    } else if let Some(task) = cues.task {
        Some(cues.gesture().unwrap_or(task))
    } else if cues.typing_left > 0. {
        Some(Action::Listen)
    } else {
        cues.reaction
            .map(|r| r.0)
            .or_else(|| cues.touch.focus().map(|_| Action::Rest))
    };
    let action = if let Some(action) = action {
        cues.idle = 0.;
        action
    } else {
        cues.idle += dt;
        motion::idle(cues.idle)
    };
    let feeling = (cues.expression_left > 0. && cues.doodle.is_none())
        .then_some(cues.last)
        .flatten()
        .and_then(|s| s.emotion);
    motion.advance(dt, action, cues.voice, feeling, &cues.touch, &mut pose);
    cues.typing_left = (cues.typing_left - dt).max(0.);
    cues.expression_left = (cues.expression_left - dt).max(0.);
    cues.reaction = cues
        .reaction
        .and_then(|(a, t)| (t > dt).then_some((a, t - dt)));
}
