use super::{ElementRef, FindQuery, Node, TreeOptions, TreePage, View, unavailable};
use crate::{Bounds, DesktopError, DesktopResult, WindowIdentity};
use std::{collections::HashMap, ptr};
use uuid::Uuid;
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{
            self as uia, CUIAutomation8, IUIAutomation, IUIAutomationElement,
            IUIAutomationTreeWalker, UIA_E_ELEMENTNOTAVAILABLE,
        },
    },
    core::{Error, Interface},
};

pub(super) mod controls;
pub(super) mod events;
pub(super) mod list;
mod search;
pub(super) mod snapshot;
pub(super) mod table;
pub(super) mod text;
pub(super) mod wait;
pub(super) mod window;
use search::control_type_name;

const DEFAULT_DEPTH: u32 = 2;
const DEFAULT_PAGE_SIZE: usize = 24;
const NODE_PATTERNS: [(&str, uia::UIA_PATTERN_ID, uia::UIA_PROPERTY_ID); 18] = [
    (
        "Toggle",
        uia::UIA_TogglePatternId,
        uia::UIA_IsTogglePatternAvailablePropertyId,
    ),
    (
        "RangeValue",
        uia::UIA_RangeValuePatternId,
        uia::UIA_IsRangeValuePatternAvailablePropertyId,
    ),
    (
        "MultipleView",
        uia::UIA_MultipleViewPatternId,
        uia::UIA_IsMultipleViewPatternAvailablePropertyId,
    ),
    (
        "LegacyIAccessible",
        uia::UIA_LegacyIAccessiblePatternId,
        uia::UIA_IsLegacyIAccessiblePatternAvailablePropertyId,
    ),
    (
        "Invoke",
        uia::UIA_InvokePatternId,
        uia::UIA_IsInvokePatternAvailablePropertyId,
    ),
    (
        "Value",
        uia::UIA_ValuePatternId,
        uia::UIA_IsValuePatternAvailablePropertyId,
    ),
    (
        "Selection",
        uia::UIA_SelectionPatternId,
        uia::UIA_IsSelectionPatternAvailablePropertyId,
    ),
    (
        "SelectionItem",
        uia::UIA_SelectionItemPatternId,
        uia::UIA_IsSelectionItemPatternAvailablePropertyId,
    ),
    (
        "ExpandCollapse",
        uia::UIA_ExpandCollapsePatternId,
        uia::UIA_IsExpandCollapsePatternAvailablePropertyId,
    ),
    (
        "Scroll",
        uia::UIA_ScrollPatternId,
        uia::UIA_IsScrollPatternAvailablePropertyId,
    ),
    (
        "ScrollItem",
        uia::UIA_ScrollItemPatternId,
        uia::UIA_IsScrollItemPatternAvailablePropertyId,
    ),
    (
        "ItemContainer",
        uia::UIA_ItemContainerPatternId,
        uia::UIA_IsItemContainerPatternAvailablePropertyId,
    ),
    (
        "VirtualizedItem",
        uia::UIA_VirtualizedItemPatternId,
        uia::UIA_IsVirtualizedItemPatternAvailablePropertyId,
    ),
    (
        "Text",
        uia::UIA_TextPatternId,
        uia::UIA_IsTextPatternAvailablePropertyId,
    ),
    (
        "Grid",
        uia::UIA_GridPatternId,
        uia::UIA_IsGridPatternAvailablePropertyId,
    ),
    (
        "Table",
        uia::UIA_TablePatternId,
        uia::UIA_IsTablePatternAvailablePropertyId,
    ),
    (
        "Window",
        uia::UIA_WindowPatternId,
        uia::UIA_IsWindowPatternAvailablePropertyId,
    ),
    (
        "Transform",
        uia::UIA_TransformPatternId,
        uia::UIA_IsTransformPatternAvailablePropertyId,
    ),
];

