use crate::{ChatEvent, ConnectionEvent, MessageId, ReplyUpdate, SessionId};
use std::{
    collections::{HashMap, hash_map::Entry},
    sync::{Mutex, MutexGuard},
};

pub(super) enum Queued {
    Event(ConnectionEvent),
    Progress(MessageId),
}

struct Progress {
    session: SessionId,
    update: ReplyUpdate,
    reconnecting: Option<String>,
}

#[derive(Default)]
pub(super) struct PendingReplies(Mutex<HashMap<MessageId, Progress>>);

impl PendingReplies {
    fn entries(&self) -> MutexGuard<'_, HashMap<MessageId, Progress>> {
        self.0
            .lock()
            .unwrap_or_else(|_| panic!("Chat progress lock was poisoned"))
    }

    pub(super) fn push(&self, event: ConnectionEvent) -> Option<Queued> {
        let ConnectionEvent::Chat(ChatEvent::Progress {
            session,
            response,
            update,
            reconnecting,
        }) = event
        else {
            return Some(Queued::Event(event));
        };
        match self.entries().entry(response) {
            Entry::Vacant(slot) => {
                slot.insert(Progress {
                    session,
                    update,
                    reconnecting,
                });
                Some(Queued::Progress(response))
            }
            Entry::Occupied(mut slot) => {
                let current = slot.get_mut();
                assert_eq!(
                    current.session, session,
                    "Response {response} changed sessions"
                );
                match update {
                    ReplyUpdate::Append(delta) => current.update.append(&delta),
                    ReplyUpdate::Replace(_) => current.update = update,
                }
                current.reconnecting = reconnecting;
                None
            }
        }
    }

    pub(super) fn take(&self, queued: Queued) -> ConnectionEvent {
        let response = match queued {
            Queued::Progress(response) => response,
            Queued::Event(event) => return event,
        };
        let Progress {
            session,
            update,
            reconnecting,
        } = self
            .entries()
            .remove(&response)
            .unwrap_or_else(|| panic!("Missing progress for response {response}"));
        ConnectionEvent::Chat(ChatEvent::Progress {
            session,
            response,
            update,
            reconnecting,
        })
    }
}
