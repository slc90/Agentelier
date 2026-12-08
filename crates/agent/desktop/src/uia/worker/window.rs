use super::{Worker, check_interruption, provider_error};
use crate::{DesktopError, DesktopResult};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows::Win32::UI::Accessibility::{
    IUIAutomationTransformPattern, IUIAutomationWindowPattern, UIA_TransformPatternId,
    UIA_WindowPatternId, WindowVisualState, WindowVisualState_Maximized as MAXIMIZED,
    WindowVisualState_Minimized as MINIMIZED, WindowVisualState_Normal as NORMAL,
};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum WindowAction {
    State,
    SetState { state: VisualState },
    TransformState,
    Move { x: i32, y: i32 },
    Resize { width: i32, height: i32 },
    Close,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualState {
    Normal,
    Maximized,
    Minimized,
}

impl From<VisualState> for WindowVisualState {
    fn from(state: VisualState) -> Self {
        match state {
            VisualState::Normal => NORMAL,
            VisualState::Maximized => MAXIMIZED,
            VisualState::Minimized => MINIMIZED,
        }
    }
}

#[derive(Serialize)]
#[serde(untagged)]
pub enum WindowData {
    State {
        state: Option<VisualState>,
        can_maximize: bool,
        can_minimize: bool,
    },
    Transform {
        can_move: bool,
        can_resize: bool,
    },
    Accepted {
        accepted: bool,
    },
}

impl Worker {
    #[allow(unsafe_code)]
    pub(in crate::uia) fn window(
        &mut self,
        reference: Uuid,
        action: WindowAction,
        interrupted: &impl Fn() -> bool,
    ) -> DesktopResult<WindowData> {
        let target = self.resolve(reference, interrupted)?;
        let window = || target.pattern::<IUIAutomationWindowPattern>(UIA_WindowPatternId, "Window");
        let transform =
            || target.pattern::<IUIAutomationTransformPattern>(UIA_TransformPatternId, "Transform");
        check_interruption(interrupted)?;
        match action {
            WindowAction::State => {
                let pattern = window()?;
                let state =
                    match unsafe { pattern.CurrentWindowVisualState() }.map_err(provider_error)? {
                        NORMAL => Some(VisualState::Normal),
                        MAXIMIZED => Some(VisualState::Maximized),
                        MINIMIZED => Some(VisualState::Minimized),
                        _ => None,
                    };
                Ok(WindowData::State {
                    state,
                    can_maximize: unsafe { pattern.CurrentCanMaximize() }
                        .map_err(provider_error)?
                        .as_bool(),
                    can_minimize: unsafe { pattern.CurrentCanMinimize() }
                        .map_err(provider_error)?
                        .as_bool(),
                })
            }
            WindowAction::SetState { state } => {
                let pattern = window()?;
                match state {
                    VisualState::Maximized => require(
                        unsafe { pattern.CurrentCanMaximize() }
                            .map_err(provider_error)?
                            .as_bool(),
                        "maximize",
                    )?,
                    VisualState::Minimized => require(
                        unsafe { pattern.CurrentCanMinimize() }
                            .map_err(provider_error)?
                            .as_bool(),
                        "minimize",
                    )?,
                    VisualState::Normal => {}
                }
                check_interruption(interrupted)?;
                accepted(unsafe { pattern.SetWindowVisualState(state.into()) })
            }
            WindowAction::TransformState => {
                let pattern = transform()?;
                Ok(WindowData::Transform {
                    can_move: unsafe { pattern.CurrentCanMove() }
                        .map_err(provider_error)?
                        .as_bool(),
                    can_resize: unsafe { pattern.CurrentCanResize() }
                        .map_err(provider_error)?
                        .as_bool(),
                })
            }
            WindowAction::Move { x, y } => {
                let pattern = transform()?;
                require(
                    unsafe { pattern.CurrentCanMove() }
                        .map_err(provider_error)?
                        .as_bool(),
                    "move",
                )?;
                check_interruption(interrupted)?;
                accepted(unsafe { pattern.Move(f64::from(x), f64::from(y)) })
            }
            WindowAction::Resize { width, height } => {
                if width <= 0 || height <= 0 {
                    return Err(DesktopError::new(
                        "invalid_uia_query",
                        "Window dimensions must be positive.",
                    ));
                }
                let pattern = transform()?;
                require(
                    unsafe { pattern.CurrentCanResize() }
                        .map_err(provider_error)?
                        .as_bool(),
                    "resize",
                )?;
                check_interruption(interrupted)?;
                accepted(unsafe { pattern.Resize(f64::from(width), f64::from(height)) })
            }
            WindowAction::Close => {
                let pattern = window()?;
                check_interruption(interrupted)?;
                accepted(unsafe { pattern.Close() })
            }
        }
    }
}

fn require(supported: bool, action: &str) -> DesktopResult<()> {
    if supported {
        Ok(())
    } else {
        Err(DesktopError::new(
            "uia_capability_unsupported",
            format!("The window does not support {action}."),
        ))
    }
}

fn accepted(outcome: windows::core::Result<()>) -> DesktopResult<WindowData> {
    outcome.map_err(provider_error)?;
    Ok(WindowData::Accepted { accepted: true })
}
