//! Boss and battle music left playing by a fight script that the respawn stopped. Main thread
//! only (the music update runs there).

use super::*;

/// `flags`: the controller's battle / boss music bytes.
pub(in crate::respawn) fn bgm_playing(flags: [u8; 4]) -> bool {
    flags.iter().any(|&flag| flag != 0)
}

fn boss_music_controller(base: usize) -> Option<usize> {
    mem::read::<usize>(base + LOAD_HELPER_SLOT)
        .filter(|&sound| sound != 0 && mem::read::<usize>(sound) == Some(base + SOUND_VTABLE))
        .and_then(|sound| mem::read::<usize>(sound + BGM_CONTROLLER))
        .filter(|&controller| controller != 0)
}

pub(in crate::respawn) fn boss_music_stopped(base: usize) -> Option<bool> {
    let controller = boss_music_controller(base)?;
    Some(!bgm_playing(mem::read::<[u8; 4]>(
        controller + BGM_PLAYING,
    )?))
}

/// The respawn went through the Stake / grace choice and owes a [`clear_retry_dialog_sound`].
pub(in crate::respawn) static RETRY_DIALOG_SOUND_PENDING: AtomicBool = AtomicBool::new(false);

/// Sets the Wwise state "IsVisibleRetryDialog" back to "No" with the game's own setter.
///
/// The Stake / grace dialog sets it to "Yes" and only the stock respawn's loading teardown sets
/// it back; without that teardown the audio would stay muffled until the next loading screen.
/// Main thread, after the choice's frames have run.
pub(in crate::respawn) fn clear_retry_dialog_sound(base: usize) -> bool {
    let Some(engine) = mem::read::<usize>(base + SOUND_ENGINE_SLOT).filter(|&p| p != 0) else {
        return false;
    };
    // SAFETY: the entry bytes were checked before arming; `engine` is the live sound-engine
    // singleton the game passes, and the game calls this setter the same way.
    unsafe {
        std::mem::transmute::<usize, unsafe extern "system" fn(usize, u8)>(
            base + SET_RETRY_DIALOG_SOUND,
        )(engine, 0);
    }
    true
}

/// Requests the fight script's music stop, only while music plays and no request is pending.
pub(in crate::respawn) fn stop_boss_music(base: usize) -> bool {
    let Some(controller) = boss_music_controller(base) else {
        return false;
    };
    mem::read::<[u8; 4]>(controller + BGM_PLAYING).is_some_and(bgm_playing)
        && mem::read::<i32>(controller + BGM_REQUEST_STATE) == Some(BGM_NO_REQUEST)
        && write(controller + BGM_REQUEST_STATE, &BGM_STOP.to_le_bytes())
}
