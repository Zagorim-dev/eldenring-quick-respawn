//! What a stock map reload would reset and the resident revive must reset itself: HUD, talk and
//! talk scripts, map event scripts and their temporary flags, map collision, battle music, fall
//! state, bosses, weather, sky and standby state, the bloodstain and the death count. Main thread
//! only unless noted.
//!
//! Items the rest of `respawn` uses are `pub(in crate::respawn)` here (`pub(super)` would mean
//! `world` only) and re-exported by name below.

mod bosses;
mod collision;
mod deaths;
mod events;
mod fall;
mod flags;
mod hud;
mod music;
mod scene;
mod stain;
mod talk;
mod talk_scripts;

use super::*;

pub(super) use self::bosses::{
    bosses_noted, bosses_rebuilt, forget_bosses, note_bosses, respawn_check_hook,
};
pub(super) use self::collision::COLLISION_RESET;
pub(super) use self::deaths::{count_uncounted_death, note_deaths};
pub(super) use self::events::{
    EVENT_BLOCK_STOPPED, EVENT_BLOCK_UNLOADED, EVENT_BLOCK_UNLOADED_WHY, EVENT_BLOCKS_UNLOADED,
    EVENT_RESTART, EVENTS_UNREADABLE, emk_system, event_blocks, reload_block_events,
    reload_block_events_on_failure, same_live_world, unload_block_events,
};
pub(super) use self::fall::reset_fall_state;
pub(super) use self::flags::{FLAG_RESET, reset_temporary_flags};
pub(super) use self::hud::{
    banner_close_due, boss_bar_active, boss_bar_handles, clear_boss_bars, close_banner, hide_hp_bar,
};
pub(super) use self::music::{
    RETRY_DIALOG_SOUND_PENDING, boss_music_stopped, clear_retry_dialog_sound, stop_boss_music,
};
pub(super) use self::scene::{SCENE_RESET, reset_scene};
pub(super) use self::stain::{
    recheck_bloodstain, restore_bloodstain, stain_missing, stain_restore_due,
};
pub(super) use self::talk::{
    TALK_WAIT_SINCE, cut_playing_talk, release_orphaned_talk, talk_man, talk_wait_ends,
    wait_for_talk,
};
pub(super) use self::talk_scripts::{
    TALK_BLOCKS_RESTARTED, TALK_SCRIPTS_RESTARTED, restart_talk_scripts,
};

/// Pure decisions, for `respawn/tests.rs`.
#[cfg(test)]
pub(super) use self::{
    bosses::noted_slot,
    collision::{part_block, reset_state, wanted_at_load},
    deaths::death_uncounted,
    events::{
        BlockRecord, EventReloadError, Restarted, classify_record, collect_event_blocks,
        push_block, restart_blocks, should_reload, spans_blocks,
    },
    hud::{boss_slot_address, hp_bar_shown},
    music::bgm_playing,
    scene::{
        Instruction, WeatherAction, lot_force, set_characters, standby_cleared, standby_resets,
        weather_request, weather_type_id,
    },
    stain::{StainAction, stain_action},
    talk::{hold_for_talk, playing_talk_ins, talk_entry_plays},
    talk_scripts::{BlockTalk, map_values, restartable},
};
