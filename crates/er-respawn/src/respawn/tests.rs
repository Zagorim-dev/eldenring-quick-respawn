//! Unit tests of the respawn's pure logic.

use std::collections::HashMap;

use super::*;

const MAX_WAIT: u64 = CAMERA_MAX_WAIT_MS;

fn pose(x: f32, yaw: f32) -> FollowPose {
    FollowPose {
        camera: 1,
        points: [[x, 0.0, 0.0]; 5],
        angles: [0.0, yaw, yaw, 0.0],
    }
}

fn standing(now: u64) -> CameraSettle {
    let mut settle = CameraSettle::new(now);
    settle.get_up = GetUp::Done;
    settle
}

#[test]
fn a_death_is_added_only_when_the_handled_death_left_the_count_unchanged() {
    let handled = Some(DEATH_HANDLED_BIT | 1);
    // The handler skipped the raise.
    assert!(death_uncounted(64, Some(64), handled));
    // The handler raised it.
    assert!(!death_uncounted(64, Some(65), handled));
    // The handler has not run, the count before is unknown, or the reads failed.
    assert!(!death_uncounted(64, Some(64), Some(1)));
    assert!(!death_uncounted(u64::MAX, Some(64), handled));
    assert!(!death_uncounted(u64::MAX, Some(u32::MAX), handled));
    assert!(!death_uncounted(64, None, handled));
    assert!(!death_uncounted(64, Some(64), None));
}

#[test]
fn death_countdown_is_only_the_death_restart_text_effect_with_time_left() {
    let base = 0x1_4000_0000;
    let text = Some(base + TEXT_EFFECT_VTABLE);
    let timer = Some(base + FD4_TIME_VTABLE);
    let event = Some(DEATH_RESTART_EVENT);
    assert!(is_death_countdown(text, timer, event, Some(1.43), base));
    assert!(is_death_countdown(text, timer, event, Some(1.5), base));
    // Already fired (or ended by us), or not a plausible countdown.
    assert!(!is_death_countdown(text, timer, event, Some(0.0), base));
    assert!(!is_death_countdown(text, timer, event, Some(2.0), base));
    assert!(!is_death_countdown(
        text,
        timer,
        event,
        Some(f32::NAN),
        base
    ));
    assert!(!is_death_countdown(text, timer, event, None, base));
    // Another event's text effect, another condition class, or a broken timer.
    assert!(!is_death_countdown(
        text,
        timer,
        Some(4200),
        Some(1.0),
        base
    ));
    assert!(!is_death_countdown(
        Some(base + 0x2a6cf30),
        timer,
        event,
        Some(1.0),
        base
    ));
    assert!(!is_death_countdown(text, Some(0), event, Some(1.0), base));
}

#[test]
fn only_the_talk_entry_of_the_playing_speaker_is_ended() {
    let base = 0x1_4000_0000;
    let env = Some(base + TALK_ENV_VTABLE);
    let malenia = 0x0f00_0000_1130_0034_u64;
    assert!(talk_entry_plays(env, Some(malenia), Some(malenia), base));
    // Another speaker, no line playing, or a broken entry.
    assert!(!talk_entry_plays(
        env,
        Some(malenia + 1),
        Some(malenia),
        base
    ));
    assert!(!talk_entry_plays(env, Some(malenia), Some(u64::MAX), base));
    assert!(!talk_entry_plays(
        env,
        Some(0xffff_ffff),
        Some(0xffff_ffff),
        base
    ));
    assert!(!talk_entry_plays(env, None, Some(malenia), base));
    assert!(!talk_entry_plays(
        Some(0),
        Some(malenia),
        Some(malenia),
        base
    ));
    assert!(!talk_entry_plays(None, Some(malenia), Some(malenia), base));
}

#[test]
fn only_active_built_talk_blocks_are_restarted() {
    // A boss block: active, built, ESD file, 18 entries.
    let malenia = BlockTalk {
        vtable_ok: true,
        state: TALK_BLOCK_ACTIVE,
        built: true,
        has_file: true,
        count: 18,
        entries: 0x7ff4_b5e4_ef80,
    };
    assert!(restartable(malenia));
    // An active block without talk scripts has nothing to free and is rebuilt empty.
    assert!(restartable(BlockTalk {
        count: 0,
        entries: 0,
        ..malenia
    }));
    // Loading, deactivated, never built, no ESD file, broken slot or table: left alone.
    for block in [
        BlockTalk {
            state: 0,
            ..malenia
        },
        BlockTalk {
            state: TALK_BLOCK_DEACTIVATED,
            ..malenia
        },
        BlockTalk {
            built: false,
            ..malenia
        },
        BlockTalk {
            has_file: false,
            ..malenia
        },
        BlockTalk {
            vtable_ok: false,
            ..malenia
        },
        BlockTalk {
            entries: 0,
            ..malenia
        },
        BlockTalk {
            count: TALK_ENTRIES_MAX + 1,
            ..malenia
        },
    ] {
        assert!(!restartable(block), "{block:?}");
    }
}

/// A fake MSVC map node: left, parent, right, color / is-nil bytes, key, value (0x30 bytes).
#[repr(C)]
#[derive(Default)]
struct Node {
    left: usize,
    parent: usize,
    right: usize,
    flags: [u8; 8],
    key: u64,
    value: usize,
}

#[test]
fn grid_talk_map_walk_finds_every_value_and_stops_on_cycles() {
    // Head (nil) <- root 2 with children 1 and 3, as the grid area talk's map of block talks.
    let mut nodes: Vec<Box<Node>> = (0..4).map(|_| Box::default()).collect();
    let addr: Vec<usize> = nodes.iter().map(|n| &**n as *const Node as usize).collect();
    let (head, one, two, three) = (addr[0], addr[1], addr[2], addr[3]);
    nodes[0].flags[1] = 1; // head is nil
    nodes[0].parent = two;
    for (index, (left, right)) in [(head, head), (one, three), (head, head)]
        .iter()
        .enumerate()
    {
        let node = &mut nodes[index + 1];
        node.left = *left;
        node.right = *right;
        node.key = index as u64 + 1;
        node.value = 0x1000 * (index + 1);
    }
    let mut out = [0_usize; 8];
    let found = map_values(head, &mut out);
    let mut values = out[..found].to_vec();
    values.sort_unstable();
    assert_eq!(values, [0x1000, 0x2000, 0x3000]);
    // An empty map (root = head) has no values; a short buffer stops at its length.
    nodes[0].parent = head;
    assert_eq!(map_values(head, &mut out), 0);
    nodes[0].parent = two;
    assert_eq!(map_values(head, &mut out[..2]), 2);
    // A torn tree that points back at itself ends (bounded) instead of looping.
    nodes[3].right = two;
    assert!(map_values(head, &mut out) <= out.len());
}

/// Writes `value` at `offset` of a fake game object.
fn put(object: &mut [u64], offset: usize, value: u64) {
    object[offset / 8] = value;
}

fn addr_of(object: &[u64]) -> usize {
    object.as_ptr() as usize
}

