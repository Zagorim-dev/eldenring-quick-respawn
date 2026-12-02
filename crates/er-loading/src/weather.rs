//! `fast_weather_transitions`: finish a world block's weather fade while the screen is black.
//!
//! Elden Ring 2.7.2.0: the world-geometry manager keeps its blocks in a `std::map`. A blending
//! block with a clear finish flag is told to finish; the flag is cleared again after the load,
//! but only on blocks still in the tree (an unloaded block may be freed and reused).

#[cfg(feature = "devtools")]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use er_patch::{log, mem};

/// Static slot of the world-geometry manager.
pub(crate) const WORLD_GEOM_SLOT_RVA: usize = 0x3d70c38;
/// Manager field: the tree's head node.
const MAP_HEAD: usize = 0x20;
/// Tree node: links, nil marker byte, key (block id), value (block).
const NODE_LEFT: usize = 0;
const NODE_PARENT: usize = 8;
const NODE_RIGHT: usize = 0x10;
const NODE_NIL: usize = 0x19;
const NODE_KEY: usize = 0x20;
const NODE_VALUE: usize = 0x28;
/// Block fields: fade state (u32, 3 = blending) and finish flag (u8).
const FADE_STATE: usize = 0x230;
const FADE_FINISH: usize = 0x236;
const FADE_BLENDING: u32 = 3;
/// Bound on the tree walk: a corrupt or concurrently edited tree cannot loop forever.
const MAX_NODES: usize = 16384;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// Blocks finished while black.
#[cfg(feature = "devtools")]
static FINISHED: AtomicU64 = AtomicU64::new(0);
/// Blocks whose finish flag we set: (block id, block address).
static SET: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

pub(crate) fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

/// Usable after a panic of the polling thread: the entries are plain pairs.
fn flagged() -> MutexGuard<'static, Vec<(u32, usize)>> {
    SET.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether finish flags we set still wait to be cleared.
pub(crate) fn pending() -> bool {
    !flagged().is_empty()
}

pub(crate) fn enable() {
    ENABLED.store(true, Relaxed);
}

