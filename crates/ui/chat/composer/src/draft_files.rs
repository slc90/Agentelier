use agentelier_bridge_connection::FileReference;
use bevy::prelude::*;
use std::ops::Range;

#[derive(Default, Resource)]
pub(crate) struct DraftFiles(pub(crate) Vec<FileReference>);

impl DraftFiles {
    pub(super) fn replace(&mut self, range: Range<usize>, inserted: usize) {
        self.0.retain_mut(|reference| {
            if reference.range.end <= range.start {
                true
            } else if reference.range.start >= range.end {
                let removed = range.len();
                reference.range.start = reference.range.start - removed + inserted;
                reference.range.end = reference.range.end - removed + inserted;
                true
            } else {
                false
            }
        });
    }
}
