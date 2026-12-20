//! Arming the respawn: version and entry-byte checks, hook installation, the cover. Our threads
//! only (never a game thread or the loader lock).

use std::time::Instant;

use super::*;

/// The only executable version whose addresses this crate knows.
const SUPPORTED_VERSION: (u16, u16, u16, u16) = (2, 7, 2, 0);

/// Whether arming must still check the native entries and install the hooks. Once both are in,
/// the entry of `SAVE_SERVICE` holds our jump and would fail its check, so a later arm (resuming
/// after a pause) skips straight to [`rearm`].
pub(super) fn needs_install(death_update_original: usize, save_service_original: usize) -> bool {
    death_update_original == 0 || save_service_original == 0
}

/// Checks every native entry the respawn calls, installs its hooks (both once) and arms it on the
/// game's main thread `main_tid`.
fn arm(main_tid: u32) -> Result<(), String> {
    if main_tid == 0 {
        return Err("game window thread is not ready".into());
    }
    if game_version::exe_version() != Some(SUPPORTED_VERSION) {
        return Err("unsupported executable version".into());
    }
    if AUTO_ENABLED.load(Relaxed)
        || COMPLETION.load(Relaxed) != 0
        || matches!(
            load_status(),
            Status::Armed | Status::Reviving | Status::Fading
        )
        || fade_phase() != FADE_IDLE
    {
        return Err("reset or fade is armed or running".into());
    }
    if needs_install(
        ORIGINAL_DEATH_UPDATE.load(Relaxed),
        ORIGINAL_SAVE_SERVICE.load(Relaxed),
    ) {
        install()?;
    }
    rearm(main_tid);
    Ok(())
}