/// Waits up to 100 ms for the flags we set to be cleared.
pub(crate) fn disable() -> Result<(), String> {
    ENABLED.store(false, Relaxed);
    for _ in 0..50 {
        if !pending() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Err("fast_weather_transitions: weather flags could not be restored".into())
}

#[cfg(feature = "devtools")]
pub(crate) fn status() -> String {
    format!(
        "fast_weather_transitions on={} finished={}",
        enabled(),
        FINISHED.load(Relaxed)
    )
}

/// Ok when the manager slot is readable.
pub(crate) fn preflight() -> Result<(), String> {
    mem::read::<usize>(mem::exe_base() + WORLD_GEOM_SLOT_RVA)
        .ok_or("world geometry manager slot is unreadable")?;
    Ok(())
}

/// In-order (key, value) pairs of the block tree; None when a read fails or the walk exceeds
/// `MAX_NODES` steps.
fn walk_tree(
    head: usize,
    read_ptr: impl Fn(usize) -> Option<usize>,
    read_u32: impl Fn(usize) -> Option<u32>,
    read_u8: impl Fn(usize) -> Option<u8>,
) -> Option<Vec<(u32, usize)>> {
    let is_node = |p: usize| p != 0 && read_u8(p + NODE_NIL) == Some(0);
    let mut node = read_ptr(head + NODE_LEFT)?;
    let mut out = Vec::new();
    let mut steps = 0;
    let mut step = || {
        steps += 1;
        (steps <= MAX_NODES).then_some(())
    };
    while node != head && node != 0 {
        step()?;
        out.push((read_u32(node + NODE_KEY)?, read_ptr(node + NODE_VALUE)?));
        let right = read_ptr(node + NODE_RIGHT)?;
        if is_node(right) {
            // Successor: leftmost node of the right subtree.
            node = right;
            loop {
                let left = read_ptr(node + NODE_LEFT)?;
                if !is_node(left) {
                    break;
                }
                step()?;
                node = left;
            }
        } else {
            // Successor: first ancestor reached from a left child.
            let mut parent = read_ptr(node + NODE_PARENT)?;
            while is_node(parent) && node == read_ptr(parent + NODE_RIGHT)? {
                step()?;
                node = parent;
                parent = read_ptr(node + NODE_PARENT)?;
            }
            node = parent;
        }
    }
    Some(out)
}

/// Blocks currently in the manager's tree.
fn blocks() -> Option<Vec<(u32, usize)>> {
    let man = mem::read::<usize>(mem::exe_base() + WORLD_GEOM_SLOT_RVA)?;
    let head = mem::read::<usize>(man + MAP_HEAD)?;
    walk_tree(head, mem::read, mem::read, mem::read)
}

fn should_finish(
    block: usize,
    already_set: bool,
    fade_state: Option<u32>,
    finish: Option<u8>,
) -> bool {
    block != 0 && !already_set && fade_state == Some(FADE_BLENDING) && finish == Some(0)
}

/// The block address comes from a tree the game edits while we walk it, so it may be stale:
/// `write_data` refuses anything but read-write data pages. A freed block whose heap page is
/// still read-write is not caught.
fn set_finish(block: usize, flag: u8) -> bool {
    mem::write_data(block + FADE_FINISH, &[flag])
}

/// One poll. Polling thread only.
pub(crate) fn drive(covered: bool) {
    let mut set = flagged();
    if !covered {
        if set.is_empty() {
            return;
        }
        let Some(live) = blocks() else {
            return; // tree being edited: retry on the next poll
        };
        set.retain(|&(id, block)| {
            if !live.contains(&(id, block)) {
                log::note(&format!(
                    "fast_weather_transitions: block {id:08x} gone; not restored"
                ));
                return false;
            }
            if mem::read::<u8>(block + FADE_FINISH) != Some(1) {
                return false; // the game finished it itself
            }
            if set_finish(block, 0) {
                log::note(&format!(
                    "fast_weather_transitions: block {id:08x} restored"
                ));
                false
            } else {
                true
            }
        });
        return;
    }
    let Some(blocks) = blocks() else {
        return;
    };
    for (id, block) in blocks {
        let already_set = set.iter().any(|&(_, p)| p == block);
        if !should_finish(
            block,
            already_set,
            mem::read(block + FADE_STATE),
            mem::read(block + FADE_FINISH),
        ) {
            continue;
        }
        if set_finish(block, 1) {
            set.push((id, block));
            #[cfg(feature = "devtools")]
            FINISHED.fetch_add(1, Relaxed);
            log::note(&format!(
                "fast_weather_transitions: block {id:08x} finish while black"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A fake tree in a byte-addressed map: nodes at `id * 0x100`, the head at 0x10.
    struct Tree {
        ptrs: HashMap<usize, usize>,
        u32s: HashMap<usize, u32>,
        u8s: HashMap<usize, u8>,
    }

    const HEAD: usize = 0x10;

    impl Tree {
        fn node(&mut self, at: usize, left: usize, parent: usize, right: usize) {
            self.ptrs.insert(at + NODE_LEFT, left);
            self.ptrs.insert(at + NODE_PARENT, parent);
            self.ptrs.insert(at + NODE_RIGHT, right);
            self.ptrs.insert(at + NODE_VALUE, at + 1);
            self.u32s.insert(at + NODE_KEY, (at / 0x100) as u32);
            self.u8s.insert(at + NODE_NIL, 0);
        }

        /// Balanced tree of keys 1..=7 rooted at 4; leaves point at the head (nil).
        fn seven() -> Self {
            let mut t = Tree {
                ptrs: HashMap::new(),
                u32s: HashMap::new(),
                u8s: HashMap::new(),
            };
            let n = |k: usize| k * 0x100;
            t.u8s.insert(HEAD + NODE_NIL, 1);
            t.ptrs.insert(HEAD + NODE_LEFT, n(1)); // leftmost
            t.node(n(4), n(2), HEAD, n(6));
            t.node(n(2), n(1), n(4), n(3));
            t.node(n(6), n(5), n(4), n(7));
            for (k, parent) in [(1, 2), (3, 2), (5, 6), (7, 6)] {
                t.node(n(k), HEAD, n(parent), HEAD);
            }
            t
        }

        fn walk(&self) -> Option<Vec<(u32, usize)>> {
            walk_tree(
                HEAD,
                |a| self.ptrs.get(&a).copied(),
                |a| self.u32s.get(&a).copied(),
                |a| self.u8s.get(&a).copied(),
            )
        }
    }

    #[test]
    fn the_tree_walk_visits_every_block_in_key_order() {
        let keys: Vec<u32> = Tree::seven().walk().unwrap().iter().map(|e| e.0).collect();
        assert_eq!(keys, [1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn an_unreadable_node_or_a_cycle_ends_the_walk() {
        let mut t = Tree::seven();
        t.ptrs.remove(&(0x500 + NODE_RIGHT));
        assert_eq!(t.walk(), None, "unreadable link");
        let mut t = Tree::seven();
        // 3's right link loops back to 1: the walk must stop at the step bound.
        t.ptrs.insert(0x300 + NODE_RIGHT, 0x100);
        assert_eq!(t.walk(), None, "cycle");
    }

    #[test]
    fn an_empty_tree_has_no_blocks() {
        let mut t = Tree::seven();
        t.ptrs.insert(HEAD + NODE_LEFT, HEAD);
        assert_eq!(t.walk(), Some(vec![]));
    }

    #[test]
    fn a_finish_flag_is_never_written_outside_read_write_data() {
        use windows::Win32::System::Memory::{
            MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_PROTECTION_FLAGS, PAGE_READONLY,
            PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualProtect,
        };
        // SAFETY: one private page, used only by this test and released below.
        let page = unsafe { VirtualAlloc(None, 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
        assert!(!page.is_null());
        let block = page as usize;
        assert!(set_finish(block, 1), "a live block is written");
        assert_eq!(mem::read::<u8>(block + FADE_FINISH), Some(1));
        let mut old = PAGE_PROTECTION_FLAGS(0);
        // SAFETY: this test's own page, made read-only to stand for code or constant data.
        assert!(unsafe { VirtualProtect(page, 4096, PAGE_READONLY, &mut old) }.is_ok());
        assert!(!set_finish(block, 0), "a stale pointer into read-only data");
        assert_eq!(mem::read::<u8>(block + FADE_FINISH), Some(1));
        // SAFETY: release this test's private allocation.
        assert!(unsafe { VirtualFree(page, 0, MEM_RELEASE) }.is_ok());
    }

    #[test]
    fn only_blending_blocks_with_a_clear_flag_are_finished() {
        assert!(should_finish(0x1000, false, Some(3), Some(0)));
        assert!(!should_finish(0, false, Some(3), Some(0)), "null block");
        assert!(
            !should_finish(0x1000, true, Some(3), Some(0)),
            "already ours"
        );
        assert!(
            !should_finish(0x1000, false, Some(2), Some(0)),
            "not blending"
        );
        assert!(!should_finish(0x1000, false, Some(3), Some(1)), "finishing");
        assert!(!should_finish(0x1000, false, None, Some(0)), "unreadable");
    }
}
