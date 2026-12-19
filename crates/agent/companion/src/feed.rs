use crate::{Delivery, Event};
use agentelier_agent_records::now;
use serde::Serialize;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HISTORY: usize = 48;
const MAX_NEW: usize = 8;
const CONTEXT: usize = 4;
const DUPLICATE_MS: u64 = 1_200;
const STALE_MS: u64 = 45_000;
const LOCAL_STALE_MS: u64 = 300_000;
const PAUSE: Duration = Duration::from_secs(4);
const MAX_DELAY: Duration = Duration::from_secs(12);

#[derive(Serialize)]
pub struct Batch {
    previous: Vec<Event>,
    events: Vec<Event>,
}

#[derive(Serialize)]
pub struct Signal {
    pub kind: String,
    pub at_ms: u64,
}

#[derive(Default)]
pub struct Feed {
    recent: VecDeque<Event>,
    received: u64,
    pending: usize,
    local_pending: usize,
    began: Option<Instant>,
    changed: Option<Instant>,
}

impl Feed {
    pub fn receive(&mut self, events: Vec<Event>) {
        let instant = Instant::now();
        for event in events {
            if self.recent.back().is_some_and(|previous| {
                previous.kind == event.kind
                    && previous.text == event.text
                    && previous.delivery == event.delivery
                    && previous.at_ms.abs_diff(event.at_ms) <= DUPLICATE_MS
            }) {
                continue;
            }
            if self.recent.len() == HISTORY {
                self.recent.pop_front();
            }
            if event.delivery == Delivery::Local || self.local_pending != 0 {
                self.local_pending = (self.local_pending + 1).min(HISTORY);
            }
            if matches!(event.delivery, Delivery::Normal | Delivery::Urgent) {
                self.began.get_or_insert(instant);
                self.changed = Some(instant);
            }
            if self.began.is_some() {
                self.pending = (self.pending + 1).min(HISTORY);
            }
            self.recent.push_back(event);
            self.received += 1;
        }
    }

    pub fn received(&self) -> u64 {
        self.received
    }

    pub fn recent(&self, limit: usize) -> Vec<Event> {
        self.recent
            .range(self.recent.len().saturating_sub(limit)..)
            .cloned()
            .collect()
    }

    pub fn local_ready(&self) -> bool {
        self.local_pending != 0
    }

    pub fn take_local(&mut self, accepts: impl Fn(&str) -> bool) -> Option<Signal> {
        let count = std::mem::take(&mut self.local_pending);
        let timestamp = now();
        self.recent
            .iter()
            .rev()
            .take(count)
            .find(|event| {
                event.delivery == Delivery::Local
                    && accepts(&event.kind)
                    && timestamp.saturating_sub(event.at_ms) <= LOCAL_STALE_MS
            })
            .map(|event| Signal {
                kind: event.kind.clone(),
                at_ms: event.at_ms,
            })
    }

    pub fn ready(&self) -> bool {
        self.pending > 0
            && (self
                .recent
                .iter()
                .rev()
                .take(self.pending)
                .any(|event| event.delivery == Delivery::Urgent)
                || self.changed.is_some_and(|at| at.elapsed() >= PAUSE)
                || self.began.is_some_and(|at| at.elapsed() >= MAX_DELAY))
    }

    pub fn take_ready(&mut self) -> Option<Batch> {
        if !self.ready() {
            return None;
        }
        self.began = None;
        self.changed = None;
        let start = self.recent.len() - std::mem::take(&mut self.pending);
        let timestamp = now();
        // Apply the same privacy boundary to previous context as to new observations.
        let mut visible = self
            .recent
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, event)| {
                event.delivery != Delivery::Local
                    && timestamp.saturating_sub(event.at_ms) <= STALE_MS
            })
            .peekable();
        let mut events = Vec::new();
        while events.len() < MAX_NEW
            && let Some((_, event)) = visible.next_if(|(index, _)| *index >= start)
        {
            events.push(event.clone());
        }
        if !events
            .iter()
            .any(|event| matches!(event.delivery, Delivery::Normal | Delivery::Urgent))
        {
            return None;
        }
        let mut previous: Vec<_> = visible
            .take(CONTEXT)
            .map(|(_, event)| event.clone())
            .collect();
        events.reverse();
        previous.reverse();
        Some(Batch { previous, events })
    }
}
