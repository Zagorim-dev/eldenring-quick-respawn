//! The game's fade plate (fade manager plate 2), which the respawn raises as its hard cover, and
//! the stock Stake / grace choice that draws on it.

use super::*;

/// FadePlate fields: current alpha, target alpha, remaining fade time (all f32).
const PLATE_ALPHA: usize = 0x1c;
const PLATE_TARGET: usize = 0x3c;
const PLATE_REMAINING: usize = 0x48;
/// The fade manager's plate 2 (the one the stock death step fades).
const MANAGER_PLATE: usize = 0x20;
const PLATE_INDEX: u32 = 2;

/// A 16-byte aligned vector as the game's functions take it.
#[repr(C, align(16))]
pub(super) struct Vector(pub(super) [f32; 4]);

/// The game's timed-fade argument.
#[repr(C)]
struct FadeTime {
    vtable: usize,
    seconds: f32,
}

/// The live, vtable-checked fade plate.
pub(super) struct FadePlate {
    manager: usize,
    plate: usize,
}

impl FadePlate {
    pub(super) fn resolve(base: usize) -> Option<Self> {
        let manager = mem::read::<usize>(base + FADE_SLOT).filter(|value| *value != 0)?;
        let plate = mem::read::<usize>(manager + MANAGER_PLATE).filter(|value| *value != 0)?;
        if mem::read::<usize>(manager) != Some(base + FADE_MANAGER_VTABLE)
            || mem::read::<usize>(plate) != Some(base + FADE_PLATE_VTABLE)
        {
            return None;
        }
        Some(Self { manager, plate })
    }

    /// The plate object's address (identifies it across frames).
    pub(super) fn address(&self) -> usize {
        self.plate
    }

    pub(super) fn alpha(&self) -> Option<f32> {
        mem::read(self.plate + PLATE_ALPHA)
    }

    pub(super) fn target(&self) -> Option<f32> {
        mem::read(self.plate + PLATE_TARGET)
    }

    /// No fade in progress.
    pub(super) fn idle(&self) -> bool {
        mem::read::<f32>(self.plate + PLATE_REMAINING).is_some_and(|remaining| remaining <= 0.0)
    }

    /// Fades to black `alpha` over `seconds` with the game's own setter. Main thread.
    pub(super) fn set(&self, base: usize, alpha: f32, seconds: f32) {
        let color = Vector([0.0, 0.0, 0.0, alpha]);
        let time = FadeTime {
            vtable: base + FD4_TIME_VTABLE,
            seconds,
        };
        type SetFade = unsafe extern "system" fn(usize, u32, *const Vector, *const FadeTime, u8);
        // SAFETY: the timed setter's entry and the plate vtables were checked. The stock death
        // caller uses this plate, these argument layouts, and flag 0.
        unsafe {
            std::mem::transmute::<usize, SetFade>(base + FADE_SET)(
                self.manager,
                PLATE_INDEX,
                &color,
                &time,
                0,
            );
        }
    }

    /// Plain field writes, any thread: for the stall rescue only, where the game does not run the
    /// death step.
    pub(super) fn make_transparent(&self) {
        for offset in [PLATE_ALPHA, PLATE_TARGET, PLATE_REMAINING] {
            write(self.plate + offset, &0.0_f32.to_le_bytes());
        }
    }
}

/// The plate, if it is the one this respawn raised.
pub(super) fn owned_plate(base: usize) -> Option<FadePlate> {
    FadePlate::resolve(base).filter(|plate| plate.plate == FADE_PLATE.load(Relaxed))
}

/// The stock choice step's sound-fade timer, recorded before the game sets its marker value.
pub(super) struct ChoiceTransition {
    pub(super) helper: usize,
    pub(super) timer: u32,
}

impl ChoiceTransition {
    pub(super) fn before_stock(base: usize) -> Option<Self> {
        let helper = mem::read::<usize>(base + LOAD_HELPER_SLOT).filter(|&p| p != 0)?;
        let timer = mem::read::<u32>(helper + CHOICE_TIMER)?;
        Some(Self { helper, timer })
    }
}
