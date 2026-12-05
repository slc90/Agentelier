use crate::{
    account::Agent,
    context::{ContextUsage, EffectiveContext},
    sessions::{
        self, MessageId, Reply, ReplyStatus, ResponseResult, Session, SessionId, SessionStore,
        TurnId, UserMessage,
    },
    worker::SubmitError,
};
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio_util::sync::CancellationToken;

pub enum SessionTarget {
    New(Arc<Session>),
    Existing(SessionId),
}

impl SessionTarget {
    pub(crate) fn id(&self) -> SessionId {
        match self {
            Self::New(session) => session.id,
            Self::Existing(id) => *id,
        }
    }
}

pub enum ChatEvent {
    TurnStarted {
        session: SessionId,
        turn: TurnId,
        operation_id: u64,
    },
    Accepted {
        session: Arc<Session>,
        messages: Vec<MessageId>,
        first: bool,
    },
    ResponseStarted {
        session: SessionId,
        turn: TurnId,
        response: MessageId,
    },
    Progress {
        session: SessionId,
        response: MessageId,
        assistant: String,
    },
    ResponseRecorded {
        session: Arc<Session>,
        response: MessageId,
    },
    Finished {
        operation_id: u64,
        session: Arc<Session>,
        status: ReplyStatus,
        discarded: Vec<MessageId>,
    },
}

struct SessionRuntime {
    operation_id: u64,
    stop: CancellationToken,
    queue: VecDeque<UserMessage>,
}

enum Boundary {
    Continue,
    End(ReplyStatus, Vec<MessageId>),
}

struct PreparedRequest {
    usage: ContextUsage,
    messages: Vec<MessageId>,
}

#[derive(Default)]
pub(crate) struct SessionManager(Mutex<HashMap<SessionId, SessionRuntime>>);

