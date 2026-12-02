use super::{NameSource, Session, SessionId, SessionName};
use crate::{projects::ProjectId, record_files::RecordFiles};
use serde::{
    Deserialize, Deserializer,
    de::{Error, IgnoredAny, SeqAccess, Visitor},
};
use std::{cmp::Reverse, fmt, io, marker::PhantomData};

pub struct SessionSummary {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub title: String,
    pub name_source: NameSource,
    pub archived: bool,
    pub updated_at: u64,
}

#[derive(Deserialize)]
struct StoredSummary {
    id: SessionId,
    project_id: Option<ProjectId>,
    name: Option<SessionName>,
    #[serde(default)]
    archived: bool,
    updated_at: u64,
    #[serde(rename = "turns", deserialize_with = "first_turn")]
    _first: IgnoredAny,
}

#[derive(Deserialize)]
struct LegacyTitle {
    #[serde(rename = "turns", deserialize_with = "first_turn")]
    first: UserMessage,
}

#[derive(Deserialize)]
struct UserMessage {
    user: String,
}

fn first_turn<'de, D: Deserializer<'de>, T: Deserialize<'de>>(input: D) -> Result<T, D::Error> {
    struct First<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for First<T> {
        type Value = T;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a nonempty sequence of chat turns")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut turns: A) -> Result<T, A::Error> {
            let first = turns
                .next_element()?
                .ok_or_else(|| A::Error::invalid_length(0, &self))?;
            while turns.next_element::<IgnoredAny>()?.is_some() {}
            Ok(first)
        }
    }

    input.deserialize_seq(First(PhantomData))
}

impl SessionSummary {
    pub fn newest_first(&self) -> Reverse<(u64, SessionId)> {
        Reverse((self.updated_at, self.id))
    }

    pub(super) fn read(files: &RecordFiles, id: SessionId) -> io::Result<Self> {
        let summary: StoredSummary = files.read(id)?;
        if summary.id != id {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无效的会话记录 {id}"),
            ));
        }
        let name = match summary.name {
            Some(name) => name,
            None => {
                let legacy: LegacyTitle = files.read(id)?;
                SessionName::temporary(&legacy.first.user)
            }
        };
        Ok(Self {
            id,
            project_id: summary.project_id,
            title: name.text,
            name_source: name.source,
            archived: summary.archived,
            updated_at: summary.updated_at,
        })
    }
}

impl From<&Session> for SessionSummary {
    fn from(session: &Session) -> Self {
        let name = session.name.clone().unwrap_or_else(|| {
            let first = session
                .turns
                .first()
                .unwrap_or_else(|| panic!("Session {} has no turns", session.id));
            SessionName::temporary(&first.user)
        });
        Self {
            id: session.id,
            project_id: session.project_id,
            title: name.text,
            name_source: name.source,
            archived: session.archived,
            updated_at: session.updated_at,
        }
    }
}
