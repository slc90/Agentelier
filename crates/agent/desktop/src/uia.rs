use crate::{Bounds, DesktopError, DesktopResult, WindowIdentity};
use serde::{Deserialize, Serialize};
use std::{
    sync::mpsc::{self, SyncSender},
    thread::{self, JoinHandle},
    time::Instant,
};
use uuid::Uuid;

mod worker;
use worker::Worker;
pub use worker::controls::{ControlAction, QueryOptions, Target};
use worker::controls::{ControlData, QueryPage};
pub use worker::events::EventOptions;
use worker::events::{EventBatch, SubscriptionId};
pub use worker::list::ListAction;
use worker::list::ListData;
use worker::snapshot::SnapshotPage;
pub use worker::snapshot::{SnapshotOptions, SnapshotPageOptions};
pub use worker::table::TableAction;
use worker::table::TableData;
pub use worker::text::{TextAction, ValueAction};
use worker::text::{TextData, ValueData};
use worker::wait::WaitData;
pub use worker::wait::WaitOptions;
pub use worker::window::WindowAction;
use worker::window::WindowData;

type Request = Box<dyn FnOnce(&mut Worker) + Send>;

pub struct Automation {
    sender: Option<SyncSender<Request>>,
    worker: Option<JoinHandle<()>>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Raw,
    #[default]
    Control,
    Content,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeOptions {
    view: Option<View>,
    depth: Option<u32>,
    limit: Option<usize>,
    cursor: Option<Uuid>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindQuery {
    name: Option<String>,
    name_contains: Option<String>,
    automation_id: Option<String>,
    control_type: Option<ControlType>,
    class_name: Option<String>,
    #[serde(default)]
    view: View,
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum ControlType {
    Id(i32),
    Name(String),
}

#[derive(Serialize)]
pub struct ElementRef {
    #[serde(rename = "ref")]
    id: Uuid,
}

#[derive(Clone, Serialize, PartialEq)]
pub struct Node {
    #[serde(rename = "ref")]
    id: Uuid,
    parent: Option<Uuid>,
    depth: usize,
    name: String,
    automation_id: String,
    class_name: String,
    control_type: String,
    control_type_id: i32,
    control_type_name: Option<&'static str>,
    process_id: i32,
    enabled: bool,
    pub offscreen: bool,
    focused: bool,
    focusable: bool,
    password: bool,
    help_text: String,
    accelerator_key: String,
    access_key: String,
    pub bounds: Bounds,
    patterns: Vec<&'static str>,
}

#[derive(Serialize)]
pub struct TreePage {
    nodes: Vec<Node>,
    next: Option<Uuid>,
    view: View,
}

impl Automation {
    pub fn start(session: Uuid) -> DesktopResult<Self> {
        let (sender, receiver) = mpsc::sync_channel::<Request>(0);
        let (ready, started) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("agentelier-uia".into())
            .spawn(move || {
                // Match screen captures and native pointer input on scaled monitors.
                crate::window::physical_pixels(|| {
                    let mut automation = match Worker::open() {
                        Ok(automation) => automation,
                        Err(error) => {
                            drop(ready.send(Err(error)));
                            return;
                        }
                    };
                    tracing::debug!(%session, "UI Automation 工作线程已启动");
                    drop(ready.send(Ok(())));
                    for request in receiver {
                        request(&mut automation);
                    }
                    drop(automation);
                    tracing::debug!(%session, "UI Automation 工作线程已释放会话资源");
                })
            })
            .map_err(|error| unavailable(error.to_string()))?;
        match started
            .recv()
            .unwrap_or_else(|_| panic!("UI Automation worker did not report startup"))
        {
            Ok(()) => Ok(Self {
                sender: Some(sender),
                worker: Some(worker),
            }),
            Err(error) => {
                worker
                    .join()
                    .unwrap_or_else(|_| panic!("UI Automation worker panicked during startup"));
                Err(error)
            }
        }
    }

    fn call<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Worker) -> DesktopResult<T> + Send + 'static,
    ) -> DesktopResult<T> {
        let (result, response) = mpsc::sync_channel(1);
        self.sender
            .as_ref()
            .unwrap_or_else(|| panic!("UI Automation client is closed"))
            .send(Box::new(move |worker| drop(result.send(work(worker)))))
            .unwrap_or_else(|_| panic!("UI Automation worker disconnected"));
        response
            .recv()
            .unwrap_or_else(|_| panic!("UI Automation worker did not answer"))
    }

    pub fn control(
        &self,
        reference: Uuid,
        action: ControlAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<ControlData> {
        self.call(move |worker| worker.control(reference, action, &interrupted))
    }

    pub fn target(
        &self,
        target: Target,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<Node> {
        self.call(move |worker| worker.target(target, &interrupted))
    }

    pub fn query(
        &self,
        root: Uuid,
        options: QueryOptions,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<QueryPage> {
        self.call(move |worker| worker.query(root, options, &interrupted))
    }

    pub fn batch(
        &self,
        ids: Vec<Uuid>,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<Vec<Node>> {
        self.call(move |worker| {
            ids.into_iter()
                .map(|id| worker.properties(id, &interrupted))
                .collect()
        })
    }

    pub fn clickable(
        &self,
        id: Uuid,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<(i32, i32)> {
        self.call(move |worker| worker.clickable(id, &interrupted))
    }

    pub fn desktop_root(&self) -> DesktopResult<ElementRef> {
        self.call(|worker| worker.root(None))
    }

    pub fn window_root(&self, window: WindowIdentity) -> DesktopResult<ElementRef> {
        self.call(move |worker| worker.root(Some(window)))
    }

    pub fn tree(
        &self,
        root: Uuid,
        options: TreeOptions,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<TreePage> {
        self.call(move |worker| worker.tree(root, options, interrupted))
    }

    pub fn find(
        &self,
        scope: Uuid,
        query: FindQuery,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<Node> {
        self.call(move |worker| worker.find(scope, query, &interrupted))
    }

    pub fn properties(
        &self,
        reference: Uuid,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<Node> {
        self.call(move |worker| worker.properties(reference, &interrupted))
    }

    pub fn list(
        &self,
        reference: Uuid,
        action: ListAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<ListData> {
        self.call(move |worker| worker.list(reference, action, &interrupted))
    }

    pub fn value(
        &self,
        reference: Uuid,
        action: ValueAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<ValueData> {
        self.call(move |worker| worker.value(reference, action, &interrupted))
    }

    pub fn text(
        &self,
        reference: Uuid,
        action: TextAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<TextData> {
        self.call(move |worker| worker.text(reference, action, &interrupted))
    }

    pub fn table(
        &self,
        reference: Uuid,
        action: TableAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<TableData> {
        self.call(move |worker| worker.table(reference, action, &interrupted))
    }

    pub fn window(
        &self,
        reference: Uuid,
        action: WindowAction,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<WindowData> {
        self.call(move |worker| worker.window(reference, action, &interrupted))
    }

    pub fn subscribe(
        &self,
        root: Uuid,
        options: EventOptions,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<SubscriptionId> {
        self.call(move |worker| worker.subscribe(root, options, &interrupted))
    }

    pub fn events(&self, subscription: Uuid) -> DesktopResult<EventBatch> {
        self.call(move |worker| worker.events(subscription))
    }

    pub fn unsubscribe(&self, subscription: Uuid) -> DesktopResult<()> {
        self.call(move |worker| worker.unsubscribe(subscription))
    }

    pub fn wait(
        &self,
        scope: Uuid,
        options: WaitOptions,
        deadline: Instant,
        attempts: Option<usize>,
        cancelled: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<WaitData> {
        self.call(move |worker| worker.wait(scope, options, deadline, attempts, &cancelled))
    }

    pub fn snapshot(
        &self,
        root: Uuid,
        options: SnapshotOptions,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<SnapshotPage> {
        self.call(move |worker| worker.snapshot(root, options, &interrupted))
    }

    pub fn diff(&self, before: Uuid, after: Uuid) -> DesktopResult<worker::snapshot::Difference> {
        self.call(move |worker| worker.diff(before, after))
    }

    pub fn snapshot_page(
        &self,
        id: Uuid,
        options: SnapshotPageOptions,
        interrupted: impl Fn() -> bool + Send + 'static,
    ) -> DesktopResult<SnapshotPage> {
        self.call(move |worker| worker.snapshot_page(id, options, &interrupted))
    }
}

impl Drop for Automation {
    fn drop(&mut self) {
        drop(self.sender.take());
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .unwrap_or_else(|_| panic!("UI Automation worker panicked during shutdown"));
        }
    }
}

fn unavailable(message: impl Into<String>) -> DesktopError {
    DesktopError::new("uia_unavailable", message)
}
