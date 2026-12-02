use agentelier_bridge_connection::{Session, SessionId};
use std::{collections::VecDeque, sync::Arc};

const RECENT_SESSION_LIMIT: usize = 5;

#[derive(Default)]
pub(super) struct SessionCache(VecDeque<Arc<Session>>);

impl SessionCache {
    pub(super) fn get(&self, id: SessionId) -> Option<&Arc<Session>> {
        self.0.iter().find(|session| session.id == id)
    }

    pub(super) fn get_mut(&mut self, id: SessionId) -> Option<&mut Arc<Session>> {
        self.0.iter_mut().find(|session| session.id == id)
    }

    pub(super) fn opened(&mut self, session: Arc<Session>) {
        self.remove(session.id);
        self.0.push_front(session);
        self.0.truncate(RECENT_SESSION_LIMIT);
    }

    pub(super) fn remove(&mut self, id: SessionId) {
        self.0.retain(|session| session.id != id);
    }

    #[cfg(feature = "brp")]
    pub(super) fn ids(&self) -> impl Iterator<Item = SessionId> + '_ {
        self.0.iter().map(|session| session.id)
    }
}