impl SessionManager {
    fn sessions(&self) -> MutexGuard<'_, HashMap<SessionId, SessionRuntime>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Session manager lock was poisoned"))
    }

    pub(crate) fn enqueue(
        &self,
        store: &SessionStore,
        target: SessionTarget,
        operation_id: u64,
        user: UserMessage,
        wake: impl FnOnce(SessionTarget) -> Result<(), SubmitError>,
    ) -> Result<(), SubmitError> {
        let id = target.id();
        if matches!(target, SessionTarget::Existing(_))
            && let Some(reason) = sessions::expect_execution(
                id,
                "context_send_restriction",
                store.persisted_send_restriction(id),
            )
        {
            return Err(SubmitError::SessionRestricted(reason));
        }
        let mut sessions = self.sessions();
        match sessions.entry(id) {
            Entry::Occupied(mut slot) => {
                slot.get_mut().queue.push_back(user);
                Ok(())
            }
            Entry::Vacant(slot) => {
                wake(target)?;
                slot.insert(SessionRuntime {
                    operation_id,
                    stop: CancellationToken::new(),
                    queue: VecDeque::from([user]),
                });
                Ok(())
            }
        }
    }

    fn boundary(&self, id: SessionId, status: ReplyStatus, model_continues: bool) -> Boundary {
        let mut sessions = self.sessions();
        let Entry::Occupied(mut slot) = sessions.entry(id) else {
            panic!("Active session {id} disappeared");
        };
        let runtime = slot.get_mut();
        if status == ReplyStatus::Completed
            && !runtime.stop.is_cancelled()
            && (model_continues || !runtime.queue.is_empty())
        {
            return Boundary::Continue;
        }
        let status = if status == ReplyStatus::Completed && runtime.stop.is_cancelled() {
            ReplyStatus::Stopped
        } else {
            status
        };
        Boundary::End(
            status,
            slot.remove()
                .queue
                .into_iter()
                .map(|user| user.id)
                .collect(),
        )
    }

    fn prepare(&self, id: SessionId, context: &EffectiveContext) -> PreparedRequest {
        let sessions = self.sessions();
        let queue = &sessions
            .get(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"))
            .queue;
        PreparedRequest {
            usage: context.measure(queue),
            messages: queue.iter().map(|user| user.id).collect(),
        }
    }

    fn take_prepared(&self, id: SessionId, prepared: &PreparedRequest) -> Vec<UserMessage> {
        let mut sessions = self.sessions();
        let queue = &mut sessions
            .get_mut(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"))
            .queue;
        assert!(
            queue
                .iter()
                .take(prepared.messages.len())
                .map(|user| user.id)
                .eq(prepared.messages.iter().copied()),
            "Session {id} prepared messages no longer match its queue"
        );
        queue.drain(..prepared.messages.len()).collect()
    }

    pub(crate) fn stop(&self, id: SessionId) -> bool {
        let sessions = self.sessions();
        if let Some(runtime) = sessions.get(&id)
            && !runtime.stop.is_cancelled()
        {
            runtime.stop.cancel();
            tracing::debug!(session = %id, operation_id = runtime.operation_id, "已请求停止会话轮次");
            return true;
        }
        false
    }

    pub(crate) async fn run(
        &self,
        agent: &Agent,
        store: &SessionStore,
        target: SessionTarget,
        shutdown: &CancellationToken,
        deliver: impl Fn(ChatEvent),
    ) {
        let id = target.id();
        let (operation_id, stop) = {
            let sessions = self.sessions();
            let runtime = sessions
                .get(&id)
                .unwrap_or_else(|| panic!("Queued session {id} has no runtime"));
            (runtime.operation_id, runtime.stop.clone())
        };
        let mut first = matches!(target, SessionTarget::New(_));
        let mut session = match target {
            SessionTarget::New(session) => {
                store.create_session(&session);
                session
            }
            SessionTarget::Existing(id) => Arc::new(sessions::expect_execution(
                id,
                "turn_started",
                store.load(id),
            )),
        };
        let capacity = agent.model_capacity(&session.selection.model);
        tracing::debug!(session = %id, model = %session.selection.model, ?capacity, "已选定会话上下文容量");
        let mut context = store.restore_context(&session);
        let turn = store.start_turn(Arc::make_mut(&mut session));
        deliver(ChatEvent::TurnStarted {
            session: id,
            turn,
            operation_id,
        });
        let (status, discarded) = loop {
            if stop.is_cancelled() {
                let Boundary::End(status, dropped) = self.boundary(id, ReplyStatus::Stopped, false)
                else {
                    unreachable!("Stopped session continued");
                };
                break (status, dropped);
            }
            let prepared = self.prepare(id, &context);
            tracing::debug!(session = %id, %turn, current_tokens = prepared.usage.current,
                projected_tokens = prepared.usage.projected, "已估算普通请求上下文");
            if !prepared.messages.is_empty() {
                let count = prepared.messages.len();
                let users = self.take_prepared(id, &prepared);
                store.accept_users(Arc::make_mut(&mut session), turn, users);
                let accepted = &session
                    .turns
                    .last()
                    .unwrap_or_else(|| panic!("Session {id} accepted users without a turn"))
                    .messages;
                context.append(&accepted[accepted.len() - count..]);
                deliver(ChatEvent::Accepted {
                    session: Arc::clone(&session),
                    messages: prepared.messages,
                    first,
                });
                first = false;
            }
            if stop.is_cancelled() {
                let Boundary::End(status, dropped) = self.boundary(id, ReplyStatus::Stopped, false)
                else {
                    unreachable!("Stopped session continued");
                };
                break (status, dropped);
            }
            let response = MessageId::new_v4();
            deliver(ChatEvent::ResponseStarted {
                session: id,
                turn,
                response,
            });
            let mut text = String::new();
            let completion = tokio::select! {
                biased;
                () = shutdown.cancelled() => {
                    self.sessions().remove(&id);
                    return;
                }
                () = stop.cancelled() => Err(ResponseResult::Stopped),
                result = agent.reply(operation_id, &session, context.items(), &mut text, |assistant| {
                    deliver(ChatEvent::Progress { session: id, response, assistant: assistant.to_owned() });
                }) => result.map_err(ResponseResult::Failed),
            };
            let (result, status, end_turn, usage) = match completion {
                Ok(completion) => (
                    ResponseResult::Completed(completion.items),
                    ReplyStatus::Completed,
                    completion.end_turn,
                    completion.usage,
                ),
                Err(result) => {
                    let status = match &result {
                        ResponseResult::Stopped => ReplyStatus::Stopped,
                        ResponseResult::Failed(reason) => ReplyStatus::Failed(reason.clone()),
                        ResponseResult::Completed(_) => {
                            unreachable!("Completed response as an error")
                        }
                    };
                    (result, status, None, None)
                }
            };
            tracing::debug!(session = %id, %turn, %response, ?end_turn, ?usage, "模型请求已结束");
            store.record_response(
                Arc::make_mut(&mut session),
                turn,
                Reply {
                    id: response,
                    text,
                    result,
                    usage,
                },
            );
            let reply = session
                .turns
                .last()
                .and_then(|turn| turn.last_reply())
                .unwrap_or_else(|| panic!("Session {id} lost recorded reply {response}"));
            context.record_reply(reply);
            deliver(ChatEvent::ResponseRecorded {
                session: Arc::clone(&session),
                response,
            });
            tokio::task::yield_now().await;
            match self.boundary(id, status, end_turn == Some(false)) {
                Boundary::Continue => {}
                Boundary::End(status, dropped) => break (status, dropped),
            }
        };
        store.end_turn(Arc::make_mut(&mut session), turn, status.clone());
        deliver(ChatEvent::Finished {
            operation_id,
            session,
            status,
            discarded,
        });
    }
}
