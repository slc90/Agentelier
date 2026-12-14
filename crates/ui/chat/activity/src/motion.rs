use agentelier_bridge_connection::{MessageId, SessionId, TurnId};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Hidden,
    Thinking {
        returning: bool,
    },
    Speaking,
    UsingTools,
    Reconnecting,
    Settling,
    Failure,
    Compacting,
    CompactionSuccess,
    CompactionFailure,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReplyTarget {
    pub session: SessionId,
    pub response: MessageId,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CompactionTarget {
    pub session: SessionId,
    pub turn: TurnId,
    pub id: MessageId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MotionTarget {
    Preparing,
    Reply(ReplyTarget),
    Tool(SessionId),
    Compaction(CompactionTarget),
}