fn install() -> Result<(), String> {
    for (rva, entry) in [
        (WORLD_RESET, WORLD_RESET_ENTRY),
        (RESET_TEMPORARY_FLAGS, RESET_TEMPORARY_FLAGS_ENTRY),
        (LEAVE_PARTY_MEMBER, LEAVE_PARTY_MEMBER_ENTRY),
        (CHR_BY_HANDLE, CHR_BY_HANDLE_ENTRY),
        (END_TALK, END_TALK_ENTRY),
        (TALK_ENTRY_FREE, TALK_ENTRY_FREE_ENTRY),
        (HEAP_OF, HEAP_OF_ENTRY),
        (TALK_RELEASE_STEP, TALK_RELEASE_STEP_ENTRY),
        (TALK_ACTIVATE_STEP, TALK_ACTIVATE_STEP_ENTRY),
        (TALK_BUILD, TALK_BUILD_ENTRY),
        (TALK_ENTRY_UPDATE, TALK_ENTRY_UPDATE_ENTRY),
        (HOSTILE_TEAM, HOSTILE_TEAM_ENTRY),
        (FULL_RECOVERY, FULL_RECOVERY_ENTRY),
        (STORAGE_REPLENISH, STORAGE_REPLENISH_ENTRY),
        (RESOLVE_REGION, RESOLVE_REGION_ENTRY),
        (PLACE_PLAYER, PLACE_PLAYER_ENTRY),
        (FADE_SET, FADE_SET_ENTRY),
        (BLOODSTAIN_REFRESH, BLOODSTAIN_REFRESH_ENTRY),
        (SET_RETRY_DIALOG_SOUND, SET_RETRY_DIALOG_SOUND_ENTRY),
        (AREA_INFO, AREA_INFO_ENTRY),
        (RESOLVE_SPECIAL, RESOLVE_SPECIAL_ENTRY),
        (READY_CHECK, READY_CHECK_ENTRY),
        (EMK_UNLOAD_BLOCK, EMK_UNLOAD_ENTRY),
        (EMK_LOAD_BLOCK, EMK_LOAD_ENTRY),
        (EMK_UNLOAD_TILE, EMK_TILE_ENTRY),
        (EMK_LOAD_TILE, EMK_TILE_ENTRY),
        (AREA_MSB, AREA_MSB_ENTRY),
        (FIND_MSB_PART, MSB_PART_ENTRY),
        (DROP_MSB_PART, MSB_PART_ENTRY),
        (SAVE_SERVICE, SAVE_SERVICE_ENTRY),
        (SAVE_REQUEST, SAVE_REQUEST_ENTRY),
        (RESTORE_POSE, RESTORE_POSE_ENTRY),
        (IS_PC_POS_SAVE, IS_PC_POS_SAVE_ENTRY),
        (RETRY_PICK, RETRY_PICK_ENTRY),
        (SCENE_CHILD, SCENE_CHILD_ENTRY),
        (SET_VISIBLE, SET_VISIBLE_ENTRY),
        (SCALEFORM_VALUE_DROP, SCALEFORM_VALUE_DROP_ENTRY),
        (SET_WARP_REQUEST, SET_WARP_REQUEST_ENTRY),
        (ADD_DEATHS, ADD_DEATHS_ENTRY),
    ] {
        detour::check_entry(rva, entry)?;
    }
    if ORIGINAL_DEATH_UPDATE.load(Relaxed) == 0 {
        detour::install(
            DEATH_UPDATE,
            DEATH_UPDATE_ENTRY,
            DEATH_UPDATE_STEAL,
            death_update_hook as *const () as usize,
            &ORIGINAL_DEATH_UPDATE,
        )?;
        log::note(&format!(
            "quick respawn: installed death update hook at exe+{DEATH_UPDATE:#x}"
        ));
    }
    if ORIGINAL_SAVE_SERVICE.load(Relaxed) == 0 {
        detour::install(
            SAVE_SERVICE,
            SAVE_SERVICE_ENTRY,
            SAVE_SERVICE_STEAL,
            save_service_hook as *const () as usize,
            &ORIGINAL_SAVE_SERVICE,
        )?;
        log::note(&format!(
            "quick respawn: installed save service hook at exe+{SAVE_SERVICE:#x}"
        ));
    }
    if ORIGINAL_RESPAWN_CHECK.load(Relaxed) == 0 {
        // Optional: without it, some bosses keep their fight state after a respawn.
        match detour::install(
            RESPAWN_CHECK,
            RESPAWN_CHECK_ENTRY,
            RESPAWN_CHECK_STEAL,
            respawn_check_hook as *const () as usize,
            &ORIGINAL_RESPAWN_CHECK,
        ) {
            Ok(_) => log::note(&format!(
                "quick respawn: installed respawn check hook at exe+{RESPAWN_CHECK:#x}"
            )),
            Err(error) => log::note(&format!(
                "quick respawn: boss reset unavailable ({error}); some bosses keep their buffs \
                 and phase after a respawn"
            )),
        }
    }
    Ok(())
}

/// Arms the installed respawn on `main_tid`: the first enable and every resume after a pause.
fn rearm(main_tid: u32) {
    START.get_or_init(Instant::now);
    start_watchdog();
    MAIN_TID.store(main_tid, Relaxed);
    AUTO_ENABLED.store(true, Relaxed);
    // With `boss_only` the game thread sets it while a boss bar is up (`maintain`).
    if !BOSS_ONLY.load(Relaxed) {
        apply_you_died(mem::exe_base());
    }
    if look().is_some()
        && let Err(error) = cover::install()
    {
        log::note(&format!(
            "quick respawn: cover unavailable ({error}); using the black fade"
        ));
    }
    reset_transaction();
    set_status(Status::Armed);
}

/// Enables the automatic respawn on the game's main thread `thread_id` (the game window's
/// thread). Call from one of the caller's own threads, after [`configure`] and
/// [`set_cover_observer`](crate::set_cover_observer) if used. Fails without changing anything on
/// another executable version or when any checked code differs.
pub fn enable_on_thread(thread_id: u32) -> Result<(), String> {
    if AUTO_ENABLED.load(Relaxed) && MAIN_TID.load(Relaxed) == thread_id {
        return Ok(());
    }
    arm(thread_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_arm_skips_the_entry_checks_once_both_hooks_are_in() {
        assert!(needs_install(0, 0), "first arm");
        assert!(needs_install(0x1000, 0), "save service hook missing");
        assert!(needs_install(0, 0x2000), "death update hook missing");
        assert!(!needs_install(0x1000, 0x2000), "resume after a pause");
    }
}
