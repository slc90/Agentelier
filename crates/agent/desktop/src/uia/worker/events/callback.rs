use super::{NoticeKind, Queue, RuntimeId, StructureChange};
use crate::uia::worker::{Direction, neighbor};
use std::{ffi::c_void, mem::ManuallyDrop, sync::Arc};
use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, SAFEARRAY},
            Ole::{
                SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetElemsize,
                SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayGetVartype,
            },
            Variant::{VARIANT, VT_I4},
        },
        UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationEventHandler,
            IUIAutomationEventHandler_Impl, IUIAutomationFocusChangedEventHandler,
            IUIAutomationFocusChangedEventHandler_Impl, IUIAutomationPropertyChangedEventHandler,
            IUIAutomationStructureChangedEventHandler,
            IUIAutomationStructureChangedEventHandler_Impl, IUIAutomationTreeWalker,
            StructureChangeType, StructureChangeType_ChildAdded as CHILD_ADDED,
            StructureChangeType_ChildRemoved as CHILD_REMOVED,
            StructureChangeType_ChildrenBulkAdded as CHILDREN_BULK_ADDED,
            StructureChangeType_ChildrenBulkRemoved as CHILDREN_BULK_REMOVED,
            StructureChangeType_ChildrenInvalidated as CHILDREN_INVALIDATED,
            StructureChangeType_ChildrenReordered as CHILDREN_REORDERED, UIA_EVENT_ID,
            UIA_PROPERTY_ID,
        },
    },
    core::{
        GUID, HRESULT, IUnknown, IUnknown_Vtbl, IUnknownImpl, Interface, Ref, Result, RuntimeName,
        implement,
    },
};

windows_core::imp::define_interface!(
    PropertyChangedEventHandler,
    PropertyChangedEventHandler_Vtbl,
    0x40cd37d4_c756_4b0c_8c6f_bddfeeb13b50
);
windows_core::imp::interface_hierarchy!(PropertyChangedEventHandler, IUnknown);
impl RuntimeName for PropertyChangedEventHandler {}

// UIA passes newValue as an [in] VARIANT. The 0.62 binding's generated callback
// would clear this caller-owned value on return, so borrow it at the ABI boundary.
#[repr(C)]
pub struct PropertyChangedEventHandler_Vtbl {
    base: IUnknown_Vtbl,
    changed: unsafe extern "system" fn(
        *mut c_void,
        Ref<'_, IUIAutomationElement>,
        UIA_PROPERTY_ID,
        ManuallyDrop<VARIANT>,
    ) -> HRESULT,
}

#[allow(non_camel_case_types)]
pub trait PropertyChangedEventHandler_Impl: IUnknownImpl {
    fn property_changed(&self, sender: Ref<IUIAutomationElement>, property: UIA_PROPERTY_ID);
}

impl PropertyChangedEventHandler_Vtbl {
    pub const fn new<Identity: PropertyChangedEventHandler_Impl, const OFFSET: isize>() -> Self {
        unsafe extern "system" fn changed<
            Identity: PropertyChangedEventHandler_Impl,
            const OFFSET: isize,
        >(
            this: *mut c_void,
            sender: Ref<'_, IUIAutomationElement>,
            property: UIA_PROPERTY_ID,
            _new_value: ManuallyDrop<VARIANT>,
        ) -> HRESULT {
            let interface = this.cast::<*const ()>();
            let handler = unsafe { &*interface.offset(OFFSET).cast::<Identity>() };
            handler.property_changed(sender, property);
            HRESULT(0)
        }
        Self {
            base: IUnknown_Vtbl::new::<Identity, OFFSET>(),
            changed: changed::<Identity, OFFSET>,
        }
    }

    pub fn matches(iid: &GUID) -> bool {
        iid == &PropertyChangedEventHandler::IID
    }
}

#[implement(
    IUIAutomationEventHandler,
    IUIAutomationFocusChangedEventHandler,
    PropertyChangedEventHandler,
    IUIAutomationStructureChangedEventHandler
)]
pub(super) struct Handler {
    queue: Arc<Queue>,
    focus_scope: Option<RuntimeId>,
}

impl Handler {
    pub(super) fn new(queue: Arc<Queue>, focus_scope: Option<RuntimeId>) -> Self {
        Self { queue, focus_scope }
    }

    pub(super) fn property_interface(self) -> Result<IUIAutomationPropertyChangedEventHandler> {
        let handler: PropertyChangedEventHandler = self.into();
        handler.cast()
    }
}

impl IUIAutomationEventHandler_Impl for Handler_Impl {
    fn HandleAutomationEvent(
        &self,
        sender: Ref<IUIAutomationElement>,
        event: UIA_EVENT_ID,
    ) -> Result<()> {
        self.queue.push(
            sender.as_ref().and_then(runtime_id),
            NoticeKind::Selection { event_id: event.0 },
        );
        Ok(())
    }
}