pub(super) struct Worker {
    subscriptions: HashMap<Uuid, events::Subscription>,
    snapshots: HashMap<Uuid, snapshot::Snapshot>,
    client: IUIAutomation,
    elements: HashMap<Uuid, Binding>,
    cursors: HashMap<Uuid, Cursor>,
    ranges: HashMap<Uuid, text::BoundRange>,
    _apartment: Apartment,
}

#[derive(Clone)]
struct Binding {
    element: IUIAutomationElement,
    window: Option<WindowIdentity>,
    locator: Option<Locator>,
}

#[derive(Clone)]
struct Locator {
    scope: Uuid,
    query: LocatorQuery,
}

#[derive(Clone)]
enum LocatorQuery {
    Tree(FindQuery),
    ItemName(String),
}

struct Cursor {
    root: Uuid,
    view: View,
    depth: u32,
    window: Option<WindowIdentity>,
    walker: IUIAutomationTreeWalker,
    stack: Vec<Visit>,
}

struct Visit {
    element: IUIAutomationElement,
    reference: Option<Uuid>,
}

struct Apartment;

impl Drop for Apartment {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

impl Worker {
    #[allow(unsafe_code)]
    pub(super) fn open() -> DesktopResult<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok() }
            .map_err(|error| unavailable(error.to_string()))?;
        let apartment = Apartment;
        let client: uia::IUIAutomation2 =
            unsafe { CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| unavailable(error.to_string()))?;
        // Pattern calls otherwise request keyboard focus even for background controls.
        unsafe { client.SetAutoSetFocus(false) }.map_err(|error| {
            unavailable(format!(
                "Cannot disable automatic UI Automation focus: {error}"
            ))
        })?;
        Ok(Self {
            subscriptions: HashMap::new(),
            snapshots: HashMap::new(),
            client: client.into(),
            elements: HashMap::new(),
            cursors: HashMap::new(),
            ranges: HashMap::new(),
            _apartment: apartment,
        })
    }

    #[allow(unsafe_code)]
    pub(super) fn root(&mut self, window: Option<WindowIdentity>) -> DesktopResult<ElementRef> {
        let element = unsafe {
            match window {
                Some(window) => self.client.ElementFromHandle(window.current()?),
                None => self.client.GetRootElement(),
            }
        }
        .map_err(provider_error)?;
        Ok(ElementRef {
            id: self.register(element, window),
        })
    }

    pub(super) fn tree(
        &mut self,
        root: Uuid,
        options: TreeOptions,
        interrupted: impl Fn() -> bool,
    ) -> DesktopResult<TreePage> {
        let limit = options.limit.unwrap_or(DEFAULT_PAGE_SIZE);
        if limit == 0 {
            return Err(DesktopError::new(
                "invalid_uia_query",
                "The node limit must be positive.",
            ));
        }
        let binding = self.resolve(root, &interrupted)?;
        let mut cursor = if let Some(token) = options.cursor {
            let existing = self.cursors.get(&token).ok_or_else(invalid_cursor)?;
            if existing.root != root
                || options.view.is_some_and(|view| existing.view != view)
                || options.depth.is_some_and(|depth| existing.depth != depth)
            {
                return Err(invalid_cursor());
            }
            self.cursors
                .remove(&token)
                .unwrap_or_else(|| panic!("UI Automation traversal cursor disappeared"))
        } else {
            let view = options.view.unwrap_or_default();
            Cursor {
                root,
                view,
                depth: options.depth.unwrap_or(DEFAULT_DEPTH),
                window: binding.window,
                walker: self.walker(view)?,
                stack: vec![Visit {
                    element: binding.element,
                    reference: Some(root),
                }],
            }
        };
        let mut nodes = Vec::new();
        while !cursor.stack.is_empty() && nodes.len() < limit {
            check_interruption(&interrupted)?;
            let depth = cursor.stack.len() - 1;
            let parent = depth
                .checked_sub(1)
                .and_then(|index| cursor.stack[index].reference);
            let visit = &mut cursor.stack[depth];
            let id = *visit
                .reference
                .get_or_insert_with(|| self.register(visit.element.clone(), cursor.window));
            nodes.push(read_node(&visit.element, id, parent, depth)?);
            cursor.advance()?;
        }
        let view = cursor.view;
        let next = (!cursor.stack.is_empty()).then(|| {
            let token = Uuid::new_v4();
            self.cursors.insert(token, cursor);
            token
        });
        Ok(TreePage { nodes, next, view })
    }

    fn register(&mut self, element: IUIAutomationElement, window: Option<WindowIdentity>) -> Uuid {
        let id = Uuid::new_v4();
        self.elements.insert(
            id,
            Binding {
                element,
                window,
                locator: None,
            },
        );
        id
    }

    #[allow(unsafe_code)]
    fn resolve(
        &mut self,
        reference: Uuid,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Binding> {
        check_interruption(interrupted)?;
        let mut binding = self.bound(reference)?;
        if let Err(error) = unsafe { binding.element.CurrentProcessId() } {
            if error.code().0 as u32 != UIA_E_ELEMENTNOTAVAILABLE {
                return Err(provider_error(error));
            }
            let locator = binding.locator.as_ref().ok_or_else(reference_unavailable)?;
            let window = binding.window.ok_or_else(reference_unavailable)?;
            let scope = self.resolve(locator.scope, interrupted)?;
            let element = match &locator.query {
                LocatorQuery::Tree(query) => self
                    .locate(&scope, query, Some(window), interrupted)?
                    .map(|matched| matched.element),
                LocatorQuery::ItemName(name) => {
                    if scope.window != Some(window) {
                        return Err(reference_unavailable());
                    }
                    list::lookup_item(&scope, name, interrupted)?
                }
            };
            binding.element = element.ok_or_else(reference_unavailable)?;
            self.elements.insert(reference, binding.clone());
            tracing::debug!(%reference, "UI Automation 已在原范围内重新绑定失效引用");
        }
        Ok(binding)
    }

    fn bound(&self, reference: Uuid) -> DesktopResult<Binding> {
        let binding = self
            .elements
            .get(&reference)
            .ok_or_else(reference_unavailable)?;
        if let Some(window) = binding.window {
            window.current()?;
        }
        Ok(binding.clone())
    }

    pub(super) fn properties(
        &mut self,
        reference: Uuid,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Node> {
        let binding = self.resolve(reference, interrupted)?;
        read_node(&binding.element, reference, None, 0)
    }

    #[allow(unsafe_code)]
    fn walker(&self, view: View) -> DesktopResult<IUIAutomationTreeWalker> {
        unsafe {
            match view {
                View::Raw => self.client.RawViewWalker(),
                View::Control => self.client.ControlViewWalker(),
                View::Content => self.client.ContentViewWalker(),
            }
        }
        .map_err(provider_error)
    }
}

impl Cursor {
    fn advance(&mut self) -> DesktopResult<()> {
        let depth = self.stack.len() - 1;
        if depth < self.depth as usize
            && let Some(element) =
                neighbor(&self.walker, &self.stack[depth].element, Direction::Child)?
        {
            self.stack.push(Visit {
                element,
                reference: None,
            });
            return Ok(());
        }
        while self.stack.len() > 1 {
            let entry = self
                .stack
                .pop()
                .unwrap_or_else(|| panic!("Missing UI Automation traversal entry"));
            if let Some(element) = neighbor(&self.walker, &entry.element, Direction::Sibling)? {
                self.stack.push(Visit {
                    element,
                    reference: None,
                });
                return Ok(());
            }
        }
        self.stack.clear();
        Ok(())
    }
}

enum Direction {
    Child,
    Sibling,
    Parent,
    Previous,
    LastChild,
}

#[allow(unsafe_code)]
fn neighbor(
    walker: &IUIAutomationTreeWalker,
    from: &IUIAutomationElement,
    direction: Direction,
) -> DesktopResult<Option<IUIAutomationElement>> {
    let mut raw = ptr::null_mut();
    let methods = walker.vtable();
    let find = match direction {
        Direction::Child => methods.GetFirstChildElement,
        Direction::Sibling => methods.GetNextSiblingElement,
        Direction::Previous => methods.GetPreviousSiblingElement,
        Direction::LastChild => methods.GetLastChildElement,
        Direction::Parent => methods.GetParentElement,
    };
    // A leaf or last sibling returns a successful HRESULT with a null result.
    unsafe { find(walker.as_raw(), from.as_raw(), &raw mut raw).ok() }.map_err(provider_error)?;
    Ok((!raw.is_null()).then(|| unsafe { IUIAutomationElement::from_raw(raw) }))
}

#[allow(unsafe_code)]
fn read_node(
    element: &IUIAutomationElement,
    id: Uuid,
    parent: Option<Uuid>,
    depth: usize,
) -> DesktopResult<Node> {
    let fields = || unsafe {
        let rect = element.CurrentBoundingRectangle()?;
        let control_type_id = element.CurrentControlType()?.0;
        let patterns = NODE_PATTERNS
            .into_iter()
            .filter_map(|(name, pattern, _)| {
                element.GetCurrentPattern(pattern).is_ok().then_some(name)
            })
            .collect();
        Ok(Node {
            id,
            parent,
            depth,
            name: element.CurrentName()?.to_string(),
            automation_id: element.CurrentAutomationId()?.to_string(),
            class_name: element.CurrentClassName()?.to_string(),
            control_type: element.CurrentLocalizedControlType()?.to_string(),
            control_type_id,
            control_type_name: control_type_name(control_type_id),
            process_id: element.CurrentProcessId()?,
            enabled: element.CurrentIsEnabled()?.as_bool(),
            offscreen: element.CurrentIsOffscreen()?.as_bool(),
            focused: element.CurrentHasKeyboardFocus()?.as_bool(),
            focusable: element.CurrentIsKeyboardFocusable()?.as_bool(),
            password: element.CurrentIsPassword()?.as_bool(),
            help_text: element.CurrentHelpText()?.to_string(),
            accelerator_key: element.CurrentAcceleratorKey()?.to_string(),
            access_key: element.CurrentAccessKey()?.to_string(),
            bounds: Bounds {
                left: rect.left,
                top: rect.top,
                right: rect.right,
                bottom: rect.bottom,
            },
            patterns,
        })
    };
    fields().map_err(provider_error)
}

fn invalid_cursor() -> DesktopError {
    DesktopError::new(
        "invalid_uia_cursor",
        "Use a continuation from this session with its original root and view.",
    )
}

fn provider_error(error: Error) -> DesktopError {
    if error.code().0 as u32 == UIA_E_ELEMENTNOTAVAILABLE {
        reference_unavailable()
    } else {
        DesktopError::new("uia_provider_error", error.to_string())
    }
}

fn optional_interface<T: Interface>(
    outcome: windows::core::Result<T>,
) -> windows::core::Result<Option<T>> {
    match outcome {
        Ok(value) => Ok(Some(value)),
        // The generated binding represents a successful null interface as an empty Error.
        Err(error) if error.code().is_ok() => Ok(None),
        Err(error) => Err(error),
    }
}

fn reference_unavailable() -> DesktopError {
    DesktopError::new(
        "uia_reference_unavailable",
        "The UI Automation reference is unavailable in its original scope.",
    )
}

fn check_interruption(interrupted: &impl Fn() -> bool) -> DesktopResult<()> {
    if interrupted() {
        Err(DesktopError::new(
            "execution_interrupted",
            "UI Automation was interrupted.",
        ))
    } else {
        Ok(())
    }
}