#[test]
fn the_playing_talk_is_found_in_legacy_and_open_world_blocks() {
    let base = 0;
    let speaker = 0x0f00_0000_1130_0034_u64;
    // Two talk instances: another character, then the speaker of the playing line.
    let mut other = vec![0_u64; 0x10];
    put(&mut other, TALK_INS_SPEAKER, speaker + 1);
    let mut boss = vec![0_u64; 0x10];
    put(&mut boss, TALK_INS_SPEAKER, speaker);
    let env = vec![(base + TALK_ENV_VTABLE) as u64; 1];
    let cap = vec![(base + TALK_ESD_CAP_VTABLE) as u64; 1];
    let mut entries = vec![0_u64; 2 * TALK_ENTRY_SIZE / 8];
    for (index, ins) in [&other, &boss].into_iter().enumerate() {
        let entry = index * TALK_ENTRY_SIZE;
        put(&mut entries, entry + TALK_ENTRY_ENV, addr_of(&env) as u64);
        put(&mut entries, entry + TALK_ENTRY_INS, addr_of(ins) as u64);
    }
    let mut block = vec![0_u64; TALK_BLOCK_SIZE / 8];
    put(&mut block, 0, (base + TALK_BLOCK_VTABLE) as u64);
    put(&mut block, TALK_ENTRIES, addr_of(&entries) as u64);
    put(&mut block, TALK_ENTRY_COUNT, 2);
    put(&mut block, TALK_ENTRIES_CAP, addr_of(&cap) as u64);
    // An open-world area talk whose map holds that block.
    let mut nodes: Vec<Box<Node>> = (0..2).map(|_| Box::default()).collect();
    let head = &*nodes[0] as *const Node as usize;
    let node = &*nodes[1] as *const Node as usize;
    nodes[0].flags[1] = 1;
    nodes[0].parent = node;
    nodes[1].left = head;
    nodes[1].right = head;
    nodes[1].value = addr_of(&block);
    let mut area = vec![0_u64; 0x90 / 8];
    put(&mut area, 0, (base + GRID_AREA_TALK_VTABLE) as u64);
    put(&mut area, GRID_AREA_BLOCKS, head as u64);
    // The talk manager: no legacy block (first slot without the vtable), one area talk.
    let mut talk = vec![0_u64; 0x9400 / 8];
    put(&mut talk, TALK_PLAYING, speaker);
    put(&mut talk, TALK_AREAS, addr_of(&area) as u64);
    put(&mut talk, TALK_AREA_COUNT, 1);
    let man = addr_of(&talk);
    assert_eq!(
        playing_talk_ins(base, man),
        Some(addr_of(&boss)),
        "open world"
    );
    // The same block embedded as a legacy block is found there first.
    talk[TALK_BLOCKS / 8..(TALK_BLOCKS + TALK_BLOCK_SIZE) / 8].copy_from_slice(&block);
    put(&mut talk, TALK_AREA_COUNT, 0);
    assert_eq!(
        playing_talk_ins(base, addr_of(&talk)),
        Some(addr_of(&boss)),
        "legacy"
    );
    put(&mut talk, TALK_AREA_COUNT, 1);
    // No line playing, or a speaker no entry has: nothing to end.
    put(&mut talk, TALK_PLAYING, u64::from(u32::MAX));
    assert_eq!(playing_talk_ins(base, man), None);
    put(&mut talk, TALK_PLAYING, speaker + 2);
    assert_eq!(playing_talk_ins(base, man), None);
    // A broken block (wrong vtable) in the area is skipped.
    put(&mut talk, TALK_PLAYING, speaker);
    talk[TALK_BLOCKS / 8] = 0;
    put(&mut block, 0, 0);
    assert_eq!(playing_talk_ins(base, man), None);
}

