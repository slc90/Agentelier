use crate::{
    account::Agent,
    sessions::{
        self, MessageId, Reply, ReplyStatus, ResponseResult, Session, SessionId, SessionStore,
        TurnId, UserMessage,
    },
    worker::SubmitError,
};
use std::{
    collections::{HashMap, hash_map::Entry},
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
    Accepted {
        operation_id: u64,
        session: Arc<Session>,
        turn: TurnId,
        message: MessageId,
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
    },
}

struct SessionRuntime {
    operation_id: u64,
    stop: CancellationToken,
}

#[derive(Default)]
pub(crate) struct SessionManager(Mutex<HashMap<SessionId, SessionRuntime>>);

impl SessionManager {
    fn sessions(&self) -> MutexGuard<'_, HashMap<SessionId, SessionRuntime>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Session manager lock was poisoned"))
    }

    pub(crate) fn start(&self, id: SessionId, operation_id: u64) -> Result<(), SubmitError> {
        let mut sessions = self.sessions();
        let Entry::Vacant(slot) = sessions.entry(id) else {
            return Err(SubmitError::DuplicateOperation);
        };
        slot.insert(SessionRuntime {
            operation_id,
            stop: CancellationToken::new(),
        });
        Ok(())
    }

    pub(crate) fn finish(&self, id: SessionId) {
        self.sessions()
            .remove(&id)
            .unwrap_or_else(|| panic!("Active session {id} disappeared"));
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
        user: UserMessage,
        shutdown: &CancellationToken,
        deliver: impl Fn(ChatEvent),
    ) {
        let id = target.id();
        let (operation_id, stop) = {
            let sessions = self.sessions();
            let runtime = &sessions[&id];
            (runtime.operation_id, runtime.stop.clone())
        };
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
        let message = user.id;
        let turn = store.start_turn(Arc::make_mut(&mut session), user);
        deliver(ChatEvent::Accepted {
            operation_id,
            session: Arc::clone(&session),
            turn,
            message,
        });
        let status = loop {
            if stop.is_cancelled() {
                break ReplyStatus::Stopped;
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
                    self.finish(id);
                    return;
                }
                () = stop.cancelled() => Err(ResponseResult::Stopped),
                result = agent.reply(operation_id, Arc::clone(&session), &mut text, |assistant| {
                    deliver(ChatEvent::Progress { session: id, response, assistant: assistant.to_owned() });
                }) => result.map_err(ResponseResult::Failed),
            };
            let (result, status, end_turn) = match completion {
                Ok(completion) => (
                    ResponseResult::Completed(completion.items),
                    ReplyStatus::Completed,
                    completion.end_turn,
                ),
                Err(result) => {
                    let status = match &result {
                        ResponseResult::Stopped => ReplyStatus::Stopped,
                        ResponseResult::Failed(reason) => ReplyStatus::Failed(reason.clone()),
                        ResponseResult::Completed(_) => {
                            unreachable!("Completed response as an error")
                        }
                    };
                    (result, status, None)
                }
            };
            tracing::debug!(session = %id, %turn, %response, ?end_turn, "模型请求已结束");
            store.record_response(
                Arc::make_mut(&mut session),
                turn,
                Reply {
                    id: response,
                    text,
                    result,
                },
            );
            deliver(ChatEvent::ResponseRecorded {
                session: Arc::clone(&session),
                response,
            });
            if end_turn != Some(false) {
                break status;
            }
            tokio::task::yield_now().await;
        };
        store.end_turn(Arc::make_mut(&mut session), turn, status.clone());
        self.finish(id);
        deliver(ChatEvent::Finished {
            operation_id,
            session,
            status,
        });
    }
}
