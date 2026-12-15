use super::{
    Binding, Cursor, DEFAULT_PAGE_SIZE, Direction, Visit, Worker, check_interruption, neighbor,
    provider_error, read_node, search,
};
use crate::{
    DesktopError, DesktopResult,
    uia::{FindQuery, Node, View},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::Win32::{Foundation::POINT, UI::Accessibility as a};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlAction {
    Focus,
    Toggle,
    ToggleState,
    Range,
    SetRange { value: f64 },
    Views,
    SetView { id: i32 },
    Legacy,
    LegacyDefault,
    LegacySet { value: String },
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum ControlData {
    Accepted {
        accepted: bool,
    },
    Toggle {
        state: ToggleState,
    },
    Range {
        value: f64,
        minimum: f64,
        maximum: f64,
        small_change: f64,
        large_change: f64,
        read_only: bool,
    },
    Views {
        current: i32,
        views: Vec<ViewInfo>,
    },
    Legacy {
        name: String,
        role: u32,
        state: u32,
        description: String,
        shortcut: String,
        default_action: String,
    },
}

#[derive(Serialize)]
pub struct ViewInfo {
    id: i32,
    name: String,
}

pub enum Target {
    Focus,
    Point(i32, i32),
    Relative(Uuid, String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryOptions {
    query: Option<FindQuery>,
    depth: Option<u32>,
    limit: Option<usize>,
    offset: Option<usize>,
    #[serde(default)]
    summary: bool,
}

#[derive(Serialize)]
pub struct QueryPage {
    nodes: Vec<QueryNode>,
    next_offset: Option<usize>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum QueryNode {
    Full(Node),
    Summary {
        #[serde(rename = "ref")]
        id: Uuid,
        name: String,
        control_type: String,
        patterns: Vec<&'static str>,
        focused: bool,
    },
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToggleState {
    On,
    Off,
    Indeterminate,
}

pub(super) fn toggle_state(binding: &Binding) -> DesktopResult<ToggleState> {
    let p: a::IUIAutomationTogglePattern = binding.pattern(a::UIA_TogglePatternId, "Toggle")?;
    #[allow(unsafe_code)]
    let state = unsafe { p.CurrentToggleState() }.map_err(provider_error)?;
    Ok(match state {
        a::ToggleState_On => ToggleState::On,
        a::ToggleState_Off => ToggleState::Off,
        a::ToggleState_Indeterminate => ToggleState::Indeterminate,
        _ => {
            return Err(DesktopError::new(
                "uia_provider_error",
                "The control returned an unknown toggle state.",
            ));
        }
    })
}

impl Worker {
    #[allow(unsafe_code)]
    pub(in crate::uia) fn control(
        &mut self,
        id: Uuid,
        action: ControlAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<ControlData> {
        let binding = self.resolve(id, interrupted)?;
        let accepted = |r: windows::core::Result<()>| {
            r.map(|()| ControlData::Accepted { accepted: true })
                .map_err(provider_error)
        };
        check_interruption(interrupted)?;
        match action {
            ControlAction::Focus => accepted(unsafe { binding.element.SetFocus() }),
            ControlAction::ToggleState => Ok(ControlData::Toggle {
                state: toggle_state(&binding)?,
            }),
            ControlAction::Toggle => {
                let p: a::IUIAutomationTogglePattern =
                    binding.pattern(a::UIA_TogglePatternId, "Toggle")?;
                check_interruption(interrupted)?;
                accepted(unsafe { p.Toggle() })
            }
            ControlAction::Range | ControlAction::SetRange { .. } => {
                let p: a::IUIAutomationRangeValuePattern =
                    binding.pattern(a::UIA_RangeValuePatternId, "RangeValue")?;
                let minimum = unsafe { p.CurrentMinimum() }.map_err(provider_error)?;
                let maximum = unsafe { p.CurrentMaximum() }.map_err(provider_error)?;
                let read_only = unsafe { p.CurrentIsReadOnly() }
                    .map_err(provider_error)?
                    .as_bool();
                if let ControlAction::SetRange { value } = action {
                    if read_only || !value.is_finite() || !(minimum..=maximum).contains(&value) {
                        return Err(DesktopError::new(
                            "invalid_uia_query",
                            "Use a writable range and a value inside its limits.",
                        ));
                    }
                    check_interruption(interrupted)?;
                    return accepted(unsafe { p.SetValue(value) });
                }
                Ok(ControlData::Range {
                    minimum,
                    maximum,
                    read_only,
                    value: unsafe { p.CurrentValue() }.map_err(provider_error)?,
                    small_change: unsafe { p.CurrentSmallChange() }.map_err(provider_error)?,
                    large_change: unsafe { p.CurrentLargeChange() }.map_err(provider_error)?,
                })
            }
            ControlAction::Views | ControlAction::SetView { .. } => {
                let p: a::IUIAutomationMultipleViewPattern =
                    binding.pattern(a::UIA_MultipleViewPatternId, "MultipleView")?;
                if let ControlAction::SetView { id } = action {
                    check_interruption(interrupted)?;
                    return accepted(unsafe { p.SetCurrentView(id) });
                }
                let current = unsafe { p.CurrentCurrentView() }.map_err(provider_error)?;
                let array = unsafe { p.GetCurrentSupportedViews() }.map_err(provider_error)?;
                let ids = unsafe { super::events::take_ids(array) }.ok_or_else(|| {
                    DesktopError::new("uia_provider_error", "No supported views returned.")
                })?;
                let mut views = Vec::new();
                for id in ids {
                    check_interruption(interrupted)?;
                    views.push(ViewInfo {
                        id,
                        name: unsafe { p.GetViewName(id) }
                            .map_err(provider_error)?
                            .to_string(),
                    });
                }
                Ok(ControlData::Views { current, views })
            }
            ControlAction::Legacy
            | ControlAction::LegacyDefault
            | ControlAction::LegacySet { .. } => {
                let p: a::IUIAutomationLegacyIAccessiblePattern =
                    binding.pattern(a::UIA_LegacyIAccessiblePatternId, "LegacyIAccessible")?;
                check_interruption(interrupted)?;
                match action {
                    ControlAction::LegacyDefault => accepted(unsafe { p.DoDefaultAction() }),
                    ControlAction::LegacySet { value } => {
                        accepted(unsafe { p.SetValue(&windows::core::HSTRING::from(value)) })
                    }
                    _ => (|| unsafe {
                        Ok(ControlData::Legacy {
                            name: p.CurrentName()?.to_string(),
                            role: p.CurrentRole()?,
                            state: p.CurrentState()?,
                            description: p.CurrentDescription()?.to_string(),
                            shortcut: p.CurrentKeyboardShortcut()?.to_string(),
                            default_action: p.CurrentDefaultAction()?.to_string(),
                        })
                    })()
                    .map_err(provider_error),
                }
            }
        }
    }

    #[allow(unsafe_code)]
    pub(in crate::uia) fn target(
        &mut self,
        target: Target,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Node> {
        check_interruption(interrupted)?;
        let element = match target {
            Target::Focus => unsafe { self.client.GetFocusedElement() }.map_err(provider_error)?,
            Target::Point(x, y) => {
                unsafe { self.client.ElementFromPoint(POINT { x, y }) }.map_err(provider_error)?
            }
            Target::Relative(id, direction) => {
                let from = self.resolve(id, interrupted)?;
                let direction = match direction.as_str() {
                    "parent" => Direction::Parent,
                    "first" => Direction::Child,
                    "last" => Direction::LastChild,
                    "next" => Direction::Sibling,
                    "previous" => Direction::Previous,
                    _ => {
                        return Err(DesktopError::new(
                            "invalid_uia_query",
                            "Choose parent, first, last, previous or next.",
                        ));
                    }
                };
                neighbor(&self.walker(View::Control)?, &from.element, direction)?.ok_or_else(
                    || DesktopError::new("uia_not_found", "No control in that direction."),
                )?
            }
        };
        let window = self.owning_window(&element, interrupted)?;
        let id = Uuid::new_v4();
        let node = read_node(&element, id, None, 0)?;
        self.elements.insert(
            id,
            Binding {
                element,
                window,
                locator: None,
            },
        );
        Ok(node)
    }

    #[allow(unsafe_code)]
    pub(in crate::uia) fn clickable(
        &mut self,
        id: Uuid,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<(i32, i32)> {
        let binding = self.resolve(id, interrupted)?;
        let unavailable = || {
            DesktopError::new(
                "uia_not_clickable",
                "No visible, enabled hit point on this control.",
            )
        };
        if !unsafe { binding.element.CurrentIsEnabled() }
            .map_err(provider_error)?
            .as_bool()
            || unsafe { binding.element.CurrentIsOffscreen() }
                .map_err(provider_error)?
                .as_bool()
        {
            return Err(unavailable());
        }
        let mut point = POINT::default();
        if !unsafe { binding.element.GetClickablePoint(&raw mut point) }
            .map_err(provider_error)?
            .as_bool()
        {
            let r =
                unsafe { binding.element.CurrentBoundingRectangle() }.map_err(provider_error)?;
            if r.left >= r.right || r.top >= r.bottom {
                return Err(unavailable());
            }
            point = POINT {
                x: r.left.midpoint(r.right),
                y: r.top.midpoint(r.bottom),
            };
        }
        let hit = unsafe { self.client.ElementFromPoint(point) }.map_err(provider_error)?;
        if !self.is_in_scope(
            &binding,
            &Binding {
                element: hit,
                window: None,
                locator: None,
            },
            interrupted,
        )? {
            return Err(unavailable());
        }
        Ok((point.x, point.y))
    }

    pub(in crate::uia) fn query(
        &mut self,
        root: Uuid,
        options: QueryOptions,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<QueryPage> {
        let limit = options.limit.unwrap_or(DEFAULT_PAGE_SIZE);
        if limit == 0 {
            return Err(DesktopError::new(
                "invalid_uia_query",
                "Use a positive limit.",
            ));
        }
        let binding = self.resolve(root, interrupted)?;
        let view = options.query.as_ref().map(|q| q.view).unwrap_or_default();
        let mut cursor = Cursor {
            root,
            view,
            depth: options.depth.unwrap_or(u32::MAX),
            window: binding.window,
            walker: self.walker(view)?,
            stack: vec![Visit {
                element: binding.element,
                reference: Some(root),
            }],
        };
        let offset = options.offset.unwrap_or_default();
        let mut seen = 0;
        let mut nodes = Vec::new();
        let mut next_offset = None;
        while let Some(v) = cursor.stack.last() {
            check_interruption(interrupted)?;
            if let Some(q) = &options.query
                && !search::matches(&v.element, q).map_err(provider_error)?
            {
                cursor.advance()?;
                continue;
            }
            let id = v.reference.unwrap_or_else(Uuid::new_v4);
            let n = read_node(&v.element, id, None, cursor.stack.len() - 1)?;
            if !options.summary || n.actionable() {
                if seen >= offset {
                    if nodes.len() >= limit {
                        next_offset = Some(seen);
                        break;
                    }
                    if v.reference.is_none() {
                        let window = match cursor.window {
                            Some(w) => Some(w),
                            None => self.owning_window(&v.element, interrupted)?,
                        };
                        self.elements.insert(
                            id,
                            Binding {
                                element: v.element.clone(),
                                window,
                                locator: None,
                            },
                        );
                    }
                    nodes.push(if options.summary {
                        QueryNode::Summary {
                            id,
                            name: n.name,
                            control_type: n
                                .control_type_name
                                .map(str::to_owned)
                                .unwrap_or(n.control_type),
                            patterns: n.patterns,
                            focused: n.focused,
                        }
                    } else {
                        QueryNode::Full(n)
                    });
                }
                seen += 1;
            }
            cursor.advance()?;
        }
        Ok(QueryPage { nodes, next_offset })
    }
}

impl Node {
    pub(super) fn actionable(&self) -> bool {
        self.enabled
            && !self.offscreen
            && self.bounds.left < self.bounds.right
            && self.bounds.top < self.bounds.bottom
            && (self.focusable
                || self.patterns.iter().any(|p| {
                    matches!(
                        *p,
                        "Invoke"
                            | "Value"
                            | "Toggle"
                            | "SelectionItem"
                            | "ExpandCollapse"
                            | "Scroll"
                            | "RangeValue"
                            | "MultipleView"
                            | "Transform"
                    )
                }))
    }
}
