//! HUD cleanup after a resident revive: boss bars and the HP bar. Main thread only (the HUD
//! update that reads these fields runs there).

use super::*;

/// Largest plausible HP-bar timer value (s); anything else is not the timer we know.
const HP_BAR_TIMER_MAX: f32 = 10.0;

fn fe_man(base: usize) -> Option<usize> {
    mem::read::<usize>(base + FE_MAN_SLOT)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + FE_MAN_VTABLE))
}

/// Address of boss-bar source slot `index` inside the `CSFeMan` object.
pub(in crate::respawn) fn boss_slot_address(fe_man: usize, index: usize) -> usize {
    fe_man + BOSS_SLOT_FIRST + index * BOSS_SLOT_STRIDE
}

/// Whether a boss bar names a character: a boss is engaged.
pub(in crate::respawn) fn boss_bar_active(base: usize) -> bool {
    fe_man(base).is_some_and(|fe_man| {
        (0..BOSS_SLOT_COUNT).any(|index| {
            mem::read::<u64>(boss_slot_address(fe_man, index)).is_some_and(|h| h != u64::MAX)
        })
    })
}

/// The field-instance handles the boss bars name, `u64::MAX` for an empty or unreadable bar.
pub(in crate::respawn) fn boss_bar_handles(base: usize) -> [u64; BOSS_SLOT_COUNT] {
    let mut handles = [u64::MAX; BOSS_SLOT_COUNT];
    if let Some(fe_man) = fe_man(base) {
        for (index, handle) in handles.iter_mut().enumerate() {
            *handle = mem::read::<u64>(boss_slot_address(fe_man, index)).unwrap_or(u64::MAX);
        }
    }
    handles
}

/// Storage for one `CS::SceneObjProxy` the game constructs (8-byte aligned).
#[repr(C, align(8))]
struct ProxySlot([u8; SCENE_OBJ_PROXY_SIZE]);

/// Once the screen is fully covered, and for the rest of the respawn, so the banner stays hidden
/// through the uncover too.
pub(in crate::respawn) fn banner_close_due(fade_phase: u32, cover_opaque: bool) -> bool {
    fade_phase >= FADE_BLACK || cover_opaque
}

/// Hides the "YOU DIED" banner: while the FrontEnd's text-effect task runs (current or queued),
/// every `TextEffect_<resId>` clip is set invisible, as the task's own final step does. The task
/// is left alone, and it shows a queued clip later, so callers repeat this every frame while
/// covered and right before the reveal.
pub(in crate::respawn) fn close_banner(base: usize) {
    let Some(view) = fe_man(base)
        .and_then(|fe_man| mem::read::<usize>(fe_man + FRONT_END_VIEW))
        .filter(|&view| view != 0)
    else {
        return;
    };
    let player = view + TEXT_EFFECT_PLAYER;
    let running = mem::read::<usize>(player + PLAYER_CURRENT).is_some_and(|current| current != 0)
        || mem::read::<u64>(player + PLAYER_QUEUED).is_some_and(|queued| queued != 0);
    let root = view + TEXT_EFFECT_ROOT;
    if !running || mem::read::<usize>(root) != Some(base + SCENE_OBJ_PROXY_VTABLE) {
        return;
    }
    // Any of them may be the one playing.
    for clip in TEXT_EFFECT_CLIPS {
        hide_clip(base, root, clip);
    }
}

fn hide_clip(base: usize, root: usize, clip: i32) {
    const FORMAT: &[u8] = b"TextEffect_%d\0";
    /// Scaleform value type of a display object (`type & 0x8f`).
    const DISPLAY_OBJECT: u32 = 10;
    type Child = unsafe extern "system" fn(usize, *mut ProxySlot, *const u8, usize) -> usize;
    type SetVisible = unsafe extern "system" fn(*mut ProxySlot, u8);
    type Drop = unsafe extern "system" fn(usize);
    let mut slot = ProxySlot([0; SCENE_OBJ_PROXY_SIZE]);
    let out: *mut ProxySlot = &mut slot;
    // SAFETY: entry bytes are checked before arming; main thread, where the FrontEnd update makes
    // the same calls. `root` is the vtable-checked SceneObjProxy of the live FrontEndView; the
    // lookup constructs a SceneObjProxy into `slot` (the size the game reserves for it) whatever
    // the result, `SET_VISIBLE` acts only on a display object, and the proxy's value is released
    // with the game's own destructor body, as the game does for its stack copies.
    unsafe {
        std::mem::transmute::<usize, Child>(base + SCENE_CHILD)(
            root,
            out,
            FORMAT.as_ptr(),
            clip as usize,
        );
        let kind = slot
            .0
            .get(PROXY_VALUE_TYPE..PROXY_VALUE_TYPE + 4)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_le_bytes);
        if kind & 0x8f == DISPLAY_OBJECT {
            std::mem::transmute::<usize, SetVisible>(base + SET_VISIBLE)(out, 0);
        }
        std::mem::transmute::<usize, Drop>(base + SCALEFORM_VALUE_DROP)(out as usize + PROXY_VALUE);
    }
}

/// Empties the boss-bar source slots that still name a character: the resident revive keeps the
/// HUD, so a bar for the old encounter would stay on screen.
pub(in crate::respawn) fn clear_boss_bars(base: usize) {
    let Some(fe_man) = fe_man(base) else {
        return;
    };
    for index in 0..BOSS_SLOT_COUNT {
        let slot = boss_slot_address(fe_man, index);
        if mem::read::<u64>(slot).is_some_and(|handle| handle != u64::MAX) {
            write(slot, &NO_HANDLE);
        }
    }
}

/// Expires the HP bar's auto-hide timer, so the bar the revive's HP restore shows is gone before
/// the reveal. Returns whether it wrote.
pub(in crate::respawn) fn hide_hp_bar(base: usize) -> bool {
    let Some(fe_man) = fe_man(base) else {
        return false;
    };
    let timer = fe_man + HP_BAR_TIMER;
    mem::read::<f32>(timer).is_some_and(hp_bar_shown) && write(timer, &HP_BAR_HIDDEN.to_le_bytes())
}

/// The game's reset value is 2.0 s.
pub(in crate::respawn) fn hp_bar_shown(timer: f32) -> bool {
    timer.is_finite() && timer > 0.0 && timer <= HP_BAR_TIMER_MAX
}
