use crate::{
    projection::EntryKey,
    transcript::{TRANSCRIPT_PADDING, TRANSCRIPT_ROW_GAP},
};
use agentelier_bridge_connection::MessageId;
use agentelier_ui_chat_session::ReadingPosition;
use bevy::prelude::*;
use std::{collections::HashMap, ops::Range};

const ESTIMATED_ROW_HEIGHT: f32 = 108.0;
const INITIAL_VIEWPORT_HEIGHT: f32 = 900.0;
const BUFFER_IN_VIEWPORTS: f32 = 0.6;

#[derive(Default)]
pub(super) struct RowWindow {
    rows: Vec<Row>,
    anchors: HashMap<(MessageId, Option<usize>), usize>,
    mounted: Range<usize>,
    viewport: f32,
    pub dirty: bool,
}

struct Row {
    key: EntryKey,
    start: f32,
    height: f32,
}

impl EntryKey {
    fn anchor(self) -> (MessageId, Option<usize>) {
        match self {
            Self::Question(_, id)
            | Self::User(_, id)
            | Self::Notice(_, id, _)
            | Self::Preparing(_, id) => (id, None),
            Self::Assistant(_, source) => (source.response, source.output_index),
            // A status notice already uses the turn's unindexed reading anchor.
            Self::Tool(_, turn) => (turn, Some(0)),
            Self::Compaction(target) => (target.id, None),
        }
    }
}

impl RowWindow {
    pub fn rebuild(&mut self, keys: impl Iterator<Item = EntryKey>) {
        let measured: HashMap<_, _> = self.rows.iter().map(|row| (row.key, row.height)).collect();
        self.rows = keys
            .map(|key| Row {
                key,
                start: 0.,
                height: measured.get(&key).copied().unwrap_or(ESTIMATED_ROW_HEIGHT),
            })
            .collect();
        self.anchors.clear();
        for (index, row) in self.rows.iter().enumerate() {
            self.anchors.entry(row.key.anchor()).or_insert(index);
        }
        self.reflow();
    }

    fn reflow(&mut self) {
        let mut start = TRANSCRIPT_PADDING;
        for row in &mut self.rows {
            row.start = start;
            start += row.height + TRANSCRIPT_ROW_GAP;
        }
    }

    fn end(&self) -> f32 {
        self.rows
            .last()
            .map_or(TRANSCRIPT_PADDING, |row| row.start + row.height)
    }

    fn index(&self, offset: f32) -> usize {
        self.rows
            .partition_point(|row| row.start <= offset)
            .saturating_sub(1)
    }

    pub fn capture(&self, offset: f32) -> ReadingPosition {
        let Some(row) = self.rows.get(self.index(offset)) else {
            return ReadingPosition::Bottom;
        };
        let (message, output_index) = row.key.anchor();
        ReadingPosition::Message {
            message,
            output_index,
            within: offset - row.start,
            offset,
        }
    }

    pub fn offset(&self, target: ReadingPosition, maximum: f32) -> f32 {
        match target {
            ReadingPosition::Bottom => maximum,
            ReadingPosition::WorkLog(turn) => {
                const BELOW_CURTAIN: f32 = 0.68;
                self.anchors
                    .get(&(turn, Some(0)))
                    .map_or(maximum, |&i| {
                        self.rows[i].start - self.viewport * BELOW_CURTAIN
                    })
                    .clamp(0., maximum)
            }
            ReadingPosition::Message {
                message,
                output_index,
                within,
                offset,
            } => self
                .anchors
                .get(&(message, output_index))
                .map_or(offset, |&i| self.rows[i].start + within)
                .clamp(0., maximum),
        }
    }

    fn range(&self, target: ReadingPosition) -> Range<usize> {
        if self.rows.is_empty() {
            return 0..0;
        }
        let height = if self.viewport > 0. {
            self.viewport
        } else {
            INITIAL_VIEWPORT_HEIGHT
        };
        let top = self.offset(target, (self.end() + TRANSCRIPT_PADDING - height).max(0.));
        let buffer = height * BUFFER_IN_VIEWPORTS;
        self.index(top - buffer)..self.index(top + height + buffer) + 1
    }

    pub fn mount(&mut self, target: ReadingPosition) -> (Range<usize>, UiRect) {
        let range = self.range(target);
        let mut padding = UiRect::default();
        if !range.is_empty() {
            let first = &self.rows[range.start];
            let last = &self.rows[range.end - 1];
            padding.top = px(first.start - TRANSCRIPT_PADDING);
            padding.bottom = px((self.end() - (last.start + last.height)).max(0.));
        }

        self.dirty = false;
        self.mounted = range.clone();
        (range, padding)
    }

    pub fn measure(&mut self, viewport: f32, heights: impl Iterator<Item = f32>) {
        self.viewport = viewport;
        let mut changed = false;
        for (row, height) in self.rows[self.mounted.clone()].iter_mut().zip(heights) {
            if row.height != height && height > 0. {
                row.height = height;
                changed = true;
            }
        }
        if changed {
            self.reflow();
        }
    }

    pub fn refresh(&mut self, target: ReadingPosition) -> bool {
        self.dirty = self.range(target) != self.mounted;
        self.dirty
    }
}
