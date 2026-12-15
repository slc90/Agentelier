use super::{
    Binding, Direction, Worker, check_interruption,
    events::{EventOptions, EventProperty, PropertyFilter, Subscription},
    neighbor, provider_error,
};
use crate::uia::{FindQuery, Node, View};
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomationSelectionItemPattern, IUIAutomationValuePattern, UIA_SelectionItemPatternId,
    UIA_ValuePatternId,
};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const CANCEL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
#[serde(tag = "condition", rename_all = "snake_case", deny_unknown_fields)]
pub enum WaitOptions {
    Appears { query: FindQuery },
    Disappears { target: Uuid },
    Property { target: Uuid, state: WaitProperty },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "property", content = "value", rename_all = "snake_case")]
pub enum WaitProperty {
    Name(String),
    Enabled(bool),
    Offscreen(bool),
    Focused(bool),
    Value(String),
    Selected(bool),
    Toggle(super::controls::ToggleState),
    Range(f64),
    RangeChanged(f64),
    Expanded(bool),
    Actionable(bool),
}

#[derive(Serialize)]
pub struct WaitData {
    satisfied: bool,
    wake: Wake,
    #[serde(flatten)]
    matched: Matched,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Wake {
    Initial,
    Event,
    Poll,
}

#[derive(Serialize)]
#[serde(tag = "condition", rename_all = "snake_case")]
enum Matched {
    Appears { node: Box<Node> },
    Disappears { target: Uuid },
    Property { target: Uuid, state: WaitProperty },
}

struct Budget<'a> {
    deadline: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Worker {
    pub(in crate::uia) fn wait(
        &mut self,
        scope: Uuid,
        options: WaitOptions,
        deadline: Instant,
        attempts: Option<usize>,
        cancelled: &impl Fn() -> bool,
    ) -> DesktopResult<WaitData> {
        let budget = Budget {
            deadline,
            cancelled,
        };
        let interrupted = || budget.check().is_err();
        budget.check()?;
        let root = self.resolve(scope, &interrupted);
        budget.check()?;
        let root = root?;
        let mut subscription = Subscription::new(&self.client, root.element.clone());
        let event = match &options {
            WaitOptions::Property { state, .. } => EventOptions::Property {
                properties: vec![PropertyFilter::Named(state.event_property())],
            },
            WaitOptions::Appears { .. } | WaitOptions::Disappears { .. } => EventOptions::Structure,
        };
        if let Err(error) = subscription.register(event) {
            tracing::debug!(code = error.code, "UI Automation 等待使用定时复查");
        }
        budget.check()?;
        if let WaitOptions::Disappears { target } = &options {
            let known_scope = self
                .elements
                .get(target)
                .and_then(|target| target.locator.as_ref())
                .is_some_and(|locator| locator.scope == scope);
            if !known_scope {
                let in_scope = self
                    .resolve(*target, &interrupted)
                    .and_then(|target| self.is_in_scope(&root, &target, &interrupted));
                budget.check()?;
                if !in_scope? {
                    return Err(outside_scope());
                }
            }
        }
        tracing::debug!(%scope, "UI Automation 开始等待控件条件");
        let mut wake = Wake::Initial;
        let mut queries = 0;
        loop {
            budget.check()?;
            let current = self.read_condition(scope, &options, &interrupted);
            budget.check()?;
            if let Some(matched) = current? {
                tracing::debug!(%scope, ?wake, "UI Automation 实时查询确认等待条件成立");
                return Ok(WaitData {
                    satisfied: true,
                    wake,
                    matched,
                });
            }
            queries += 1;
            if attempts.is_some_and(|n| queries >= n) {
                return Err(DesktopError::new(
                    "uia_attempts_exhausted",
                    "The condition was not met within the allowed attempts.",
                ));
            }
            wake = budget.next_query(&subscription)?;
        }
    }

    fn read_condition(
        &mut self,
        scope: Uuid,
        options: &WaitOptions,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<Option<Matched>> {
        match options {
            WaitOptions::Appears { query } => match self.find(scope, query.clone(), interrupted) {
                Ok(node) => Ok(Some(Matched::Appears {
                    node: Box::new(node),
                })),
                Err(error) if error.code == "uia_not_found" => Ok(None),
                Err(error) => Err(error),
            },
            WaitOptions::Disappears { target } => {
                let root = self.resolve(scope, interrupted)?;
                let present = match self.resolve(*target, interrupted) {
                    Ok(target) => self.is_in_scope(&root, &target, interrupted)?,
                    Err(error)
                        if matches!(
                            error.code,
                            "uia_reference_unavailable" | "window_unavailable"
                        ) =>
                    {
                        false
                    }
                    Err(error) => return Err(error),
                };
                Ok((!present).then_some(Matched::Disappears { target: *target }))
            }
            WaitOptions::Property { target, state } => {
                let root = self.resolve(scope, interrupted)?;
                let element = self.resolve(*target, interrupted)?;
                if !self.is_in_scope(&root, &element, interrupted)? {
                    return Err(outside_scope());
                }
                Ok(state.matches(&element)?.then(|| Matched::Property {
                    target: *target,
                    state: state.clone(),
                }))
            }
        }
    }

    #[allow(unsafe_code)]
    pub(super) fn is_in_scope(
        &self,
        scope: &Binding,
        target: &Binding,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<bool> {
        let walker = self.walker(View::Raw)?;
        let mut candidate = Some(target.element.clone());
        while let Some(element) = candidate {
            check_interruption(interrupted)?;
            if unsafe { self.client.CompareElements(&scope.element, &element) }
                .map_err(provider_error)?
                .as_bool()
            {
                return Ok(true);
            }
            candidate = neighbor(&walker, &element, Direction::Parent)?;
        }
        Ok(false)
    }
}

impl Budget<'_> {
    fn check(&self) -> DesktopResult<()> {
        if (self.cancelled)() {
            Err(DesktopError::new(
                "uia_wait_cancelled",
                "The UI Automation condition wait was cancelled.",
            ))
        } else if Instant::now() >= self.deadline {
            Err(DesktopError::new(
                "uia_wait_timeout",
                "The UI Automation condition remained unmet at the wait deadline.",
            ))
        } else {
            Ok(())
        }
    }

    fn next_query(&self, subscription: &Subscription) -> DesktopResult<Wake> {
        let poll_at = Instant::now() + POLL_INTERVAL;
        loop {
            self.check()?;
            let now = Instant::now();
            if now >= poll_at {
                return Ok(Wake::Poll);
            }
            let wake_at = self.deadline.min(poll_at).min(now + CANCEL_INTERVAL);
            if subscription.wait_for_notice(wake_at.saturating_duration_since(now)) {
                return Ok(Wake::Event);
            }
        }
    }
}

impl WaitProperty {
    fn event_property(&self) -> EventProperty {
        match self {
            Self::Name(_) => EventProperty::Name,
            Self::Enabled(_) => EventProperty::Enabled,
            Self::Offscreen(_) => EventProperty::Offscreen,
            Self::Focused(_) => EventProperty::Focused,
            Self::Value(_) => EventProperty::Value,
            Self::Toggle(_) => EventProperty::Toggle,
            Self::Expanded(_) => EventProperty::ExpandState,
            Self::Range(_) | Self::RangeChanged(_) => EventProperty::Range,
            Self::Actionable(_) => EventProperty::Enabled,
            Self::Selected(_) => EventProperty::Selected,
        }
    }

    #[allow(unsafe_code)]
    fn matches(&self, target: &Binding) -> DesktopResult<bool> {
        let element = &target.element;
        let matches = match self {
            Self::Name(wanted) => {
                unsafe { element.CurrentName() }.map_err(provider_error)? == *wanted
            }
            Self::Enabled(wanted) => {
                unsafe { element.CurrentIsEnabled() }
                    .map_err(provider_error)?
                    .as_bool()
                    == *wanted
            }
            Self::Offscreen(wanted) => {
                unsafe { element.CurrentIsOffscreen() }
                    .map_err(provider_error)?
                    .as_bool()
                    == *wanted
            }
            Self::Focused(wanted) => {
                unsafe { element.CurrentHasKeyboardFocus() }
                    .map_err(provider_error)?
                    .as_bool()
                    == *wanted
            }
            Self::Value(wanted) => {
                let pattern: IUIAutomationValuePattern =
                    target.pattern(UIA_ValuePatternId, "Value")?;
                unsafe { pattern.CurrentValue() }.map_err(provider_error)? == *wanted
            }
            Self::Actionable(wanted) => {
                super::read_node(element, Uuid::nil(), None, 0)?.actionable() == *wanted
            }
            Self::Toggle(wanted) => super::controls::toggle_state(target)? == *wanted,
            Self::Expanded(wanted) => {
                use windows::Win32::UI::Accessibility as a;
                let p: a::IUIAutomationExpandCollapsePattern =
                    target.pattern(a::UIA_ExpandCollapsePatternId, "ExpandCollapse")?;
                let state = unsafe { p.CurrentExpandCollapseState() }.map_err(provider_error)?;
                state
                    == if *wanted {
                        a::ExpandCollapseState_Expanded
                    } else {
                        a::ExpandCollapseState_Collapsed
                    }
            }
            Self::Range(wanted) | Self::RangeChanged(wanted) => {
                use windows::Win32::UI::Accessibility as a;
                let p: a::IUIAutomationRangeValuePattern =
                    target.pattern(a::UIA_RangeValuePatternId, "RangeValue")?;
                let v = unsafe { p.CurrentValue() }.map_err(provider_error)?;
                (v == *wanted) == matches!(self, Self::Range(_))
            }
            Self::Selected(wanted) => {
                let pattern: IUIAutomationSelectionItemPattern =
                    target.pattern(UIA_SelectionItemPatternId, "SelectionItem")?;
                unsafe { pattern.CurrentIsSelected() }
                    .map_err(provider_error)?
                    .as_bool()
                    == *wanted
            }
        };
        Ok(matches)
    }
}

fn outside_scope() -> DesktopError {
    DesktopError::new(
        "uia_outside_scope",
        "The observed control is outside the wait scope.",
    )
}
