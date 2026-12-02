//! Faster death and stand-up animations: the player's behaviour-module animation speed, raised
//! and put back only if it still holds our value. Main thread only.

use super::*;

/// ChrModules+0x28 `CSChrBehaviorModule`, its vtable, and its animation speed (f32), which the
/// game does not rewrite per frame.
const BEHAVIOR_MODULE: usize = 0x28;
const BEHAVIOR_VTABLE: usize = 0x2a37d58;
const ANIMATION_SPEED: usize = 0x17c8;
static STAND_UP_OVERRIDE: SpeedOverride = SpeedOverride::new();
pub(super) static DEATH_OVERRIDE: SpeedOverride = SpeedOverride::new();

/// One raised animation speed: the module, the speed it had and the speed we wrote.
pub(super) struct SpeedOverride {
    module: AtomicUsize,
    previous: AtomicU32,
    written: AtomicU32,
}

impl SpeedOverride {
    const fn new() -> Self {
        Self {
            module: AtomicUsize::new(0),
            previous: AtomicU32::new(0),
            written: AtomicU32::new(0),
        }
    }

    pub(super) fn active(&self) -> bool {
        self.module.load(Relaxed) != 0
    }

    /// Applies once; a second call before [`Self::restore`] does nothing.
    pub(super) fn apply(&self, base: usize, player: usize, speed: f32) {
        if speed <= 1.0 || self.active() {
            return;
        }
        let Some(module) = behavior_module(base, player) else {
            return;
        };
        let Some(previous) = mem::read::<f32>(module + ANIMATION_SPEED).filter(|v| v.is_finite())
        else {
            return;
        };
        if write(module + ANIMATION_SPEED, &speed.to_le_bytes()) {
            self.previous.store(previous.to_bits(), Relaxed);
            self.written.store(speed.to_bits(), Relaxed);
            self.module.store(module, Relaxed);
        }
    }

    /// Only if the module is still the live player's (a load or a quit to the title frees it and
    /// its memory may be reused) and the field still holds our value.
    pub(super) fn restore(&self) {
        let module = self.module.swap(0, Relaxed);
        if module == 0 {
            return;
        }
        let base = mem::exe_base();
        let live = main_player(base).and_then(|player| behavior_module(base, player));
        if speed_restore_due(
            module,
            live,
            mem::read::<u32>(module + ANIMATION_SPEED),
            self.written.load(Relaxed),
        ) {
            write(
                module + ANIMATION_SPEED,
                &self.previous.load(Relaxed).to_le_bytes(),
            );
        }
    }
}

/// `current` and `written` are the speed's raw bits.
pub(super) fn speed_restore_due(
    module: usize,
    live: Option<usize>,
    current: Option<u32>,
    written: u32,
) -> bool {
    module != 0 && live == Some(module) && current == Some(written)
}

fn behavior_module(base: usize, player: usize) -> Option<usize> {
    mem::read::<usize>(player + CHR_MODULES)
        .filter(|&modules| modules != 0)
        .and_then(|modules| mem::read::<usize>(modules + BEHAVIOR_MODULE))
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + BEHAVIOR_VTABLE))
}

/// The hidden stand-up still runs to its end (it is what leaves the death state), only sooner.
pub(super) fn speed_up_stand_up(base: usize, player: usize) {
    // The death speed must be back first, or the stand-up would remember it as the previous one.
    DEATH_OVERRIDE.restore();
    STAND_UP_OVERRIDE.apply(base, player, stand_up_speed());
}

pub(super) fn restore_stand_up_speed() {
    DEATH_OVERRIDE.restore();
    STAND_UP_OVERRIDE.restore();
}
