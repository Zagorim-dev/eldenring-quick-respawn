//! The optional practice hotkey. The existing death update owns the input and HP write.

use std::cell::Cell;
use std::sync::atomic::AtomicU8;

use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use super::*;

static KILL_KEY: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, Default)]
struct KeyPress {
    key: u8,
    released: bool,
}

impl KeyPress {
    /// A new binding or focus session must see a release before it can fire.
    fn sample(&mut self, key: u8, down: bool) -> bool {
        let pressed = key != 0 && key == self.key && self.released && down;
        *self = Self {
            key,
            released: key != 0 && !down,
        };
        pressed
    }
}

thread_local! {
    static KEY_PRESS: Cell<KeyPress> = const { Cell::new(KeyPress { key: 0, released: false }) };
}

pub(super) fn set_key(key: Option<u8>) {
    KILL_KEY.store(key.unwrap_or(0), Relaxed);
}

fn game_has_focus() -> bool {
    // SAFETY: only queries the foreground window and its thread id.
    unsafe {
        let window = GetForegroundWindow();
        !window.is_invalid() && GetWindowThreadProcessId(window, None) == MAIN_TID.load(Relaxed)
    }
}

/// Samples the binding after settings changes have applied and before the stock death update.
pub(super) fn tick(base: usize, status: Status, bypass: bool) {
    let mut key = KILL_KEY.load(Relaxed);
    if key != 0
        && (bypass || !AUTO_ENABLED.load(Relaxed) || !between_deaths(status) || !game_has_focus())
    {
        key = 0;
    }
    // SAFETY: reads one virtual key. The sign bit is its current state.
    let down = key != 0 && unsafe { GetAsyncKeyState(i32::from(key)) < 0 };
    let pressed = KEY_PRESS.with(|state| {
        let mut sample = state.get();
        let pressed = sample.sample(key, down);
        state.set(sample);
        pressed
    });
    if pressed {
        kill_player(base);
    }
}

fn kill_player(base: usize) {
    let Some(manager) = game_man(base) else {
        return;
    };
    if mem::read::<u8>(manager + GAME_MAN_LOAD_PENDING) != Some(0)
        || mem::read::<u8>(manager + GAME_MAN_DEATH_WARP) != Some(0)
        || !FadePlate::resolve(base).is_some_and(|plate| {
            plate.idle() && plate.alpha() == Some(0.0) && plate.target() == Some(0.0)
        })
    {
        return;
    }
    let Some((_, player)) = startup_player() else {
        return;
    };
    let Some(data) = data_module(player) else {
        return;
    };
    if mem::read::<i32>(data + DATA_HP).is_some_and(|hp| hp > 0) {
        // Let the game detect zero HP and run the usual death and respawn steps.
        write(data + DATA_HP, &0_i32.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::KeyPress;

    #[test]
    fn a_press_fires_once_and_requires_a_release_after_rebinding_or_losing_focus() {
        let mut key = KeyPress::default();
        assert!(!key.sample(1, true), "already held when enabled");
        assert!(!key.sample(1, false));
        assert!(key.sample(1, true));
        assert!(!key.sample(1, true), "held through another frame");
        assert!(!key.sample(1, false));
        assert!(!key.sample(2, true), "new binding already held");
        assert!(!key.sample(2, false));
        assert!(key.sample(2, true));
        assert!(!key.sample(2, false));
        assert!(!key.sample(0, false), "lost focus or disabled");
        assert!(!key.sample(2, true), "held when focus returns");
        assert!(!key.sample(2, false));
        assert!(key.sample(2, true));
    }
}
