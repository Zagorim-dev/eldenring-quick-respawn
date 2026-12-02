//! A single value in the executable that is changed while the screen is black and restored after.
//!
//! Driven only by the polling thread; the switches are atomics so another thread can toggle them.

use std::fmt::LowerHex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use er_patch::{detour, log, mem};

use crate::decide::{Restore, Step, step};

pub(crate) struct ValueLever<V: 'static> {
    /// Setting name, for log lines.
    pub(crate) name: &'static str,
    pub(crate) rva: usize,
    /// The only value we overwrite.
    pub(crate) stock: V,
    /// Written while the screen is black.
    pub(crate) ours: V,
    read: fn(usize) -> Option<V>,
    /// `(address, rva, from, to)`; false when nothing was written.
    write: fn(usize, usize, V, V) -> bool,
    enabled: AtomicBool,
    /// We wrote `ours` and have not restored or released it yet.
    saved: AtomicBool,
    /// One "restore failed" line per failure streak.
    restore_warned: AtomicBool,
    /// One "left alone" line per load, reset when the screen clears.
    skip_logged: AtomicBool,
}

fn read_u32(at: usize) -> Option<u32> {
    mem::read(at)
}

fn write_u32(at: usize, _rva: usize, _from: u32, to: u32) -> bool {
    mem::write_bytes(at, &to.to_le_bytes())
}

fn read_u8(at: usize) -> Option<u8> {
    mem::read(at)
}

/// Only if the byte still holds `from`.
fn swap_code_byte(_at: usize, rva: usize, from: u8, to: u8) -> bool {
    detour::swap_byte(rva, from, to).is_ok()
}

impl ValueLever<u32> {
    /// A `u32` in game data, written directly.
    pub(crate) const fn data_u32(name: &'static str, rva: usize, stock: u32, ours: u32) -> Self {
        Self::new(name, rva, stock, ours, read_u32, write_u32)
    }
}

impl ValueLever<u8> {
    /// A byte inside game code (an instruction immediate), swapped in one aligned store.
    pub(crate) const fn code_u8(name: &'static str, rva: usize, stock: u8, ours: u8) -> Self {
        Self::new(name, rva, stock, ours, read_u8, swap_code_byte)
    }
}

impl<V: PartialEq + Copy + LowerHex> ValueLever<V> {
    const fn new(
        name: &'static str,
        rva: usize,
        stock: V,
        ours: V,
        read: fn(usize) -> Option<V>,
        write: fn(usize, usize, V, V) -> bool,
    ) -> Self {
        Self {
            name,
            rva,
            stock,
            ours,
            read,
            write,
            enabled: AtomicBool::new(false),
            saved: AtomicBool::new(false),
            restore_warned: AtomicBool::new(false),
            skip_logged: AtomicBool::new(false),
        }
    }

    pub(crate) fn enabled(&self) -> bool {
        self.enabled.load(Relaxed)
    }

    /// Whether our value is in place.
    pub(crate) fn saved(&self) -> bool {
        self.saved.load(Relaxed)
    }

    pub(crate) fn current(&self) -> Option<V> {
        (self.read)(mem::exe_base() + self.rva)
    }

    /// The polling thread applies it at the next black screen.
    pub(crate) fn enable(&self) {
        self.enabled.store(true, Relaxed);
    }

    /// Waits up to 100 ms for the polling thread to restore the value.
    pub(crate) fn disable(&self) -> Result<(), String> {
        self.enabled.store(false, Relaxed);
        for _ in 0..50 {
            if !self.saved() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Err(format!("{}: value could not be restored", self.name))
    }

    #[cfg(feature = "devtools")]
    pub(crate) fn status(&self) -> String {
        format!("{} on={} saved={}", self.name, self.enabled(), self.saved())
    }

    /// Gives our value up without writing: another owner (`why`) holds the field, and a restore
    /// would undo its change. Polling thread only.
    pub(crate) fn release(&self, why: &str) {
        if self.saved.swap(false, Relaxed) {
            self.restore_warned.store(false, Relaxed);
            log::note(&format!(
                "{}: exe+{:#x} left as is ({why})",
                self.name, self.rva
            ));
        }
    }

    /// One poll: apply while `covered`, restore after. Polling thread only.
    pub(crate) fn drive(&self, covered: bool) {
        if !covered {
            self.skip_logged.store(false, Relaxed);
        }
        let saved = self.saved();
        if covered == saved {
            return; // already applied, or nothing to restore
        }
        let rva = self.rva;
        let at = mem::exe_base() + rva;
        let name = self.name;
        let current = (self.read)(at);
        match step(covered, saved, current, self.stock, self.ours) {
            Step::Apply => {
                if (self.write)(at, rva, self.stock, self.ours) {
                    self.saved.store(true, Relaxed);
                    log::note(&format!(
                        "{name}: exe+{rva:#x} {:#x}->{:#x}",
                        self.stock, self.ours
                    ));
                }
            }
            Step::LeaveAlone(value) => {
                if !self.skip_logged.swap(true, Relaxed) {
                    log::note(&format!(
                        "{name}: exe+{rva:#x} holds {value:#x}, not stock {:#x}; left alone",
                        self.stock
                    ));
                }
            }
            Step::Restore(Restore::Write) => {
                if (self.write)(at, rva, self.ours, self.stock) {
                    self.saved.store(false, Relaxed);
                    self.restore_warned.store(false, Relaxed);
                    log::note(&format!("{name}: exe+{rva:#x} restored"));
                } else if !self.restore_warned.swap(true, Relaxed) {
                    log::note(&format!(
                        "{name}: exe+{rva:#x} restore write failed; retrying"
                    ));
                }
            }
            Step::Restore(Restore::Release) => {
                self.saved.store(false, Relaxed);
                self.restore_warned.store(false, Relaxed);
                log::note(&format!(
                    "{name}: exe+{rva:#x} changed by something else; left as is"
                ));
            }
            Step::Restore(Restore::Retry) | Step::Idle => {}
        }
    }
}
