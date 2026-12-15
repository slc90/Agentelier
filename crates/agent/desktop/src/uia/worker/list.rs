use super::{
    Binding, Locator, LocatorQuery, Worker, check_interruption, optional_interface, provider_error,
    read_node,
};
use crate::uia::{ElementRef, Node};
use crate::{DesktopError, DesktopResult, WindowIdentity};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::{
    Win32::{
        Foundation::{E_NOINTERFACE, E_POINTER},
        System::Variant::VARIANT,
        UI::Accessibility::{
            ExpandCollapseState_Collapsed as COLLAPSED, ExpandCollapseState_Expanded as EXPANDED,
            ExpandCollapseState_LeafNode as LEAF,
            ExpandCollapseState_PartiallyExpanded as PARTIALLY_EXPANDED, IUIAutomationElement,
            IUIAutomationElementArray, IUIAutomationExpandCollapsePattern,
            IUIAutomationInvokePattern, IUIAutomationItemContainerPattern,
            IUIAutomationScrollItemPattern, IUIAutomationScrollPattern,
            IUIAutomationSelectionItemPattern, IUIAutomationSelectionPattern,
            IUIAutomationVirtualizedItemPattern, ScrollAmount, ScrollAmount_LargeDecrement,
            ScrollAmount_LargeIncrement, ScrollAmount_NoAmount, ScrollAmount_SmallDecrement,
            ScrollAmount_SmallIncrement, UIA_E_NOTSUPPORTED, UIA_ExpandCollapsePatternId,
            UIA_InvokePatternId, UIA_ItemContainerPatternId, UIA_NamePropertyId, UIA_PATTERN_ID,
            UIA_ScrollItemPatternId, UIA_ScrollPatternId, UIA_SelectionItemPatternId,
            UIA_SelectionPatternId, UIA_VirtualizedItemPatternId,
        },
    },
    core::Interface,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ListAction {
    Invoke,
    Expand,
    Collapse,
    ExpandState,
    Scroll {
        #[serde(default)]
        horizontal: Amount,
        #[serde(default)]
        vertical: Amount,
    },
    ScrollPercent {
        horizontal: Option<f64>,
        vertical: Option<f64>,
    },
    ScrollState,
    ScrollIntoView,
    FindItem {
        name: String,
    },
    Realize,
    Select,
    AddToSelection,
    RemoveFromSelection,
    IsSelected,
    Selection,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Amount {
    #[default]
    None,
    SmallIncrement,
    SmallDecrement,
    LargeIncrement,
    LargeDecrement,
}

impl From<Amount> for ScrollAmount {
    fn from(value: Amount) -> Self {
        match value {
            Amount::None => ScrollAmount_NoAmount,
            Amount::SmallIncrement => ScrollAmount_SmallIncrement,
            Amount::SmallDecrement => ScrollAmount_SmallDecrement,
            Amount::LargeIncrement => ScrollAmount_LargeIncrement,
            Amount::LargeDecrement => ScrollAmount_LargeDecrement,
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ListData {
    Accepted {
        accepted: bool,
    },
    ExpandState {
        state: &'static str,
    },
    ScrollState {
        horizontally_scrollable: bool,
        vertically_scrollable: bool,
        horizontal_percent: Option<f64>,
        vertical_percent: Option<f64>,
    },
    Item {
        #[serde(flatten)]
        reference: ElementRef,
        virtualized: bool,
    },
    Selected {
        selected: bool,
    },
    Selection {
        items: Vec<Node>,
    },
}

impl Worker {
    #[allow(unsafe_code)]
    pub(in crate::uia) fn list(
        &mut self,
        reference: Uuid,
        action: ListAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<ListData> {
        let target = if matches!(action, ListAction::Realize) {
            check_interruption(interrupted)?;
            let binding = self.bound(reference)?;
            // An unrealized item can expose this Pattern while its properties are unavailable.
            if binding
                .pattern::<IUIAutomationVirtualizedItemPattern>(
                    UIA_VirtualizedItemPatternId,
                    "VirtualizedItem",
                )
                .is_ok()
            {
                binding
            } else {
                self.resolve(reference, interrupted)?
            }
        } else {
            self.resolve(reference, interrupted)?
        };
        check_interruption(interrupted)?;
        match action {
            ListAction::Invoke => {
                let pattern: IUIAutomationInvokePattern =
                    target.pattern(UIA_InvokePatternId, "Invoke")?;
                accepted(unsafe { pattern.Invoke() })
            }
            ListAction::Expand | ListAction::Collapse | ListAction::ExpandState => {
                let pattern: IUIAutomationExpandCollapsePattern =
                    target.pattern(UIA_ExpandCollapsePatternId, "ExpandCollapse")?;
                match action {
                    ListAction::Expand => accepted(unsafe { pattern.Expand() }),
                    ListAction::Collapse => accepted(unsafe { pattern.Collapse() }),
                    _ => {
                        let state = unsafe { pattern.CurrentExpandCollapseState() }
                            .map_err(provider_error)?;
                        let state = match state {
                            COLLAPSED => "collapsed",
                            EXPANDED => "expanded",
                            PARTIALLY_EXPANDED => "partially_expanded",
                            LEAF => "leaf",
                            _ => "unknown",
                        };
                        Ok(ListData::ExpandState { state })
                    }
                }
            }
            ListAction::Scroll {
                horizontal,
                vertical,
            } => {
                let pattern: IUIAutomationScrollPattern =
                    target.pattern(UIA_ScrollPatternId, "Scroll")?;
                accepted(unsafe { pattern.Scroll(horizontal.into(), vertical.into()) })
            }
            ListAction::ScrollPercent {
                horizontal,
                vertical,
            } => {
                if (horizontal.is_none() && vertical.is_none())
                    || [horizontal, vertical]
                        .into_iter()
                        .flatten()
                        .any(|v| !(0.0..=100.0).contains(&v))
                {
                    return Err(DesktopError::new(
                        "invalid_uia_query",
                        "Specify horizontal or vertical percentages from 0 to 100.",
                    ));
                }
                let pattern: IUIAutomationScrollPattern =
                    target.pattern(UIA_ScrollPatternId, "Scroll")?;
                const UNCHANGED: f64 = -1.0;
                accepted(unsafe {
                    pattern.SetScrollPercent(
                        horizontal.unwrap_or(UNCHANGED),
                        vertical.unwrap_or(UNCHANGED),
                    )
                })
            }
            ListAction::AddToSelection | ListAction::RemoveFromSelection => {
                let pattern: IUIAutomationSelectionItemPattern =
                    target.pattern(UIA_SelectionItemPatternId, "SelectionItem")?;
                accepted(unsafe {
                    if matches!(action, ListAction::AddToSelection) {
                        pattern.AddToSelection()
                    } else {
                        pattern.RemoveFromSelection()
                    }
                })
            }
            ListAction::ScrollState => {
                let pattern: IUIAutomationScrollPattern =
                    target.pattern(UIA_ScrollPatternId, "Scroll")?;
                (|| unsafe {
                    let horizontal = pattern.CurrentHorizontalScrollPercent()?;
                    let vertical = pattern.CurrentVerticalScrollPercent()?;
                    Ok(ListData::ScrollState {
                        horizontally_scrollable: pattern.CurrentHorizontallyScrollable()?.as_bool(),
                        vertically_scrollable: pattern.CurrentVerticallyScrollable()?.as_bool(),
                        horizontal_percent: (horizontal >= 0.0).then_some(horizontal),
                        vertical_percent: (vertical >= 0.0).then_some(vertical),
                    })
                })()
                .map_err(provider_error)
            }
            ListAction::ScrollIntoView => {
                let pattern: IUIAutomationScrollItemPattern =
                    target.pattern(UIA_ScrollItemPatternId, "ScrollItem")?;
                accepted(unsafe { pattern.ScrollIntoView() })
            }
            ListAction::FindItem { name } => self.find_item(reference, target, name, interrupted),
            ListAction::Realize => {
                let pattern: IUIAutomationVirtualizedItemPattern =
                    target.pattern(UIA_VirtualizedItemPatternId, "VirtualizedItem")?;
                accepted(unsafe { pattern.Realize() })
            }
            ListAction::Select | ListAction::IsSelected => {
                let pattern: IUIAutomationSelectionItemPattern =
                    target.pattern(UIA_SelectionItemPatternId, "SelectionItem")?;
                if matches!(action, ListAction::Select) {
                    accepted(unsafe { pattern.Select() })
                } else {
                    let selected = unsafe { pattern.CurrentIsSelected() }
                        .map_err(provider_error)?
                        .as_bool();
                    Ok(ListData::Selected { selected })
                }
            }
            ListAction::Selection => {
                let pattern: IUIAutomationSelectionPattern =
                    target.pattern(UIA_SelectionPatternId, "Selection")?;
                let items = optional_interface(unsafe { pattern.GetCurrentSelection() })
                    .map_err(provider_error)?;
                Ok(ListData::Selection {
                    items: match items {
                        Some(items) => self.read_elements(&items, target.window, interrupted)?,
                        None => Vec::new(),
                    },
                })
            }
        }
    }

    #[allow(unsafe_code)]
    fn find_item(
        &mut self,
        scope: Uuid,
        target: Binding,
        name: String,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<ListData> {
        let element = lookup_item(&target, &name, interrupted)?.ok_or_else(|| {
            DesktopError::new("uia_not_found", "No item matches in this container.")
        })?;
        let virtualized =
            unsafe { element.GetCurrentPattern(UIA_VirtualizedItemPatternId) }.is_ok();
        let id = Uuid::new_v4();
        self.elements.insert(
            id,
            Binding {
                element,
                window: target.window,
                locator: Some(Locator {
                    scope,
                    query: LocatorQuery::ItemName(name),
                }),
            },
        );
        Ok(ListData::Item {
            reference: ElementRef { id },
            virtualized,
        })
    }

    #[allow(unsafe_code)]
    pub(super) fn read_elements(
        &mut self,
        array: &IUIAutomationElementArray,
        window: Option<WindowIdentity>,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Vec<Node>> {
        let mut items = Vec::new();
        for index in 0..unsafe { array.Length() }.map_err(provider_error)? {
            check_interruption(interrupted)?;
            let element = unsafe { array.GetElement(index) }.map_err(provider_error)?;
            let id = self.register(element.clone(), window);
            items.push(read_node(&element, id, None, 0)?);
        }
        Ok(items)
    }
}

#[allow(unsafe_code)]
pub(super) fn lookup_item(
    target: &Binding,
    name: &str,
    interrupted: &impl Fn() -> bool,
) -> DesktopResult<Option<IUIAutomationElement>> {
    let pattern: IUIAutomationItemContainerPattern =
        target.pattern(UIA_ItemContainerPatternId, "ItemContainer")?;
    let name = VARIANT::from(name);
    let found =
        optional_interface(unsafe { pattern.FindItemByProperty(None, UIA_NamePropertyId, &name) })
            .map_err(provider_error)?;
    if let Some(element) = &found {
        check_interruption(interrupted)?;
        let duplicate = optional_interface(unsafe {
            pattern.FindItemByProperty(element, UIA_NamePropertyId, &name)
        })
        .map_err(provider_error)?;
        if duplicate.is_some() {
            return Err(DesktopError::new(
                "uia_ambiguous",
                "Multiple items match in this container.",
            ));
        }
    }
    Ok(found)
}

impl Binding {
    #[allow(unsafe_code)]
    pub(super) fn pattern<T: Interface>(&self, id: UIA_PATTERN_ID, name: &str) -> DesktopResult<T> {
        unsafe { self.element.GetCurrentPatternAs::<T>(id) }.map_err(|error| {
            if error.code().is_ok()
                || matches!(error.code(), E_POINTER | E_NOINTERFACE)
                || error.code().0 as u32 == UIA_E_NOTSUPPORTED
            {
                DesktopError::new(
                    "uia_pattern_unsupported",
                    format!("The control does not expose {name}."),
                )
            } else {
                provider_error(error)
            }
        })
    }
}

fn accepted(outcome: windows::core::Result<()>) -> DesktopResult<ListData> {
    outcome.map_err(provider_error)?;
    Ok(ListData::Accepted { accepted: true })
}
