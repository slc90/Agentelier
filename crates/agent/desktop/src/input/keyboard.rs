use super::{DesktopError, DesktopResult, HeldInput, InputState, incomplete_input, send_events};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_NEXT, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SPACE, VK_TAB, VK_UP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(VIRTUAL_KEY);

impl Key {
    pub fn named(name: &str) -> DesktopResult<Self> {
        let upper = name.to_ascii_uppercase();
        let key = match upper.as_str() {
            "CTRL" | "CONTROL" | "CTRLLEFT" | "CONTROLLEFT" => VK_LCONTROL,
            "CTRLRIGHT" | "CONTROLRIGHT" => VK_RCONTROL,
            "SHIFT" | "SHIFTLEFT" => VK_LSHIFT,
            "SHIFTRIGHT" => VK_RSHIFT,
            "ALT" | "ALTLEFT" => VK_LMENU,
            "ALTRIGHT" => VK_RMENU,
            "WIN" | "WINLEFT" | "METALEFT" => VK_LWIN,
            "WINRIGHT" | "METARIGHT" => VK_RWIN,
            "LEFT" | "ARROWLEFT" => VK_LEFT,
            "RIGHT" | "ARROWRIGHT" => VK_RIGHT,
            "UP" | "ARROWUP" => VK_UP,
            "DOWN" | "ARROWDOWN" => VK_DOWN,
            "ENTER" | "RETURN" => VK_RETURN,
            "ESC" | "ESCAPE" => VK_ESCAPE,
            "BACKSPACE" => VK_BACK,
            "TAB" => VK_TAB,
            "SPACE" => VK_SPACE,
            "DELETE" => VK_DELETE,
            "INSERT" => VK_INSERT,
            "HOME" => VK_HOME,
            "END" => VK_END,
            "PAGEUP" => VK_PRIOR,
            "PAGEDOWN" => VK_NEXT,
            "CAPSLOCK" => VK_CAPITAL,
            _ => {
                return other_key(&upper).map(Self).ok_or_else(|| {
                    DesktopError::new("invalid_key", format!("Unknown key name: {name}."))
                });
            }
        };
        Ok(Self(key))
    }

    pub(super) fn virtual_key(self) -> VIRTUAL_KEY {
        self.0
    }

    pub(super) fn event(self, release: bool) -> INPUT {
        let mut flags = if release {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS::default()
        };
        if matches!(
            self.0,
            VK_RCONTROL
                | VK_RMENU
                | VK_LWIN
                | VK_RWIN
                | VK_LEFT
                | VK_RIGHT
                | VK_UP
                | VK_DOWN
                | VK_INSERT
                | VK_DELETE
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
        ) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        key_event(self.0, 0, flags)
    }
}

impl InputState {
    pub fn press_key(&mut self, key: Key) -> DesktopResult<bool> {
        self.press_input(HeldInput::Key(key))
    }

    pub fn release_key(&mut self, key: Key) -> DesktopResult<bool> {
        self.release_input(HeldInput::Key(key))
    }

    pub fn type_unit(&mut self, unit: u16) -> DesktopResult<()> {
        let input = HeldInput::Unicode(unit);
        if self.held.contains(&input) {
            return Err(DesktopError::new(
                "input_already_held",
                "A previous Unicode key release is unconfirmed.",
            ));
        }
        let events = [input.event(false), input.event(true)];
        let sent = send_events(&events);
        if sent == events.len() {
            return Ok(());
        }
        if sent == 1 {
            self.held.push(input);
        }
        Err(incomplete_input(sent, events.len()))
    }
}

fn other_key(upper: &str) -> Option<VIRTUAL_KEY> {
    // Windows assigns the ASCII digit and capital-letter values to those virtual keys.
    if let [digit @ (b'0'..=b'9' | b'A'..=b'Z')] = upper.as_bytes() {
        return Some(VIRTUAL_KEY(u16::from(*digit)));
    }
    let number = upper.strip_prefix('F')?.parse::<u16>().ok()?;
    (1..=24)
        .contains(&number)
        .then(|| VIRTUAL_KEY(VK_F1.0 + number - 1))
}

pub(super) fn unicode_event(unit: u16, release: bool) -> INPUT {
    let flags = if release {
        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
    } else {
        KEYEVENTF_UNICODE
    };
    key_event(VIRTUAL_KEY(0), unit, flags)
}

fn key_event(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
