use crate::{DesktopError, DesktopResult, display_bounds};
use std::{thread, time::Duration};
use windows::Win32::{
    Foundation::POINT,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetDoubleClickTime, INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS,
            MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
            MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
            MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
        },
        WindowsAndMessaging::{GetPhysicalCursorPos, SetPhysicalCursorPos},
    },
};

const FIRST_RELEASE_RETRY: Duration = Duration::from_millis(50);
const SECOND_RELEASE_RETRY: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

impl MouseButton {
    fn key(self) -> VIRTUAL_KEY {
        match self {
            Self::Left => VK_LBUTTON,
            Self::Middle => VK_MBUTTON,
            Self::Right => VK_RBUTTON,
        }
    }

    fn press_flag(self) -> MOUSE_EVENT_FLAGS {
        match self {
            Self::Left => MOUSEEVENTF_LEFTDOWN,
            Self::Middle => MOUSEEVENTF_MIDDLEDOWN,
            Self::Right => MOUSEEVENTF_RIGHTDOWN,
        }
    }

    fn release_flag(self) -> MOUSE_EVENT_FLAGS {
        match self {
            Self::Left => MOUSEEVENTF_LEFTUP,
            Self::Middle => MOUSEEVENTF_MIDDLEUP,
            Self::Right => MOUSEEVENTF_RIGHTUP,
        }
    }
}

#[derive(Default)]
pub struct InputState {
    held: Vec<MouseButton>,
}

impl InputState {
    pub fn press(&mut self, button: MouseButton) -> DesktopResult<bool> {
        if self.held.contains(&button) || is_down(button.key()) {
            return Ok(false);
        }
        send(&[mouse_event(button.press_flag(), 0)])?;
        self.held.push(button);
        Ok(true)
    }

    pub fn release(&mut self, button: MouseButton) -> DesktopResult<bool> {
        let Some(index) = self.held.iter().position(|held| *held == button) else {
            return Ok(false);
        };
        send(&[mouse_event(button.release_flag(), 0)])?;
        self.held.remove(index);
        Ok(true)
    }

    pub fn click(&mut self, button: MouseButton) -> DesktopResult<()> {
        if !self.press(button)? {
            return Err(DesktopError::new(
                "input_already_held",
                "The mouse button is already held.",
            ));
        }
        self.release(button)?;
        Ok(())
    }

    pub fn release_all(&mut self) -> DesktopResult<()> {
        self.release_pending();
        for delay in [FIRST_RELEASE_RETRY, SECOND_RELEASE_RETRY] {
            if self.held.is_empty() {
                return Ok(());
            }
            thread::sleep(delay);
            self.release_pending();
        }
        if self.held.is_empty() {
            Ok(())
        } else {
            Err(DesktopError::new(
                "input_cleanup_failed",
                format!("Windows did not release these inputs: {:?}.", self.held),
            ))
        }
    }

    fn release_pending(&mut self) {
        self.held.reverse();
        self.held
            .retain(|button| send(&[mouse_event(button.release_flag(), 0)]).is_err());
        self.held.reverse();
    }
}

#[allow(unsafe_code)]
pub fn mouse_position() -> DesktopResult<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetPhysicalCursorPos(&raw mut point) }
        .map_err(|error| input_error(error.to_string()))?;
    Ok((point.x, point.y))
}

#[allow(unsafe_code)]
pub fn move_cursor(x: i32, y: i32) -> DesktopResult<(i32, i32)> {
    if !display_bounds()?
        .iter()
        .any(|area| (area.left..area.right).contains(&x) && (area.top..area.bottom).contains(&y))
    {
        return Err(DesktopError::new(
            "point_offscreen",
            "Use a point on an active display.",
        ));
    }
    unsafe { SetPhysicalCursorPos(x, y) }.map_err(|error| input_error(error.to_string()))?;
    mouse_position()
}

pub fn scroll(horizontal: i32, vertical: i32) -> DesktopResult<()> {
    let mut events = Vec::new();
    if horizontal != 0 {
        events.push(mouse_event(MOUSEEVENTF_HWHEEL, horizontal));
    }
    if vertical != 0 {
        events.push(mouse_event(MOUSEEVENTF_WHEEL, vertical));
    }
    if events.is_empty() {
        Ok(())
    } else {
        send(&events)
    }
}

#[allow(unsafe_code)]
pub fn double_click_interval() -> Duration {
    Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }) / 2)
}

#[allow(unsafe_code)]
fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

fn mouse_event(flags: MOUSE_EVENT_FLAGS, delta: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: delta as u32,
                ..Default::default()
            },
        },
    }
}

#[allow(unsafe_code)]
fn send(events: &[INPUT]) -> DesktopResult<()> {
    let sent = unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    if sent as usize == events.len() {
        Ok(())
    } else {
        Err(input_error(format!(
            "Windows sent {sent} of {} input events.",
            events.len()
        )))
    }
}

fn input_error(message: impl Into<String>) -> DesktopError {
    DesktopError::new("input_failed", message)
}