impl PropertyChangedEventHandler_Impl for Handler_Impl {
    fn property_changed(&self, sender: Ref<IUIAutomationElement>, property: UIA_PROPERTY_ID) {
        self.queue.push(
            sender.as_ref().and_then(runtime_id),
            NoticeKind::Property {
                property_id: property.0,
            },
        );
    }
}

impl IUIAutomationStructureChangedEventHandler_Impl for Handler_Impl {
    fn HandleStructureChangedEvent(
        &self,
        sender: Ref<IUIAutomationElement>,
        change: StructureChangeType,
        removed: *const SAFEARRAY,
    ) -> Result<()> {
        let element = sender.as_ref();
        let id = element.and_then(runtime_id);
        let (change, parent, affected) = match change {
            CHILD_ADDED => (
                StructureChange::ChildAdded,
                element.and_then(parent_id),
                id.clone(),
            ),
            CHILD_REMOVED => (StructureChange::ChildRemoved, id.clone(), array_id(removed)),
            CHILDREN_INVALIDATED => (StructureChange::ChildrenInvalidated, id.clone(), None),
            CHILDREN_BULK_ADDED => (StructureChange::ChildrenBulkAdded, id.clone(), None),
            CHILDREN_BULK_REMOVED => (StructureChange::ChildrenBulkRemoved, id.clone(), None),
            CHILDREN_REORDERED => (StructureChange::ChildrenReordered, id.clone(), None),
            _ => (StructureChange::Unknown, None, None),
        };
        self.queue.push(
            id,
            NoticeKind::Structure {
                change,
                parent,
                affected,
            },
        );
        Ok(())
    }
}

impl IUIAutomationFocusChangedEventHandler_Impl for Handler_Impl {
    fn HandleFocusChangedEvent(&self, sender: Ref<IUIAutomationElement>) -> Result<()> {
        if let (Some(element), Some(scope)) = (sender.as_ref(), &self.focus_scope)
            && let Some(id) = runtime_id(element)
            && (id == *scope || has_ancestor(element, scope))
        {
            self.queue.push(Some(id), NoticeKind::Focus);
        }
        Ok(())
    }
}

fn parent_id(element: &IUIAutomationElement) -> Option<RuntimeId> {
    let walker = raw_walker()?;
    let parent = neighbor(&walker, element, Direction::Parent).ok()??;
    runtime_id(&parent)
}

fn has_ancestor(element: &IUIAutomationElement, scope: &RuntimeId) -> bool {
    let Some(walker) = raw_walker() else {
        return false;
    };
    let mut element = element.clone();
    while let Ok(Some(parent)) = neighbor(&walker, &element, Direction::Parent) {
        if runtime_id(&parent).as_ref() == Some(scope) {
            return true;
        }
        element = parent;
    }
    false
}

fn raw_walker() -> Option<IUIAutomationTreeWalker> {
    // A callback runs in COM. Obtain a local walker instead of sharing a worker interface.
    let client: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
    unsafe { client.RawViewWalker() }.ok()
}

pub(in crate::uia::worker) fn runtime_id(element: &IUIAutomationElement) -> Option<RuntimeId> {
    let array = unsafe { element.GetRuntimeId() }.ok()?;
    unsafe { take_ids(array) }
}
// The caller transfers ownership of a SAFEARRAY returned by UI Automation.
pub(in crate::uia::worker) unsafe fn take_ids(array: *mut SAFEARRAY) -> Option<Vec<i32>> {
    let result = array_id(array);
    if !array.is_null()
        && let Err(error) = unsafe { SafeArrayDestroy(array) }
    {
        tracing::error!(%error, "释放 UI Automation 整数数组失败");
    }
    result
}

fn array_id(array: *const SAFEARRAY) -> Option<RuntimeId> {
    if array.is_null()
        || unsafe { SafeArrayGetDim(array) } != 1
        || unsafe { SafeArrayGetElemsize(array) } as usize != std::mem::size_of::<i32>()
        || unsafe { SafeArrayGetVartype(array) }.ok()? != VT_I4
    {
        return None;
    }
    let start = unsafe { SafeArrayGetLBound(array, 1) }.ok()?;
    let end = unsafe { SafeArrayGetUBound(array, 1) }.ok()?;
    (start <= end).then_some(())?;
    let mut ids = Vec::new();
    for index in start..=end {
        let mut id = 0_i32;
        unsafe { SafeArrayGetElement(array, &raw const index, (&raw mut id).cast()) }.ok()?;
        ids.push(id);
    }
    Some(ids)
}
