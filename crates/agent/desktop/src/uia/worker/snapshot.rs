use super::{
    Binding, Cursor, DEFAULT_DEPTH, DEFAULT_PAGE_SIZE, Visit, Worker, check_interruption,
    events::{
        EventBatch, EventOptions, NoticeKind, PropertyFilter, RuntimeId, StructureChange,
        Subscription,
    },
    reference_unavailable,
};
use crate::uia::{Node, View};
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, ops::Range};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationCacheRequest, IUIAutomationElement,
};

mod cache;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotOptions {
    #[serde(default)]
    view: View,
    depth: Option<u32>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotPageOptions {
    cursor: Option<PageCursor>,
    limit: Option<usize>,
    #[serde(default)]
    rebuild: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PageCursor {
    snapshot: Uuid,
    generation: u64,
    index: usize,
}

#[derive(Serialize)]
pub struct SnapshotPage {
    id: Uuid,
    generation: u64,
    view: View,
    nodes: Vec<SnapshotNode>,
    next: Option<PageCursor>,
    refresh: Refresh,
}

#[derive(Clone, Serialize)]
struct SnapshotNode {
    #[serde(flatten)]
    node: Node,
    runtime_id: Option<RuntimeId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    toggle: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expanded: Option<i32>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Refresh {
    Created,
    Unchanged,
    Local { properties: usize, subtrees: usize },
    Rebuilt { reason: RebuildReason },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum RebuildReason {
    Requested,
    ScopeChanged,
    Overflow,
    UnknownRange,
    UnavailableSubtree,
    PreviousRefreshFailed,
}

pub(super) struct Snapshot {
    root: Uuid,
    view: View,
    depth: u32,
    generation: u64,
    subscription: Subscription,
    nodes: Vec<SnapshotNode>,
    needs_rebuild: bool,
}

struct Changes {
    properties: BTreeSet<usize>,
    subtrees: Vec<Range<usize>>,
}

impl Worker {
    pub(in crate::uia) fn snapshot(
        &mut self,
        root: Uuid,
        options: SnapshotOptions,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<SnapshotPage> {
        let limit = page_size(options.limit)?;
        let binding = self.resolve(root, interrupted)?;
        let request = cache::request(&self.client)?;
        let mut snapshot = Snapshot {
            root,
            view: options.view,
            depth: options.depth.unwrap_or(DEFAULT_DEPTH),
            generation: 1,
            subscription: watch(&self.client, binding.element.clone()),
            nodes: Vec::new(),
            needs_rebuild: false,
        };
        snapshot.nodes = snapshot.collect(self, binding, root, None, 0, &request, interrupted)?;
        let id = Uuid::new_v4();
        let page = snapshot.page(id, None, limit, Refresh::Created)?;
        self.snapshots.insert(id, snapshot);
        tracing::debug!(%id, "已取得 UI Automation 控件树快照");
        Ok(page)
    }

    pub(in crate::uia) fn snapshot_page(
        &mut self,
        id: Uuid,
        options: SnapshotPageOptions,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<SnapshotPage> {
        let limit = page_size(options.limit)?;
        let mut snapshot = self.snapshots.remove(&id).ok_or_else(|| {
            DesktopError::new(
                "uia_snapshot_unavailable",
                "The snapshot is unavailable in this session.",
            )
        })?;
        let result = snapshot.refresh(self, options.rebuild, interrupted).and_then(|refresh| {
            if !matches!(refresh, Refresh::Unchanged) {
                tracing::debug!(%id, generation=snapshot.generation, ?refresh, "已刷新 UI Automation 控件树快照");
            }
            snapshot.page(id, options.cursor, limit, refresh)
        });
        self.snapshots.insert(id, snapshot);
        result
    }
}

impl Snapshot {
    fn refresh(
        &mut self,
        worker: &mut Worker,
        force: bool,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Refresh> {
        let root = worker.resolve(self.root, interrupted)?;
        let batch = self.subscription.take_events();
        let scope_changed = !self.subscription.observes(&root.element);
        let rebuild = if scope_changed {
            self.subscription = watch(&worker.client, root.element.clone());
            Some(RebuildReason::ScopeChanged)
        } else if force {
            Some(RebuildReason::Requested)
        } else if self.needs_rebuild {
            Some(RebuildReason::PreviousRefreshFailed)
        } else if batch.dropped > 0 {
            Some(RebuildReason::Overflow)
        } else if batch.events.is_empty() {
            return Ok(Refresh::Unchanged);
        } else {
            None
        };
        self.needs_rebuild = true;
        check_interruption(interrupted)?;
        let request = cache::request(&worker.client)?;
        let reason = if let Some(reason) = rebuild {
            reason
        } else if let Some(changes) = self.changes(batch) {
            match self.apply(worker, &changes, &request, interrupted) {
                Ok(()) => {
                    self.needs_rebuild = false;
                    return Ok(Refresh::Local {
                        properties: changes.properties.len(),
                        subtrees: changes.subtrees.len(),
                    });
                }
                Err(_) => {
                    check_interruption(interrupted)?;
                    RebuildReason::UnavailableSubtree
                }
            }
        } else {
            RebuildReason::UnknownRange
        };
        let nodes = self.collect(worker, root, self.root, None, 0, &request, interrupted)?;
        self.nodes = nodes;
        self.generation += 1;
        self.needs_rebuild = false;
        Ok(Refresh::Rebuilt { reason })
    }

    fn changes(&self, batch: EventBatch) -> Option<Changes> {
        let mut properties = BTreeSet::new();
        let mut branch_starts = BTreeSet::new();
        for notice in batch.events {
            match notice.kind {
                NoticeKind::Property { .. } => {
                    properties.insert(self.index_for(notice.sender.as_ref()?)?);
                }
                NoticeKind::Structure { change, parent, .. }
                    if !matches!(change, StructureChange::Unknown) =>
                {
                    branch_starts.insert(self.index_for(parent.as_ref()?)?);
                }
                _ => return None,
            }
        }
        let mut subtrees: Vec<Range<usize>> = Vec::new();
        for start in branch_starts {
            if subtrees.last().is_some_and(|range| range.contains(&start)) {
                continue;
            }
            let depth = self.nodes[start].node.depth;
            let end = self.nodes[start + 1..]
                .iter()
                .position(|candidate| candidate.node.depth <= depth)
                .map_or(self.nodes.len(), |offset| start + 1 + offset);
            subtrees.push(start..end);
        }
        properties.retain(|index| !subtrees.iter().any(|range| range.contains(index)));
        Some(Changes {
            properties,
            subtrees,
        })
    }

    fn index_for(&self, runtime_id: &RuntimeId) -> Option<usize> {
        let mut matches = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.runtime_id.as_ref() == Some(runtime_id));
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    fn apply(
        &mut self,
        worker: &mut Worker,
        changes: &Changes,
        request: &IUIAutomationCacheRequest,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<()> {
        let mut properties = Vec::with_capacity(changes.properties.len());
        for &index in &changes.properties {
            let before = &self.nodes[index];
            let element = worker.resolve(before.node.id, interrupted)?.element;
            let current = cache::node(
                &element,
                request,
                before.node.id,
                before.node.parent,
                before.node.depth,
            )?;
            if before.runtime_id != current.runtime_id {
                return Err(reference_unavailable());
            }
            properties.push((index, current));
        }
        let mut subtrees = Vec::with_capacity(changes.subtrees.len());
        for branch in changes.subtrees.iter().rev() {
            let before = &self.nodes[branch.start];
            let binding = worker.resolve(before.node.id, interrupted)?;
            let replacement = self.collect(
                worker,
                binding,
                before.node.id,
                before.node.parent,
                before.node.depth,
                request,
                interrupted,
            )?;
            if replacement
                .first()
                .and_then(|node| node.runtime_id.as_ref())
                != before.runtime_id.as_ref()
            {
                return Err(reference_unavailable());
            }
            subtrees.push((branch.clone(), replacement));
        }
        check_interruption(interrupted)?;
        for (index, property) in properties {
            self.nodes[index] = property;
        }
        for (branch, replacement) in subtrees {
            drop(self.nodes.splice(branch, replacement));
        }
        if !changes.subtrees.is_empty() {
            self.generation += 1;
        }
        Ok(())
    }

    fn collect(
        &self,
        worker: &mut Worker,
        binding: Binding,
        root: Uuid,
        parent: Option<Uuid>,
        depth: usize,
        request: &IUIAutomationCacheRequest,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Vec<SnapshotNode>> {
        let mut cursor = Cursor {
            root,
            view: self.view,
            depth: self.depth - depth as u32,
            window: binding.window,
            walker: worker.walker(self.view)?,
            stack: vec![Visit {
                element: binding.element,
                reference: Some(root),
            }],
        };
        let mut nodes = Vec::new();
        while !cursor.stack.is_empty() {
            check_interruption(interrupted)?;
            let offset = cursor.stack.len() - 1;
            let parent = offset
                .checked_sub(1)
                .and_then(|index| cursor.stack[index].reference)
                .or(parent);
            let visit = &mut cursor.stack[offset];
            let id = *visit
                .reference
                .get_or_insert_with(|| worker.register(visit.element.clone(), cursor.window));
            nodes.push(cache::node(
                &visit.element,
                request,
                id,
                parent,
                depth + offset,
            )?);
            check_interruption(interrupted)?;
            cursor.advance()?;
        }
        Ok(nodes)
    }

    fn page(
        &self,
        id: Uuid,
        cursor: Option<PageCursor>,
        limit: usize,
        refresh: Refresh,
    ) -> DesktopResult<SnapshotPage> {
        let start = if let Some(cursor) = cursor {
            if cursor.snapshot != id {
                return Err(DesktopError::new(
                    "invalid_uia_cursor",
                    "The position belongs to a different snapshot.",
                ));
            }
            if cursor.generation != self.generation {
                return Err(DesktopError::new(
                    "uia_snapshot_stale",
                    format!(
                        "The snapshot is now generation {}. Request its first page again.",
                        self.generation,
                    ),
                ));
            }
            if cursor.index >= self.nodes.len() {
                return Err(DesktopError::new(
                    "invalid_uia_cursor",
                    "The position is outside the snapshot.",
                ));
            }
            cursor.index
        } else {
            0
        };
        let end = start.saturating_add(limit).min(self.nodes.len());
        Ok(SnapshotPage {
            id,
            generation: self.generation,
            view: self.view,
            nodes: self.nodes[start..end].to_vec(),
            next: (end < self.nodes.len()).then_some(PageCursor {
                snapshot: id,
                generation: self.generation,
                index: end,
            }),
            refresh,
        })
    }
}

fn watch(client: &IUIAutomation, element: IUIAutomationElement) -> Subscription {
    let mut subscription = Subscription::new(client, element);
    for events in [
        EventOptions::Structure,
        EventOptions::Property {
            properties: cache::attributes()
                .map(|property| PropertyFilter::Id(property.0))
                .collect(),
        },
    ] {
        if let Err(error) = subscription.register(events) {
            tracing::debug!(code = error.code, "UI Automation 快照仍可显式重建");
        }
    }
    subscription
}

fn page_size(limit: Option<usize>) -> DesktopResult<usize> {
    let limit = limit.unwrap_or(DEFAULT_PAGE_SIZE);
    if limit == 0 {
        Err(DesktopError::new(
            "invalid_uia_query",
            "The node limit must be positive.",
        ))
    } else {
        Ok(limit)
    }
}

#[derive(Serialize)]
pub struct Difference {
    added: Vec<Uuid>,
    removed: Vec<Uuid>,
    changed: Vec<Uuid>,
}

impl Snapshot {
    fn by_runtime(&self) -> DesktopResult<std::collections::BTreeMap<&RuntimeId, &SnapshotNode>> {
        let mut index = std::collections::BTreeMap::new();
        let invalid = || {
            DesktopError::new(
                "uia_snapshot_identity",
                "Comparing snapshots requires unique runtime IDs.",
            )
        };
        for n in &self.nodes {
            if index
                .insert(n.runtime_id.as_ref().ok_or_else(invalid)?, n)
                .is_some()
            {
                return Err(invalid());
            }
        }
        Ok(index)
    }
}

impl Worker {
    pub(in crate::uia) fn diff(&self, before: Uuid, after: Uuid) -> DesktopResult<Difference> {
        let get = |id| {
            self.snapshots
                .get(&id)
                .filter(|s| !s.needs_rebuild)
                .ok_or_else(|| {
                    DesktopError::new(
                        "uia_snapshot_unavailable",
                        "Use two complete snapshots in this session.",
                    )
                })
        };
        let a = get(before)?;
        let b = get(after)?;
        if a.root != b.root || a.view != b.view || a.depth != b.depth {
            return Err(DesktopError::new(
                "invalid_uia_query",
                "Use the same root, view and depth.",
            ));
        }
        let old = a.by_runtime()?;
        let new = b.by_runtime()?;
        let mut result = Difference {
            added: vec![],
            removed: vec![],
            changed: vec![],
        };
        let parents = |s: &Snapshot| {
            s.nodes
                .iter()
                .map(|n| (n.node.id, n.runtime_id.clone()))
                .collect::<std::collections::HashMap<_, _>>()
        };
        let previous = parents(a);
        let current = parents(b);
        for (key, n) in &new {
            if let Some(prior) = old.get(key) {
                // References are allocated per traversal. Compare parents by runtime identity instead.
                let mut comparable = prior.node.clone();
                comparable.id = n.node.id;
                comparable.parent = n.node.parent;
                if comparable != n.node
                    || prior.node.parent.and_then(|p| previous.get(&p))
                        != n.node.parent.and_then(|p| current.get(&p))
                    || prior.value != n.value
                    || prior.selected != n.selected
                    || prior.toggle != n.toggle
                    || prior.range != n.range
                    || prior.expanded != n.expanded
                {
                    result.changed.push(n.node.id);
                }
            } else {
                result.added.push(n.node.id);
            }
        }
        for (key, n) in old {
            if !new.contains_key(key) {
                result.removed.push(n.node.id);
            }
        }
        Ok(result)
    }
}
