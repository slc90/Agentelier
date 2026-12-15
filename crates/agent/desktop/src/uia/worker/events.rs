use super::{Worker, check_interruption, provider_error};
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::Duration,
};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationEventHandler,
    IUIAutomationFocusChangedEventHandler, IUIAutomationPropertyChangedEventHandler,
    IUIAutomationStructureChangedEventHandler, TreeScope_Subtree, UIA_AutomationIdPropertyId,
    UIA_BoundingRectanglePropertyId, UIA_ClassNamePropertyId, UIA_ControlTypePropertyId,
    UIA_EVENT_ID, UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_HasKeyboardFocusPropertyId,
    UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_PROPERTY_ID,
    UIA_Selection_InvalidatedEventId, UIA_SelectionItem_ElementAddedToSelectionEventId,
    UIA_SelectionItem_ElementRemovedFromSelectionEventId, UIA_SelectionItem_ElementSelectedEventId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_ValueValuePropertyId,
};

#[allow(unsafe_code)]
mod callback;
pub(super) use callback::{runtime_id, take_ids};

const EVENT_CAPACITY: usize = 128;
static EVENT_REGISTRATION: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EventOptions {
    Structure,
    Property { properties: Vec<PropertyFilter> },
    Focus,
    Selection,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
pub enum PropertyFilter {
    Named(EventProperty),
    Id(i32),
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventProperty {
    Name,
    AutomationId,
    ClassName,
    ControlType,
    Enabled,
    Offscreen,
    Focused,
    Bounds,
    Value,
    Selected,
    ExpandState,
    Toggle,
    Range,
}

impl From<PropertyFilter> for UIA_PROPERTY_ID {
    fn from(filter: PropertyFilter) -> Self {
        match filter {
            PropertyFilter::Named(property) => match property {
                EventProperty::Name => UIA_NamePropertyId,
                EventProperty::AutomationId => UIA_AutomationIdPropertyId,
                EventProperty::ClassName => UIA_ClassNamePropertyId,
                EventProperty::ControlType => UIA_ControlTypePropertyId,
                EventProperty::Enabled => UIA_IsEnabledPropertyId,
                EventProperty::Offscreen => UIA_IsOffscreenPropertyId,
                EventProperty::Focused => UIA_HasKeyboardFocusPropertyId,
                EventProperty::Bounds => UIA_BoundingRectanglePropertyId,
                EventProperty::Value => UIA_ValueValuePropertyId,
                EventProperty::Selected => UIA_SelectionItemIsSelectedPropertyId,
                EventProperty::Toggle => {
                    windows::Win32::UI::Accessibility::UIA_ToggleToggleStatePropertyId
                }
                EventProperty::Range => {
                    windows::Win32::UI::Accessibility::UIA_RangeValueValuePropertyId
                }
                EventProperty::ExpandState => UIA_ExpandCollapseExpandCollapseStatePropertyId,
            },
            PropertyFilter::Id(id) => Self(id),
        }
    }
}

#[derive(Serialize)]
pub struct SubscriptionId {
    id: Uuid,
}

#[derive(Default, Serialize)]
pub struct EventBatch {
    pub(super) events: VecDeque<Notice>,
    pub(super) dropped: u64,
}

pub(super) type RuntimeId = Vec<i32>;

#[derive(Serialize)]
pub(super) struct Notice {
    pub(super) sender: Option<RuntimeId>,
    #[serde(flatten)]
    pub(super) kind: NoticeKind,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum NoticeKind {
    Structure {
        change: StructureChange,
        parent: Option<RuntimeId>,
        affected: Option<RuntimeId>,
    },
    Property {
        property_id: i32,
    },
    Focus,
    Selection {
        event_id: i32,
    },
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StructureChange {
    ChildAdded,
    ChildRemoved,
    ChildrenInvalidated,
    ChildrenBulkAdded,
    ChildrenBulkRemoved,
    ChildrenReordered,
    Unknown,
}

#[derive(Default)]
struct Queue {
    batch: Mutex<EventBatch>,
    ready: Condvar,
}

impl Queue {
    fn push(&self, sender: Option<RuntimeId>, kind: NoticeKind) {
        let mut batch = self.batch.lock().unwrap_or_else(PoisonError::into_inner);
        if batch.events.len() == EVENT_CAPACITY {
            drop(batch.events.pop_front());
            batch.dropped = batch.dropped.saturating_add(1);
        }
        batch.events.push_back(Notice { sender, kind });
        self.ready.notify_one();
    }

    fn take(&self) -> EventBatch {
        std::mem::take(&mut *self.batch.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn wait_for_notice(&self, timeout: Duration) -> bool {
        let batch = self.batch.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut batch, _) = self
            .ready
            .wait_timeout_while(batch, timeout, |batch| batch.events.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        let notified = !batch.events.is_empty();
        if notified {
            batch.events.clear();
            batch.dropped = 0;
        }
        notified
    }
}

pub(super) struct Subscription {
    id: Uuid,
    client: IUIAutomation,
    root: IUIAutomationElement,
    queue: Arc<Queue>,
    registrations: Vec<Registration>,
}

enum Registration {
    Structure(IUIAutomationStructureChangedEventHandler),
    Property(IUIAutomationPropertyChangedEventHandler),
    Focus(IUIAutomationFocusChangedEventHandler),
    Selection(UIA_EVENT_ID, IUIAutomationEventHandler),
}

impl Worker {
    pub(in crate::uia) fn subscribe(
        &mut self,
        root: Uuid,
        options: EventOptions,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<SubscriptionId> {
        let target = self.resolve(root, interrupted)?;
        let mut subscription = Subscription::new(&self.client, target.element);
        check_interruption(interrupted)?;
        subscription.register(options)?;
        check_interruption(interrupted)?;
        let id = subscription.id;
        self.subscriptions.insert(id, subscription);
        tracing::debug!(%id, "已登记 UI Automation 事件订阅");
        Ok(SubscriptionId { id })
    }

    pub(in crate::uia) fn events(&self, id: Uuid) -> DesktopResult<EventBatch> {
        let subscription = self
            .subscriptions
            .get(&id)
            .ok_or_else(subscription_unavailable)?;
        Ok(subscription.take_events())
    }

    pub(in crate::uia) fn unsubscribe(&mut self, id: Uuid) -> DesktopResult<()> {
        let subscription = self
            .subscriptions
            .get_mut(&id)
            .ok_or_else(subscription_unavailable)?;
        while let Some(registration) = subscription.registrations.last() {
            subscription.remove(registration).map_err(provider_error)?;
            drop(subscription.registrations.pop());
        }
        drop(self.subscriptions.remove(&id));
        tracing::debug!(%id, "已注销 UI Automation 事件订阅");
        Ok(())
    }
}

impl Subscription {
    pub(super) fn new(client: &IUIAutomation, root: IUIAutomationElement) -> Self {
        Self {
            id: Uuid::new_v4(),
            client: client.clone(),
            root,
            queue: Arc::default(),
            registrations: Vec::new(),
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn register(&mut self, options: EventOptions) -> DesktopResult<()> {
        let focus_scope = if matches!(options, EventOptions::Focus) {
            Some(callback::runtime_id(&self.root).ok_or_else(|| {
                DesktopError::new(
                    "uia_provider_error",
                    "The focus scope has no runtime identifier.",
                )
            })?)
        } else {
            None
        };
        let handler = callback::Handler::new(Arc::clone(&self.queue), focus_scope);
        let _registration = EVENT_REGISTRATION
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match options {
            EventOptions::Structure => {
                let handler: IUIAutomationStructureChangedEventHandler = handler.into();
                unsafe {
                    self.client.AddStructureChangedEventHandler(
                        &self.root,
                        TreeScope_Subtree,
                        None,
                        &handler,
                    )
                }
                .map_err(provider_error)?;
                self.registrations.push(Registration::Structure(handler));
            }
            EventOptions::Property { properties } => {
                let mut properties = properties
                    .into_iter()
                    .map(UIA_PROPERTY_ID::from)
                    .collect::<Vec<_>>();
                properties.sort_unstable_by_key(|id| id.0);
                properties.dedup();
                if properties.is_empty() || properties.iter().any(|id| id.0 <= 0) {
                    return Err(DesktopError::new(
                        "invalid_uia_query",
                        "Supply valid property IDs to watch.",
                    ));
                }
                let handler = handler.property_interface().map_err(provider_error)?;
                unsafe {
                    self.client.AddPropertyChangedEventHandlerNativeArray(
                        &self.root,
                        TreeScope_Subtree,
                        None,
                        &handler,
                        &properties,
                    )
                }
                .map_err(provider_error)?;
                self.registrations.push(Registration::Property(handler));
            }
            EventOptions::Focus => {
                let handler: IUIAutomationFocusChangedEventHandler = handler.into();
                unsafe { self.client.AddFocusChangedEventHandler(None, &handler) }
                    .map_err(provider_error)?;
                self.registrations.push(Registration::Focus(handler));
            }
            EventOptions::Selection => {
                let handler: IUIAutomationEventHandler = handler.into();
                for id in [
                    UIA_SelectionItem_ElementAddedToSelectionEventId,
                    UIA_SelectionItem_ElementRemovedFromSelectionEventId,
                    UIA_SelectionItem_ElementSelectedEventId,
                    UIA_Selection_InvalidatedEventId,
                ] {
                    unsafe {
                        self.client.AddAutomationEventHandler(
                            id,
                            &self.root,
                            TreeScope_Subtree,
                            None,
                            &handler,
                        )
                    }
                    .map_err(provider_error)?;
                    self.registrations
                        .push(Registration::Selection(id, handler.clone()));
                }
            }
        }
        Ok(())
    }

    pub(super) fn wait_for_notice(&self, timeout: Duration) -> bool {
        self.queue.wait_for_notice(timeout)
    }

    pub(super) fn take_events(&self) -> EventBatch {
        self.queue.take()
    }

    pub(super) fn observes(&self, element: &IUIAutomationElement) -> bool {
        use windows::core::Interface;
        self.root.as_raw() == element.as_raw()
    }

    #[allow(unsafe_code)]
    fn remove(&self, registration: &Registration) -> windows::core::Result<()> {
        let _registration = EVENT_REGISTRATION
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        unsafe {
            match registration {
                Registration::Structure(handler) => self
                    .client
                    .RemoveStructureChangedEventHandler(&self.root, handler),
                Registration::Property(handler) => self
                    .client
                    .RemovePropertyChangedEventHandler(&self.root, handler),
                Registration::Focus(handler) => self.client.RemoveFocusChangedEventHandler(handler),
                Registration::Selection(id, handler) => self
                    .client
                    .RemoveAutomationEventHandler(*id, &self.root, handler),
            }
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let had_handlers = !self.registrations.is_empty();
        while let Some(registration) = self.registrations.pop() {
            if let Err(error) = self.remove(&registration) {
                tracing::error!(subscription = %self.id, %error, "释放 UI Automation 事件订阅失败");
            }
        }
        if had_handlers {
            tracing::debug!(subscription = %self.id, "UI Automation 工作线程已清理订阅");
        }
    }
}

fn subscription_unavailable() -> DesktopError {
    DesktopError::new(
        "uia_subscription_unavailable",
        "The UI Automation subscription is unavailable in this session.",
    )
}