#[test]
fn camera_requires_a_stable_window_after_the_last_motion() {
    let mut settle = standing(0);
    assert!(!settle.ready(10, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(!settle.ready(110, Some(pose(0.04, 0.0)), MAX_WAIT));
    assert!(!settle.ready(135, Some(pose(0.07, 0.0)), MAX_WAIT));
    assert!(!settle.ready(255, Some(pose(0.07, 0.0)), MAX_WAIT));
    assert!(settle.ready(260, Some(pose(0.07, 0.0)), MAX_WAIT));
}

#[test]
fn slow_catch_up_drift_is_not_still() {
    // A catch-up tail of about 5 mm per 16 ms frame.
    let mut settle = standing(0);
    let mut x = 0.0;
    for frame in 0..40 {
        assert!(
            !settle.ready(frame * 16, Some(pose(x, 0.0)), MAX_WAIT),
            "frame {frame}"
        );
        x += 0.005;
    }
    for frame in 40..60 {
        if settle.ready(frame * 16, Some(pose(x, 0.0)), MAX_WAIT) {
            // The window may start at the last anchor, within 1 cm of the stop.
            assert!(frame * 16 >= 40 * 16 + CAMERA_STILL_MS - 32);
            return;
        }
    }
    panic!("a still camera never settled");
}

#[test]
fn camera_waits_for_the_stand_up_to_finish() {
    let mut settle = CameraSettle::new(0);
    assert!(!settle.track_get_up(10, Some((18_002, 0.033, 0.033))));
    assert_eq!(settle.get_up, GetUp::Waiting);
    for t in (20..400).step_by(20) {
        assert!(!settle.ready(t, Some(pose(0.0, 0.0)), MAX_WAIT));
    }
    assert!(!settle.track_get_up(400, Some((ALIVE_MOTION, 0.5, 2.0))));
    assert_eq!(settle.get_up, GetUp::Playing);
    assert!(!settle.ready(420, Some(pose(0.0, 0.0)), MAX_WAIT));
    // The queue moves on to idle (anim 0) once the stand-up ends.
    assert!(settle.track_get_up(2_000, Some((0, 0.0, 3.0))));
    assert!(!settle.track_get_up(2_010, Some((0, 0.0, 3.0))));
    assert!(!settle.ready(2_010, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(!settle.ready(2_060, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(settle.ready(2_140, Some(pose(0.0, 0.0)), MAX_WAIT));

    let mut ended_in_place = CameraSettle::new(0);
    assert!(ended_in_place.track_get_up(5, Some((ALIVE_MOTION, 2.0, 2.0))));

    // A 20x stand-up that ended before the wait saw it: idle shows instead.
    let mut missed = CameraSettle::new(0);
    assert!(
        !missed.track_get_up(10, Some((0, 0.0, 3.0))),
        "too early to tell"
    );
    assert!(
        !missed.track_get_up(GET_UP_MISSED_MS, Some((18_002, 0.0, 1.0))),
        "still dead"
    );
    assert!(missed.track_get_up(GET_UP_MISSED_MS, Some((0, 0.0, 3.0))));
    assert_eq!(missed.get_up, GetUp::Done);

    let mut never = CameraSettle::new(0);
    assert!(!never.ready(MAX_WAIT - 1, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(never.ready(MAX_WAIT, None, MAX_WAIT));
    assert!(CameraSettle::new(0).ready(0, None, 0), "no wait at all");
}

#[test]
fn camera_rotation_resets_the_window_and_continued_input_is_bounded() {
    let mut settle = standing(0);
    assert!(!settle.ready(10, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(!settle.ready(110, Some(pose(0.0, 0.0)), MAX_WAIT));
    assert!(!settle.ready(150, Some(pose(0.0, 0.25)), MAX_WAIT));
    assert!(!settle.ready(200, None, MAX_WAIT));
    assert!(!settle.ready(MAX_WAIT - 1, Some(pose(0.0, 1.5)), MAX_WAIT));
    assert!(settle.ready(MAX_WAIT, Some(pose(0.0, 2.0)), MAX_WAIT));
    let pi = std::f32::consts::PI;
    assert!(angle_distance(pi - 0.001, -pi + 0.001) < CAMERA_STILL_ANGLE_RAD);
}

#[test]
fn distances_are_squared_euclidean() {
    assert_eq!(distance_sq([0.0; 3], [0.0; 3]), 0.0);
    assert_eq!(distance_sq([1.0, 2.0, 2.0], [0.0; 3]), 9.0);
    assert_eq!(distance_sq([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]), 4.0);
}

#[test]
fn boss_slots_follow_the_verified_layout() {
    assert_eq!(boss_slot_address(0x7ff4_95fe_2220, 0), 0x7ff4_95fe_7e18);
    assert_eq!(boss_slot_address(0x1000, 2), 0x1000 + 0x5bf8 + 0x40);
    assert_eq!(NO_HANDLE, u64::MAX.to_le_bytes());
}

#[test]
fn only_a_noted_boss_is_rebuilt() {
    let noted = [0, 0x7ff4_b203_b290, 0x7ff4_b100_0000];
    assert_eq!(noted_slot(&noted, 0x7ff4_b203_b290), Some(1));
    assert_eq!(noted_slot(&noted, 0x7ff4_b100_0000), Some(2));
    assert_eq!(
        noted_slot(&noted, 0x7ff4_b203_b2a0),
        None,
        "another character"
    );
    assert_eq!(noted_slot(&noted, 0), None, "an empty bar is no character");
    assert_eq!(noted_slot(&[0; 3], 0), None);
}

#[test]
fn event_blocks_are_distinct_and_skip_common_events() {
    let mut blocks = [0; EVENT_BLOCKS_MAX];
    let mut count = 0;
    // Instances of one block mixed with common events (-1).
    for block in [0x0f00_0000, u32::MAX, 0x0f00_0000, 0x3c2a_2500, u32::MAX] {
        count = push_block(&mut blocks, count, block).unwrap();
    }
    assert_eq!(&blocks[..count], &[0x0f00_0000, 0x3c2a_2500]);
    let mut overflow = false;
    for block in 0..EVENT_BLOCKS_MAX as u32 + 4 {
        match push_block(&mut blocks, count, block + 1) {
            Some(next) => count = next,
            None => overflow = true,
        }
    }
    assert_eq!(count, EVENT_BLOCKS_MAX);
    assert!(
        overflow,
        "a block that does not fit is reported, not dropped silently"
    );
    // Known blocks and common events still fit when full.
    assert_eq!(push_block(&mut blocks, count, 1), Some(count));
    assert_eq!(push_block(&mut blocks, count, u32::MAX), Some(count));
}

#[test]
fn event_lists_are_walked_to_their_end_and_bounded() {
    // Two lists of instances (live, pending).
    let mut ptrs = HashMap::new();
    let mut ids = HashMap::new();
    let mut node = |at: usize, next: usize, block: u32| {
        ptrs.insert(at + EMK_EVENT_NEXT, next);
        ids.insert(at + EMK_EVENT_BLOCK, block);
    };
    node(0x100, 0x200, 7);
    node(0x200, 0, u32::MAX);
    node(0x300, 0x400, 9);
    node(0x400, 0, 7);
    ptrs.insert(0x10, 0x100);
    ptrs.insert(0x18, 0x300);
    ptrs.insert(0x20, 0);
    let found = collect_event_blocks(
        [0x10, 0x18],
        |a| ptrs.get(&a).copied(),
        |a| ids.get(&a).copied(),
    );
    assert_eq!(found.ids(), [7, 9]);
    assert!(found.complete());
    // A list that loops on itself stops at the walk bound.
    ptrs.insert(0x200 + EMK_EVENT_NEXT, 0x100);
    let looped = collect_event_blocks(
        [0x10, 0x20],
        |a| ptrs.get(&a).copied(),
        |a| ids.get(&a).copied(),
    );
    assert_eq!(looped.ids(), [7]);
    assert!(looped.truncated && !looped.overflow && !looped.complete());
}

#[test]
fn an_unreadable_event_list_is_reported_partial() {
    let mut ptrs = HashMap::new();
    let mut ids = HashMap::new();
    ptrs.insert(0x10, 0x100);
    ptrs.insert(0x100 + EMK_EVENT_NEXT, 0x200);
    ids.insert(0x100 + EMK_EVENT_BLOCK, 7);
    // Node 0x200 cannot be read: the blocks after it are unknown.
    let broken_node = collect_event_blocks(
        [0x10, 0x10],
        |a| ptrs.get(&a).copied(),
        |a| ids.get(&a).copied(),
    );
    assert_eq!(broken_node.ids(), [7]);
    assert!(broken_node.truncated, "a node that cannot be read");
    ptrs.insert(0x200 + EMK_EVENT_NEXT, 0);
    ids.insert(0x200 + EMK_EVENT_BLOCK, 9);
    let broken_head = collect_event_blocks(
        [0x10, 0x30],
        |a| ptrs.get(&a).copied(),
        |a| ids.get(&a).copied(),
    );
    assert_eq!(broken_head.ids(), [7, 9]);
    assert!(broken_head.truncated, "a head that cannot be read");
}

#[test]
fn reload_counts_the_blocks_it_could_not_restart() {
    let running = [0x3c2a_2500];
    let saved = [
        (0x0f00_0000, false), // ours: restarted
        (0x3c2a_2500, false), // restarted by a load meanwhile: skipped, not stopped
        (0x1000_0000, false), // ours, unusable record: left stopped
        (0x1100_0000, true),  // residual, unusable record: left stopped
        (0x3c2b_2500, false), // ours, unloaded during the reset: nothing to restart
    ];
    let mut restarted = Vec::new();
    let result = restart_blocks(saved, &running, |block| match block {
        0x0f00_0000 => {
            restarted.push(block);
            BlockRecord::Loaded(0x1000)
        }
        0x3c2b_2500 => BlockRecord::Unloaded { record: false },
        _ => BlockRecord::Unusable,
    });
    assert_eq!(restarted, [0x0f00_0000]);
    assert_eq!(
        result,
        Restarted {
            started: 1,
            running: 1,
            first_running: 0x3c2a_2500,
            unloaded: 1,
            first_unloaded: 0x3c2b_2500,
            first_unloaded_why: 1,
            stopped: 2,
            first_stopped: 0x1000_0000,
        }
    );
    // The block named as left stopped is never one that only left the world.
    let result = restart_blocks(
        [(1, false), (2, false), (3, false)],
        &[],
        |block| match block {
            1 => BlockRecord::Unloaded { record: true },
            2 => BlockRecord::Unusable,
            _ => BlockRecord::Loaded(0x1000),
        },
    );
    assert_eq!(
        (
            result.first_unloaded,
            result.first_unloaded_why,
            result.first_stopped
        ),
        (1, 2, 2)
    );
    assert_eq!(
        restart_blocks([], &running, |_| BlockRecord::Unusable),
        Restarted::default(),
        "nothing saved"
    );
}

#[test]
fn a_collision_part_belongs_to_the_block_in_its_high_word() {
    assert_eq!(part_block(0x0b00_0000_0020_00a1), 0x0b00_0000);
    assert_eq!(part_block(0x3c2a_2500_0000_1234), 0x3c2a_2500);
    assert_eq!(part_block(0), 0);
}

#[test]
fn a_part_loads_with_collision_unless_its_map_data_turns_it_off() {
    assert!(wanted_at_load(0, 0));
    assert!(wanted_at_load(0x17, 2));
    assert!(!wanted_at_load(HIT_FILTER_NO_COLLISION, 0));
    assert!(!wanted_at_load(0, 1));
}

#[test]
fn only_the_wanted_bit_changes_and_only_when_it_differs() {
    // A floor a script switched off: wanted again, the other bits kept.
    assert_eq!(reset_state(0x54, true), Some(0x56));
    // A part a script switched on that loads without collision.
    assert_eq!(reset_state(0x77, false), Some(0x75));
    assert_eq!(reset_state(0x77, true), None);
    assert_eq!(reset_state(0x54, false), None);
}

#[test]
fn only_open_world_tiles_larger_than_a_block_use_the_tile_script_pair() {
    assert!(spans_blocks(0x3c0a_0802));
    assert!(spans_blocks(0x3c0b_0912));
    assert!(spans_blocks(0x3d15_1501));
    assert!(!spans_blocks(0x3c2a_2500));
    assert!(!spans_blocks(0x3c2a_2510));
    assert!(!spans_blocks(0x2001_0000));
    assert!(!spans_blocks(0x0f00_0002));
    assert!(!spans_blocks(0x5900_0002));
    assert!(!spans_blocks(u32::MAX));
}

#[test]
fn a_block_without_a_loaded_record_is_unloaded_and_a_foreign_record_is_unusable() {
    let block = 0x3c2a_2500;
    let read = |info, vtable, id, loaded| classify_record(info, vtable, id, loaded, block);
    assert_eq!(
        read(0, false, None, None),
        BlockRecord::Unloaded { record: false }
    );
    assert_eq!(
        read(0x1000, true, Some(block), Some(0)),
        BlockRecord::Unloaded { record: true }
    );
    let codes = [
        BlockRecord::Loaded(0x1000),
        BlockRecord::Unloaded { record: false },
        BlockRecord::Unloaded { record: true },
        BlockRecord::Unusable,
    ]
    .map(BlockRecord::code);
    assert_eq!(codes, [0, 1, 2, 3]);
    assert_eq!(
        read(0x1000, true, Some(block), Some(1)),
        BlockRecord::Loaded(0x1000)
    );
    assert_eq!(
        read(0x1000, false, Some(block), Some(1)),
        BlockRecord::Unusable
    );
    assert_eq!(read(0x1000, true, Some(7), Some(1)), BlockRecord::Unusable);
    assert_eq!(read(0x1000, true, Some(block), None), BlockRecord::Unusable);
}

#[test]
fn an_event_reload_error_keeps_its_count_and_reason() {
    assert_eq!(EventReloadError::Unresolved { stopped: 2 }.detail(), 2);
    assert_eq!(
        EventReloadError::Unreadable { stopped: 3 }.detail(),
        EVENTS_UNREADABLE | 3
    );
}

#[test]
fn reload_skips_only_blocks_restarted_by_someone_else() {
    let running = [0x0f00_0000, 0x3c2a_2500];
    assert!(
        should_reload(0x1000_0000, &running, false),
        "ours, not running"
    );
    assert!(
        !should_reload(0x3c2a_2500, &running, false),
        "running again although our unload left nothing: started by a load"
    );
    assert!(
        should_reload(0x3c2a_2500, &running, true),
        "residual right after our unload: cannot tell, restart"
    );
}

#[test]
fn events_restart_only_on_the_world_they_were_unloaded_from() {
    assert!(same_live_world(0x1000, Some(0x1000)));
    assert!(!same_live_world(0x1000, Some(0x2000)), "new world");
    assert!(!same_live_world(0x1000, None), "no world");
    assert!(!same_live_world(0, Some(0)), "nothing saved");
    assert!(!same_live_world(0, Some(0x1000)), "nothing saved");
}

#[test]
fn a_failed_revive_hands_over_only_in_its_own_world() {
    assert!(may_hand_over(0x1000, Some(0x1000), false));
    assert!(
        !may_hand_over(0x1000, Some(0x2000), false),
        "a new world loaded since the revive"
    );
    assert!(!may_hand_over(0x1000, None, false), "at the title");
    assert!(
        !may_hand_over(0x1000, Some(0x1000), true),
        "replaced once, then a new world at the same address"
    );
    assert!(
        !may_hand_over(0, Some(0x1000), false),
        "no completion world"
    );
}

#[test]
fn only_a_stain_left_out_of_the_world_fails_the_respawn() {
    assert!(!stain_missing(0), "not run");
    assert!(!stain_missing(1), "none recorded");
    assert!(!stain_missing(2), "already present");
    assert!(!stain_missing(3), "restored");
    assert!(stain_missing(4), "the refresh left none");
    assert!(stain_missing(5), "controller unavailable");
}

#[test]
fn stall_watchdog_waits_for_a_long_silence_during_a_respawn() {
    assert!(!stall_rescue_due(false, 60_000, 0), "idle: never");
    assert!(!stall_rescue_due(true, 19_999, 10_000));
    assert!(stall_rescue_due(true, 20_000, 10_000));
    assert!(
        !stall_rescue_due(true, 5, 10),
        "a tick after now is not a stall"
    );
}

#[test]
fn busy_covers_every_phase_of_a_respawn() {
    assert!(!busy(Status::Off, 0, 0), "off");
    assert!(!busy(Status::Armed, 0, 0), "armed, waiting");
    assert!(busy(Status::Reviving, 0, 0), "running");
    assert!(busy(Status::Fading, 0, 0), "fading out");
    assert!(busy(Status::Revived, 2, 0), "plate ours");
    for completion in [WAIT_WORLD, WAIT_ANIMATION, WAIT_CAMERA] {
        assert!(busy(Status::Revived, 0, completion));
    }
    assert!(!busy(Status::Revived, 0, REVIVE_DONE));
    assert!(!busy(Status::Fallback, 0, REVIVE_FAILED));
}

#[test]
fn the_gate_route_skips_the_spawn_id_checks_the_grace_routes_need() {
    // Gate: no spawn id needed on either route (the revive stays in the player's block).
    for (special, entity, special_id) in [(false, 0, 0), (false, u32::MAX, 0), (true, 0, 0)] {
        assert_eq!(route_check(true, special, entity, special_id), None);
    }
    assert_eq!(route_check(false, false, 0, 0), Some(Check::NoSpawnPointId));
    assert_eq!(
        route_check(false, false, u32::MAX, 0),
        Some(Check::NoSpawnPointId),
        "unreadable id"
    );
    assert_eq!(route_check(false, false, 42, 0), None, "spawn-point route");
    assert_eq!(
        route_check(false, true, 0, 0),
        Some(Check::NoRespawnPointId)
    );
    assert_eq!(route_check(false, true, 0, 7), None, "respawn-point route");
}

#[test]
fn a_lost_player_fails_every_wait_phase_and_the_watchdog_all_but_the_camera_wait() {
    for phase in [WAIT_WORLD, WAIT_ANIMATION, WAIT_CAMERA] {
        assert_eq!(
            completion_failure(phase, 0, 0),
            None,
            "phase {phase}: healthy"
        );
        for lost in [
            LOST_WORLD,
            LOST_PLAYER,
            LOST_DATA,
            LOST_HP,
            LOST_WORLD | LOST_PLAYER,
        ] {
            assert_eq!(
                completion_failure(phase, lost, 0),
                Some(FailStage::PlayerLost),
                "phase {phase}, lost {lost:#x}"
            );
        }
        let late = completion_failure(phase, 0, REVIVE_WATCHDOG_MS);
        if phase == WAIT_CAMERA {
            assert_eq!(late, None, "the camera wait finishes at the cover watchdog");
        } else {
            assert_eq!(late, Some(FailStage::ReviveTimeout), "phase {phase}");
        }
        assert_eq!(
            completion_failure(phase, LOST_WORLD, REVIVE_WATCHDOG_MS),
            Some(FailStage::PlayerLost),
            "a lost player is named before the timeout"
        );
    }
    const { assert!(REVIVE_WATCHDOG_MS < COVER_WATCHDOG_MS) };
}

#[test]
fn every_stored_status_reads_back_and_others_read_as_off() {
    for status in [
        Status::Off,
        Status::Armed,
        Status::Reviving,
        Status::Revived,
        Status::Fading,
        Status::Fallback,
    ] {
        assert_eq!(Status::from_code(status as u32), status);
    }
    assert_eq!(Status::from_code(4), Status::Off, "the removed code");
    assert_eq!(Status::from_code(99), Status::Off);
}

#[test]
fn you_died_upkeep_never_writes_through_a_lost_field() {
    let bits = 0.0_f32.to_bits();
    let stock = 3.8_f32.to_bits();
    assert_eq!(you_died_step(None, Some(bits), bits), YouDiedStep::Skip);
    assert_eq!(you_died_step(Some(0x100), None, bits), YouDiedStep::Skip);
    assert_eq!(
        you_died_step(Some(0x100), Some(bits), bits),
        YouDiedStep::InPlace
    );
    assert_eq!(
        you_died_step(Some(0x100), Some(stock), bits),
        YouDiedStep::Write,
        "a field the game set or reloaded gets our value again"
    );
}

#[test]
fn you_died_restore_puts_back_only_a_value_we_replaced() {
    let ours = 0.0_f32.to_bits();
    let stock = 3.8_f32.to_bits();
    let other = 2.0_f32.to_bits();
    assert!(restore_due(Some(ours), ours, stock), "still ours: put back");
    assert!(
        !restore_due(Some(stock), ours, stock),
        "a param reload already reset it"
    );
    assert!(
        !restore_due(Some(other), ours, stock),
        "another writer changed it since"
    );
    assert!(
        !restore_due(Some(ours), YOU_DIED_UNSET, stock),
        "never written"
    );
    assert!(
        !restore_due(Some(ours), ours, YOU_DIED_UNSET),
        "no earlier value"
    );
    assert!(!restore_due(None, ours, stock), "field lost");
}

#[test]
fn only_a_write_over_someone_elses_value_counts_as_a_reload() {
    let ours = 0.0_f32.to_bits();
    let stock = 3.8_f32.to_bits();
    assert!(
        !write_after_reload(Some(stock), YOU_DIED_UNSET),
        "first write, or the first after our own restore"
    );
    assert!(
        write_after_reload(Some(stock), ours),
        "the game reset our value"
    );
    assert!(
        !write_after_reload(Some(ours), ours),
        "a changed setting replaces our own value"
    );
}

#[test]
fn you_died_param_layout_and_game_thread_cadence() {
    assert_eq!(MENU_COMMON_PARAM_NAME, b"MENU_COMMON_PARAM_ST\0");
    assert_eq!(
        PARAM_HOLDERS + MENU_COMMON_PARAM_INDEX * PARAM_HOLDER_STRIDE,
        0x28b8
    );
    assert!(game_check_due(5, 0), "never checked");
    assert!(!game_check_due(1_500, 1_000));
    assert!(game_check_due(2_000, 1_000));
    assert!(!game_check_due(10, 1_000), "clock behind the last check");
}

#[test]
fn music_counts_as_playing_from_its_flag_bytes() {
    // Calm: all four bytes clear; in a fight (or stuck after a revive): set.
    assert!(!bgm_playing([0, 0, 0, 0]));
    assert!(bgm_playing([1, 1, 1, 1]));
    assert!(bgm_playing([0, 1, 0, 0]));
}

#[test]
fn reveal_starts_when_the_scene_can_show() {
    // Cover: opaque, coming in, or a held clearing still hide the scene (music stops allowed).
    assert!(!reveal_started(true, true, false, false, None), "opaque");
    assert!(
        !reveal_started(true, true, true, true, None),
        "held clearing"
    );
    // An unheld clearing (fast uncover, a released hold) or no cover left: the world shows, and
    // a fight entered now keeps its music.
    assert!(reveal_started(true, true, true, false, None));
    assert!(reveal_started(true, false, false, false, None));
    // Fade plate: black hides, anything less shows; unreadable counts as black.
    assert!(!reveal_started(false, false, false, false, Some(1.0)));
    assert!(reveal_started(false, false, false, false, Some(0.6)));
    assert!(!reveal_started(false, false, false, false, None));
}

#[test]
fn music_holds_the_reveal_until_stopped_or_watchdog() {
    // The decision takes no cover or preset: the fade-plate fallback (no cover drawn) waits too.
    assert!(
        !music_lets_reveal(Some(false), false),
        "music still playing"
    );
    assert!(!music_lets_reveal(None, false), "controller unreadable");
    assert!(music_lets_reveal(Some(true), false));
    assert!(music_lets_reveal(Some(false), true), "watchdog");
    assert!(music_lets_reveal(None, true), "watchdog");
}

#[test]
fn fall_reset_covers_the_constructor_fields() {
    // The constructor zeroes +0x10 (qword), +0x18 (f32), +0x1c (u16) and +0x1e (u8).
    assert_eq!(FALL_STATE + FALL_STATE_FRESH.len(), 0x1f);
    assert!(FALL_STATE_FRESH.iter().all(|&b| b == 0));
}

#[test]
fn the_longest_cover_ends_before_the_watchdogs() {
    let longest_in = Options {
        effect: Effect::GreyFog,
        fog_in_seconds: f32::MAX,
        ..Options::default()
    }
    .resolved()
    .cover_in_seconds;
    assert!((longest_in * 1000.0) as u64 + COVER_SNAP_GRACE_MS < FADE_STEP_WATCHDOG_MS);
    assert!(
        (longest_in * 1000.0) as u64 + COVER_SNAP_GRACE_MS + (MIN_COVER_HOLD.as_millis() as u64)
            < COVER_WATCHDOG_MS
    );
}

fn geometry_reveal_ok(fast: bool, pending: Option<bool>, seen: bool, elapsed: u64) -> bool {
    geometry_release(fast, pending, seen, false, elapsed).is_some()
}

#[test]
fn held_reveal_waits_for_seen_fades_to_drain() {
    // Empty before any fade registered: not yet (unless the grace time passed).
    assert!(!geometry_reveal_ok(
        false,
        Some(false),
        false,
        GEOMETRY_NONE_MS - 1
    ));
    assert_eq!(
        geometry_release(false, Some(false), false, false, GEOMETRY_NONE_MS),
        Some(GeometryRelease::NoneTimeout)
    );
    // Fades seen: wait while pending, go once drained.
    assert!(!geometry_reveal_ok(false, Some(true), true, 3_000));
    assert_eq!(
        geometry_release(false, Some(false), true, false, 700),
        Some(GeometryRelease::Drained)
    );
    // Unreadable header: only the watchdog.
    assert!(!geometry_reveal_ok(false, None, true, 3_000));
    assert_eq!(
        geometry_release(false, None, false, false, COVER_WATCHDOG_MS),
        Some(GeometryRelease::Watchdog)
    );
}

#[test]
fn settled_block_releases_before_the_no_fade_fallback() {
    assert_eq!(
        geometry_release(false, Some(false), false, true, 300),
        Some(GeometryRelease::Settled)
    );
    // Never while fades run or the list is unreadable.
    assert_eq!(geometry_release(false, Some(true), false, true, 300), None);
    assert_eq!(geometry_release(false, None, false, true, 300), None);
    // Seen fades that drained keep their own reason.
    assert_eq!(
        geometry_release(false, Some(false), true, true, 300),
        Some(GeometryRelease::Drained)
    );
}

#[test]
fn hit_tracking_restarts_on_change_or_unreadable() {
    assert_eq!(
        track_hit(NO_HIT, 0, 100, Some(0x8ff0_0c47)),
        (0x8ff0_0c47, 100)
    );
    assert_eq!(
        track_hit(0x8ff0_0c47, 100, 400, Some(0x8ff0_0c47)),
        (0x8ff0_0c47, 100)
    );
    assert_eq!(
        track_hit(0x8ff0_0c47, 100, 400, Some(0x8ff0_13b7)),
        (0x8ff0_13b7, 400)
    );
    assert_eq!(track_hit(0x8ff0_0c47, 100, 400, None), (NO_HIT, 400));
    // Handles with type bits 28..30 set, or none, are not a collision part.
    assert!(hit_is_part(0x8ff0_0c47));
    assert!(!hit_is_part(0x1000_0001));
    assert!(!hit_is_part(NO_HIT));
}

#[test]
fn settle_needs_both_holds() {
    assert_eq!(track_settled(None, 50, Some(true)), Some(50));
    assert_eq!(track_settled(Some(50), 90, Some(true)), Some(50));
    assert_eq!(track_settled(Some(50), 90, Some(false)), None);
    assert_eq!(track_settled(Some(50), 90, None), None);
    let hit = 0x8ff0_0c47;
    assert!(settled_long_enough(hit, 0, Some(0), HIT_STABLE_MS));
    assert!(!settled_long_enough(hit, 1, Some(0), HIT_STABLE_MS));
    assert!(!settled_long_enough(
        hit,
        0,
        Some(HIT_STABLE_MS - SETTLED_MS + 1),
        HIT_STABLE_MS
    ));
    assert!(!settled_long_enough(hit, 0, None, 10_000));
    assert!(!settled_long_enough(NO_HIT, 0, Some(0), 10_000));
}

#[test]
fn group_masks_compare_with_their_applied_copies() {
    let mut masks = [0_u8; 0xc0];
    masks[0x13] = 8;
    masks[0x33] = 8;
    assert!(group_masks_applied(&masks));
    // The second mask (+0x50) changed, its copy (+0x70) not yet.
    masks[0x43] = 4;
    assert!(!group_masks_applied(&masks));
    masks[0x63] = 4;
    assert!(group_masks_applied(&masks));
}

#[test]
fn fast_uncover_does_not_wait_for_geometry_fades() {
    // Fades pending, unregistered or unreadable: the reveal goes on at once.
    assert!(geometry_reveal_ok(true, Some(true), true, 0));
    assert!(geometry_reveal_ok(true, Some(false), false, 0));
    assert!(geometry_reveal_ok(true, None, false, 0));
}

#[test]
fn final_reveal_goes_on_once_the_cover_is_gone() {
    // (covering, held long enough, clearing, showing, watchdog)
    // A short clearing finished during the camera wait.
    assert!(cover_lets_reveal(true, false, false, false, false));
    // Still opaque but not held long enough: wait.
    assert!(!cover_lets_reveal(true, false, false, true, false));
    // Held, clearing, no cover, or the watchdog: go on.
    assert!(cover_lets_reveal(true, true, false, true, false));
    assert!(cover_lets_reveal(true, false, true, true, false));
    assert!(cover_lets_reveal(false, false, false, false, false));
    assert!(cover_lets_reveal(true, false, false, true, true));
}

#[test]
fn death_step_waits_for_the_death_animation_to_end() {
    // Still playing at the step (fast death speed + fast cover): held from when it began.
    assert_eq!(death_animation_hold(true, 0, 5_000), (true, 5_000));
    assert_eq!(death_animation_hold(true, 5_000, 5_300), (true, 5_000));
    // The dead idle (or anything else) lets the step go and forgets the hold.
    assert_eq!(death_animation_hold(false, 5_000, 5_400), (false, 0));
    assert_eq!(death_animation_hold(false, 0, 5_400), (false, 0));
    // A death animation that never ends lets the step go after the bound.
    let limit = 5_000 + DEATH_ANIMATION_HOLD_MAX_MS;
    assert_eq!(death_animation_hold(true, 5_000, limit - 1), (true, 5_000));
    assert_eq!(death_animation_hold(true, 5_000, limit), (false, 5_000));
}

#[test]
fn early_cover_follows_the_letters_of_any_death_animation_at_its_speed() {
    // 4.13 s animation seen 0.13 s in, at 2x: it ends 2.0 s from now; at 1x (or below) 4.0 s.
    assert_eq!(death_end_ms(0.13, 4.13, 2.0), Some(2_000));
    assert_eq!(death_end_ms(0.13, 4.13, 1.0), Some(4_000));
    assert_eq!(death_end_ms(0.13, 4.13, 0.5), Some(4_000));
    // Seen past its end: ends now.
    assert_eq!(death_end_ms(5.0, 4.0, 2.0), Some(0));
    // Unusable animation data: no early cover.
    assert_eq!(death_end_ms(0.0, 0.0, 2.0), None);
    assert_eq!(death_end_ms(f32::NAN, 2.0, 2.0), None);
    assert_eq!(death_end_ms(-1.0, 2.0, 2.0), None);
    assert_eq!(death_end_ms(0.0, 2.0, f32::NAN), None);
    // The cover follows the letters (sound with them), whenever they come.
    let after = 2_000;
    assert!(!early_cover_due(1_000 + after - 1, 1_000, 9_000, after));
    assert!(early_cover_due(1_000 + after, 1_000, 9_000, after));
    // No letters seen: the animation's end instead.
    assert!(!early_cover_due(9_000 + after - 1, 0, 9_000, after));
    assert!(early_cover_due(9_000 + after, 0, 9_000, after));
    // At a fast death speed a 6.67 s death animation lasts 1.67 s.
    assert_eq!(death_end_ms(0.0, 6.67, 4.0), Some(1_667));
    // A "YOU DIED" time of 0 removes the wait; the letters themselves still gate the cover.
    let fast = 0;
    assert!(!early_cover_due(999, 1_000, 9_000, fast));
    assert!(early_cover_due(1_000, 1_000, 9_000, fast));
    assert!(
        early_cover_due(9_000, 0, 9_000, fast),
        "no letters: the animation's end"
    );
    // A garbage animation end never wraps around.
    assert!(!early_cover_due(u64::MAX - 1, 0, u64::MAX, after));
    assert!(!early_cover_orphaned(u64::MAX - 1, u64::MAX, after));
    assert!(early_cover_orphaned(30_000, 1_000, after));
}

#[test]
fn the_orphan_limit_leaves_room_for_the_you_died_time_and_a_whole_talk_line() {
    let end = 5_000;
    for after in [0, 2_000, 10_000] {
        // The latest cover: due only from the animation's end, then a line of the longest wait.
        let latest = end + after + TALK_WAIT_MAX_MS;
        assert!(early_cover_holds_step(true, latest, end, after), "{after}");
        assert!(!early_cover_orphaned(latest, end, after), "{after}");
    }
}

#[test]
fn the_death_step_waits_for_the_you_died_time_and_a_death_speed_alone_is_tracked() {
    // A death is tracked for a "YOU DIED" time, or for a death speed above the game's alone.
    assert!(tracks_deaths(true, 1.0) && tracks_deaths(false, 2.0));
    assert!(!tracks_deaths(false, 1.0));
    // A cover that comes up inside the 1.5 s dead pose ends its rest; a later one has none left.
    assert!(cover_cuts_dead_pose(0) && cover_cuts_dead_pose(1_499));
    assert!(!cover_cuts_dead_pose(1_500) && !cover_cuts_dead_pose(2_000));
    // The death step (letters + ~1.45 s) is held while the cover has not started yet ...
    assert!(early_cover_holds_step(true, 2_450, 1_000, 2_000));
    // ... not once it started (or no death is tracked) ...
    assert!(!early_cover_holds_step(false, 2_450, 1_000, 2_000));
    // ... and never past the orphan limit.
    assert!(!early_cover_holds_step(true, 30_000, 1_000, 2_000));
}

#[test]
fn a_death_without_a_death_animation_still_gets_the_you_died_time() {
    // Dead since 1 000, a 2 s "YOU DIED" time: held until 3 000.
    assert!(untracked_death_holds_step(true, 1_000, 1_000, 2_000));
    assert!(untracked_death_holds_step(true, 1_000, 2_999, 2_000));
    assert!(!untracked_death_holds_step(true, 1_000, 3_000, 2_000));
    // A tracked death has its own hold; no death seen, or a time of 0: no hold.
    assert!(!untracked_death_holds_step(false, 1_000, 1_500, 2_000));
    assert!(!untracked_death_holds_step(true, 0, 1_500, 2_000));
    assert!(!untracked_death_holds_step(true, 1_000, 1_000, 0));
    assert!(!untracked_death_holds_step(true, u64::MAX, u64::MAX, 2_000));
}

#[test]
fn the_death_timed_cover_is_skipped_only_for_a_respawn_point_known_to_be_elsewhere() {
    // The overworld death with the last grace in Stormveil (id 10002952): not in the block.
    assert!(predicts_fallback(Some(0), 10_002_952, Some(false)));
    // Found in the block, or not checkable (block not ready): the death step decides.
    assert!(!predicts_fallback(Some(0), 10_002_952, Some(true)));
    assert!(!predicts_fallback(Some(0), 10_002_952, None));
    // A staged spawn point (another route), an unreadable one, or no id: no prediction.
    assert!(!predicts_fallback(
        Some(1_042_362_950),
        10_002_952,
        Some(false)
    ));
    assert!(!predicts_fallback(None, 10_002_952, Some(false)));
    assert!(!predicts_fallback(Some(0), 0, Some(false)));
}

#[test]
fn the_death_step_waits_for_a_talk_line_with_a_cap() {
    assert!(!hold_for_talk(false, 0, 5_000));
    assert!(!hold_for_talk(false, 1_000, 5_000));
    assert!(hold_for_talk(true, 0, 5_000));
    assert!(hold_for_talk(true, 1_000, 1_000 + TALK_WAIT_MAX_MS - 1));
    assert!(!hold_for_talk(true, 1_000, 1_000 + TALK_WAIT_MAX_MS));
}

#[test]
fn a_raised_speed_is_put_back_only_in_the_live_players_module() {
    let ours = 1.5_f32.to_bits();
    assert!(speed_restore_due(0x1000, Some(0x1000), Some(ours), ours));
    assert!(
        !speed_restore_due(0x1000, Some(0x2000), Some(ours), ours),
        "player replaced by a load"
    );
    assert!(
        !speed_restore_due(0x1000, None, Some(ours), ours),
        "at the title"
    );
    assert!(
        !speed_restore_due(0x1000, Some(0x1000), Some(1.0_f32.to_bits()), ours),
        "the game changed it"
    );
    assert!(!speed_restore_due(0, None, None, ours));
}

#[test]
fn a_failed_revive_waits_out_its_loading_respawn_before_arming_again() {
    assert_eq!(failed_revive_status(true), Some(Status::Fallback));
    assert_eq!(failed_revive_status(false), None, "switched off: ends now");
}

#[test]
fn the_talk_wait_cap_counts_from_the_death_timed_cover_wait() {
    // Between deaths: cleared.
    assert!(talk_wait_ends(false, true));
    // The death-timed cover waits for the line before the death is pending: kept, or the cap
    // would restart every frame.
    assert!(!talk_wait_ends(false, false));
    // The death step's own wait (pending): kept.
    assert!(!talk_wait_ends(true, true));
    assert!(!talk_wait_ends(true, false));
}

#[test]
fn body_centre_projects_through_the_rendered_camera() {
    // Camera at the origin: right +x, up +y, looking down +z.
    let view = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    // Feet 0.9 m below the axis, 4 m ahead: body centre on the axis, scale 3.5 / 4.
    let (ndc, scale) = project_body(&view, [0.0, -SPARK_BODY_M, 4.0], 2.0).unwrap();
    assert!(ndc[0].abs() < 1e-6 && ndc[1].abs() < 1e-6);
    assert!((scale - SPARK_REF_M / 4.0).abs() < 1e-6);
    // 1 m to the right: x = 1 / (4 tan(fov/2) aspect), y unchanged.
    let (ndc, _) = project_body(&view, [1.0, -SPARK_BODY_M, 4.0], 2.0).unwrap();
    assert!((ndc[0] - 1.0 / (4.0 * TAN_HALF_FOV * 2.0)).abs() < 1e-6);
    // Moved camera: its position is subtracted first.
    let mut moved = view;
    moved[3] = [10.0, 0.0, 0.0, 1.0];
    let (ndc, _) = project_body(&moved, [10.0, -SPARK_BODY_M, 4.0], 2.0).unwrap();
    assert!(ndc[0].abs() < 1e-6);
    // Behind or at the camera, or no aspect: nothing.
    assert!(project_body(&view, [0.0, 0.0, -2.0], 2.0).is_none());
    assert!(project_body(&view, [0.0, 0.0, 0.1], 2.0).is_none());
    assert!(project_body(&view, [0.0, 0.0, 4.0], 0.0).is_none());
}

#[test]
fn stain_restore_runs_until_it_has_an_answer_and_refreshes_once() {
    assert!(stain_restore_due(0));
    assert!(stain_restore_due(5));
    for done in [1, 2, 3, 4] {
        assert!(!stain_restore_due(done));
    }
}

#[test]
fn bloodstain_spawns_only_when_recorded_and_missing() {
    assert_eq!(stain_action(0, 0), StainAction::NoneRecorded);
    assert_eq!(stain_action(0, 0x1000), StainAction::NoneRecorded);
    assert_eq!(stain_action(1, 0), StainAction::Spawn);
    assert_eq!(stain_action(1, 0x1000), StainAction::AlreadyPresent);
}

#[test]
fn activation_fade_header_distinguishes_empty_busy_and_invalid() {
    assert_eq!(activation_vector_pending([0, 0, 0]), Some(false));
    assert_eq!(
        activation_vector_pending([0x1000, 0x1000, 0x1020]),
        Some(false)
    );
    assert_eq!(
        activation_vector_pending([0x1000, 0x1010, 0x1020]),
        Some(true)
    );
    assert_eq!(activation_vector_pending([0x1000, 0x0ff8, 0x1020]), None);
    assert_eq!(activation_vector_pending([0x1000, 0x1001, 0x1020]), None);
    assert_eq!(
        activation_vector_pending([0x1000, 0x1000, 0x1000 + 8 * 65_537]),
        None
    );
}

#[test]
fn the_geometry_tree_search_follows_keys_and_is_bounded() {
    // Head 0x10 (nil), root 0x200 (key 5), left 0x100 (key 2), right 0x300 (key 9).
    let mut ptrs = HashMap::new();
    let mut keys = HashMap::new();
    let mut nils = HashMap::new();
    nils.insert(0x10 + 0x19, 1u8);
    ptrs.insert(0x10 + 8, 0x200);
    for (at, key, left, right) in [
        (0x200, 5, 0x100, 0x300),
        (0x100, 2, 0x10, 0x10),
        (0x300, 9, 0x10, 0x10),
    ] {
        ptrs.insert(at, left);
        ptrs.insert(at + 0x10, right);
        ptrs.insert(at + 0x28, at + 0xff);
        keys.insert(at + 0x20, key);
        nils.insert(at + 0x19, 0u8);
    }
    let find = |block, ptrs: &HashMap<usize, usize>| {
        find_in_tree(
            0x10,
            block,
            |a| ptrs.get(&a).copied(),
            |a| keys.get(&a).copied(),
            |a| nils.get(&a).copied(),
        )
    };
    assert_eq!(find(5, &ptrs), Some(0x2ff));
    assert_eq!(find(2, &ptrs), Some(0x1ff));
    assert_eq!(find(9, &ptrs), Some(0x3ff));
    assert_eq!(find(7, &ptrs), None, "reaches the nil head");
    // A cycle (9's right child back to the root) is cut by the depth bound.
    let mut looped = ptrs.clone();
    looped.insert(0x300 + 0x10, 0x200);
    assert_eq!(find(11, &looped), None);
}

#[test]
fn hp_bar_timer_is_hidden_only_when_it_shows_the_bar() {
    assert_eq!(HP_BAR_TIMER, 0x4e84);
    assert!(hp_bar_shown(2.0) && hp_bar_shown(0.01));
    assert!(!hp_bar_shown(0.0) && !hp_bar_shown(-171.6) && !hp_bar_shown(HP_BAR_HIDDEN));
    assert!(!hp_bar_shown(f32::NAN) && !hp_bar_shown(f32::INFINITY) && !hp_bar_shown(1e9));
}

#[test]
fn boss_hud_cleanup_precedes_reveal_by_a_present() {
    assert!(!boss_hud_reveal_ready(WAIT_WORLD, 10, 11));
    assert!(!boss_hud_reveal_ready(WAIT_ANIMATION, 10, 10));
    assert!(boss_hud_reveal_ready(WAIT_ANIMATION, 10, 11));
    assert!(boss_hud_reveal_ready(WAIT_CAMERA, u32::MAX, 0));
}

#[test]
fn the_banner_closes_once_covered_and_stays_closed_through_the_uncover() {
    // Fade-in (phase 1) with the cover not yet opaque: the letters are still wanted.
    assert!(!banner_close_due(0, false));
    assert!(!banner_close_due(1, false));
    // An opaque cover closes it even before the black phase.
    assert!(banner_close_due(1, true));
    // Black phase (2) and the plate's clearing (3): closed whatever the cover reports.
    assert!(banner_close_due(2, false));
    assert!(banner_close_due(3, false));
}

#[test]
fn the_banner_clip_list_is_distinct_and_fits_the_proxy() {
    let mut clips = TEXT_EFFECT_CLIPS.to_vec();
    clips.sort_unstable();
    clips.dedup();
    assert_eq!(
        clips.len(),
        TEXT_EFFECT_CLIPS.len(),
        "each clip hidden once"
    );
    assert!(clips.iter().all(|&clip| clip > 0), "row 0 has no clip");
    const { assert!(PROXY_VALUE_TYPE + 4 <= SCENE_OBJ_PROXY_SIZE) };
}

#[test]
fn the_plate_is_taken_only_in_a_known_state() {
    assert!(
        plate_accepts(false, Some(0.0), Some(0.0), true),
        "idle, clear"
    );
    assert!(!plate_accepts(false, Some(0.0), Some(0.0), false), "fading");
    assert!(
        !plate_accepts(false, Some(1.0), Some(0.0), true),
        "heading black"
    );
    assert!(
        plate_accepts(true, Some(1.0), Some(0.5), false),
        "choice drawn"
    );
    assert!(
        !plate_accepts(true, Some(0.0), Some(0.5), true),
        "choice, clear"
    );
    assert!(!plate_accepts(true, Some(1.0), None, true), "unreadable");
    assert_eq!(plate_seconds(Some(1.0), true, 0.12), 0.0, "already black");
    assert_eq!(
        plate_seconds(Some(0.0), true, 0.12),
        PLATE_UNDER_COVER_SECONDS
    );
    assert_eq!(plate_seconds(Some(0.0), false, 0.12), 0.12);
}

#[test]
fn the_fade_is_cancelled_when_the_game_moves_on() {
    assert_eq!(fade_cancel_reasons(true, true, true, 0), 0);
    assert_eq!(fade_cancel_reasons(false, true, true, 0), FADE_NOT_PENDING);
    assert_eq!(fade_cancel_reasons(true, false, true, 0), FADE_STEP_CHANGED);
    assert_eq!(fade_cancel_reasons(true, true, false, 0), FADE_PLATE_LOST);
    assert_eq!(
        fade_cancel_reasons(true, true, true, FADE_STEP_WATCHDOG_MS),
        FADE_STEP_TIMEOUT
    );
}

#[test]
fn a_pending_load_with_a_living_player_is_a_warp_not_a_death() {
    assert!(load_is_warp(Some(1900)));
    assert!(load_is_warp(Some(1)));
    assert!(!load_is_warp(Some(0)));
    assert!(!load_is_warp(Some(-5)));
    assert!(!load_is_warp(None));
}

#[test]
fn the_plate_snaps_black_just_before_the_cover_is_opaque() {
    assert!(plate_snap_due(true, None, 0, 0.55), "opaque");
    assert!(!plate_snap_due(false, Some(0.5), 0, 0.55));
    assert!(plate_snap_due(false, Some(PLATE_SNAP_PROGRESS), 0, 0.55));
    assert!(!plate_snap_due(false, None, 699, 0.55));
    assert!(plate_snap_due(false, None, 700, 0.55), "fade-in plus grace");
}

#[test]
fn revive_flags_name_each_missing_one() {
    assert_eq!(missing_flags_of(Some(4), Some(1), Some(1), Some(3)), 0);
    assert_eq!(missing_flags_of(Some(4), Some(1), Some(1), Some(0xff)), 0);
    assert_eq!(missing_flags_of(Some(0), Some(1), Some(1), Some(3)), 1);
    assert_eq!(missing_flags_of(Some(4), Some(0), Some(1), Some(3)), 2);
    assert_eq!(missing_flags_of(Some(4), Some(1), None, Some(3)), 4);
    assert_eq!(missing_flags_of(Some(4), Some(1), Some(1), Some(1)), 8);
    assert_eq!(missing_flags_of(None, None, None, None), 0xf);
}

#[test]
fn an_unset_spawn_point_matches_no_spawn_point() {
    assert!(entity_staged(Some(7), 7));
    assert!(entity_staged(Some(u32::MAX), 0));
    assert!(!entity_staged(Some(u32::MAX), 7));
    assert!(!entity_staged(Some(8), 7));
    assert!(!entity_staged(None, 0));
}

#[test]
fn storage_replenish_runs_only_during_a_death_warp_with_player_data() {
    assert!(should_replenish(Some(1), Some(0x7ff4_0000_1000)));
    assert!(!should_replenish(Some(0), Some(0x7ff4_0000_1000)));
    assert!(!should_replenish(None, Some(0x7ff4_0000_1000)));
    assert!(!should_replenish(Some(1), None));
    assert!(!should_replenish(Some(1), Some(0)));
}

#[test]
fn a_completed_revive_clears_only_a_set_spawn_point_without_a_pending_load() {
    assert!(should_clear_spawn_point(Some(0), Some(0x3eab_9044)));
    assert!(!should_clear_spawn_point(Some(1), Some(7)));
    assert!(!should_clear_spawn_point(Some(0), Some(0)));
    assert!(!should_clear_spawn_point(None, Some(7)));
    assert!(!should_clear_spawn_point(Some(0), None));
}

#[test]
fn poses_are_checked_exactly() {
    let point = [1.0, 2.0, 3.0, 1.0];
    let yaw = [0.0, 1.2, 0.0, 0.0];
    assert!(generic_pose_ok(&point, &yaw));
    assert!(!generic_pose_ok(&[1.0, 2.0, 3.0, 0.0], &yaw), "not a point");
    assert!(!generic_pose_ok(&point, &[0.0, 1.2, 0.0, 1.0]), "not a yaw");
    assert!(!generic_pose_ok(&[f32::NAN, 2.0, 3.0, 1.0], &yaw));
    assert!(same_origin([1.0, 2.0, 3.0], [1.0, 2.0, 3.0005]));
    assert!(!same_origin([1.0, 2.0, 3.0], [1.0, 2.0, 3.01]));
}

#[test]
fn every_check_decodes_to_itself_and_has_its_own_label() {
    // `ALL` (the decoder's list) must have every code once, so none logs as "unknown".
    for (index, check) in Check::ALL.into_iter().enumerate() {
        assert_eq!(Check::from_code(check.code()), Some(check), "{check:?}");
        assert_eq!(Ineligible::label(check.code()), check.label());
        for other in &Check::ALL[index + 1..] {
            assert_ne!(check.code(), other.code(), "{check:?} {other:?}");
            assert_ne!(check.label(), other.label(), "{check:?} {other:?}");
        }
    }
    let decoded = (0..=255).filter(|&code| Check::from_code(code).is_some());
    assert_eq!(decoded.count(), Check::ALL.len(), "no other code decodes");
    assert_eq!(
        Ineligible::label(Check::ReviveFlags.code() | 0x9 << 8),
        "revive flags not pending"
    );
    assert_eq!(Ineligible::label(99), "unknown");
    assert_eq!(placement_code(Check::SpawnPointNotFound), 1);
    assert_eq!(placement_code(Check::InvalidPose), 2);
    assert_eq!(placement_code(Check::GateNotPlaced), 2);
}

#[test]
fn decline_labels_cover_every_reason() {
    for reason in [
        Decline::NotEligible,
        Decline::SpawnCheck,
        Decline::FadeBusy,
        Decline::Interrupted,
        Decline::ReviveFailed,
    ] {
        assert_ne!(Decline::label(reason as u32), "none");
    }
    assert_eq!(Decline::label(0), "none");
}

fn instruction(bank: u32, id: u32, args: &[u8]) -> Instruction {
    let mut padded = [0; 12];
    padded
        .iter_mut()
        .zip(args)
        .for_each(|(slot, byte)| *slot = *byte);
    Instruction {
        bank,
        id,
        args: padded,
    }
}

fn change_weather(kind: u8) -> Instruction {
    instruction(2003, 68, &[kind, 0, 0, 0, 0, 0, 0x80, 0xbf, 0])
}

fn lot_wait(group: u8, state: u8) -> Instruction {
    // Weather lot 3021.
    instruction(3, 37, &[group, 0, 0, 0, 0xcd, 0x0b, 0, 0, state])
}

const PAUSE: (u32, u32) = (1001, 0);

#[test]
fn the_lot_event_holds_the_weather_it_forced_while_it_waits_for_the_lot_to_end() {
    let pause = instruction(PAUSE.0, PAUSE.1, &[0, 0, 0x80, 0x3f]);
    assert_eq!(
        lot_force(&[change_weather(9), pause, lot_wait(0, 0)]),
        Some(9)
    );
    // Waiting for a lot to start, or in a condition group, holds no force.
    assert_eq!(lot_force(&[change_weather(9), pause, lot_wait(0, 1)]), None);
    assert_eq!(
        lot_force(&[change_weather(9), pause, lot_wait(243, 0)]),
        None
    );
    // A wait after a clear, or with no force since the last label.
    assert_eq!(
        lot_force(&[change_weather(255), pause, lot_wait(0, 0)]),
        None
    );
    let label = instruction(1014, 1, &[]);
    assert_eq!(lot_force(&[change_weather(9), label, lot_wait(0, 0)]), None);
    assert_eq!(lot_force(&[pause, pause, pause]), None);
    assert_eq!(lot_force(&[]), None);
}

#[test]
fn weather_types_map_to_the_ids_the_change_weather_command_uses() {
    assert_eq!(weather_type_id(7), 11);
    assert_eq!(weather_type_id(9), 31);
    assert_eq!(weather_type_id(0), 0);
    assert_eq!(weather_type_id(15), 52);
    assert_eq!(weather_type_id(16), 81);
    assert_eq!(weather_type_id(23), 88);
    // Unknown types give 0, as the game's mapper does.
    assert_eq!(weather_type_id(13), 0);
    assert_eq!(weather_type_id(24), 0);
}

#[test]
fn the_weather_request_leaves_what_a_load_would() {
    // The gaol's force over a lot weather: the lot's weather, forced.
    assert_eq!(weather_request(true, 11, Some(31)), Some(31));
    // Already that.
    assert_eq!(weather_request(true, 31, Some(31)), None);
    // Unforced while the lot event holds a force: forced again, as the restarted event would.
    assert_eq!(weather_request(false, 31, Some(31)), Some(31));
    // A force with no lot behind it ends; no force, nothing to do.
    assert_eq!(weather_request(true, 11, None), Some(WEATHER_CLEAR));
    assert_eq!(weather_request(false, 20, None), None);
}

#[test]
fn a_skipped_weather_reset_is_logged_apart_from_one_not_needed() {
    assert_eq!(WeatherAction::Unchanged.code(), (0, 0));
    assert_eq!(WeatherAction::Cleared.code(), (1, 0));
    assert_eq!(WeatherAction::Forced(31).code(), (2, 31));
    assert_eq!(WeatherAction::Skipped.code(), (3, 0));
    assert_eq!(WeatherAction::Missing.code(), (4, 0));
}

#[test]
fn only_characters_of_restarting_blocks_get_their_standby_reset() {
    let restarting = [0x3c2a_2400, 0x3c2a_2500];
    assert!(standby_resets(&restarting, Some(0x3c2a_2400)));
    // A block whose scripts keep running keeps its characters' flags.
    assert!(!standby_resets(&restarting, Some(0x3cff_ff55)));
    // An unreadable block, or nothing to restart, changes nothing.
    assert!(!standby_resets(&restarting, None));
    assert!(!standby_resets(&[], Some(0x3c2a_2400)));
}

#[test]
fn a_chr_set_table_yields_its_characters_and_skips_empty_slots() {
    let mut table = vec![0u8; 4 * 16];
    table[..8].copy_from_slice(&0x1000usize.to_le_bytes());
    table[8..16].copy_from_slice(&0xdeadusize.to_le_bytes()); // second field of the entry
    table[32..40].copy_from_slice(&0x2000usize.to_le_bytes());
    assert_eq!(set_characters(&table).collect::<Vec<_>>(), [0x1000, 0x2000]);
    // A trailing partial entry is ignored.
    assert_eq!(set_characters(&table[..20]).collect::<Vec<_>>(), [0x1000]);
}

#[test]
fn only_the_standby_ended_bit_is_cleared() {
    assert_eq!(standby_cleared(0x7), Some(0x3));
    assert_eq!(standby_cleared(0xff_fb), None);
    assert_eq!(standby_cleared(0x4), Some(0));
}
