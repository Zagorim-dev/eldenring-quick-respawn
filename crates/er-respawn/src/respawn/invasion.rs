//! NPC party members (invaders and summoned helpers) leave during a resident death.
//! `PartyMemberInfo` survives `WORLD_RESET`, so each NPC participant must leave through the game's
//! own party routine first, as the stock session teardown makes them.

use super::*;

const PARTY_VTABLE: usize = 0x2b38ea0;
const PARTY_FRIENDLY_COUNT: usize = 0x8;
const PARTY_HOSTILE_COUNT: usize = 0xc;
const PARTY_NPC_VISITOR_STATE: usize = 0x174;
const PARTY_MEMBER_FIRST: usize = 0x28;
const PARTY_MEMBER_SIZE: usize = 0x30;
const PARTY_MEMBER_KIND: usize = 0x8;
const PARTY_MEMBER_TEAM: usize = 0x20;
const MEMBER_COUNT: usize = 6;
const NPC_KIND: u32 = 2;

/// The vtable-checked party object.
fn party(base: usize, game_man: usize) -> Option<usize> {
    let party = mem::read::<usize>(game_man + GAME_MAN_PARTY).filter(|&p| p != 0)?;
    (mem::read::<usize>(party) == Some(base + PARTY_VTABLE)).then_some(party)
}

/// (friendly, hostile).
fn party_counts(party: usize) -> Option<(u32, u32)> {
    Some((
        mem::read::<u32>(party + PARTY_FRIENDLY_COUNT)?,
        mem::read::<u32>(party + PARTY_HOSTILE_COUNT)?,
    ))
}

/// Party state that needs the stock loading teardown: an NPC-world visit (the player must return
/// to their own world), or members this module cannot account for.
pub(super) fn stock_party_death_required(base: usize, game_man: usize) -> Result<(), Check> {
    let party = party(base, game_man).ok_or(Check::PartyState)?;
    if mem::read::<u32>(party + PARTY_NPC_VISITOR_STATE).ok_or(Check::PartyState)? != 0 {
        return Err(Check::VisitingWorld);
    }
    // A summon still arriving would join the party after the revive (the request outlives it);
    // the stock load drops the request. An unreadable sign manager does not decline every death.
    if pending_summons(base).unwrap_or(0) != 0 {
        return Err(Check::SummonArriving);
    }
    npc_members(base, game_man).ok_or(Check::PartyMember)?;
    Ok(())
}

/// Summon requests waiting for their arrival delay in the vtable-checked `SosSignMan`.
fn pending_summons(base: usize) -> Option<u64> {
    let event_man = event_man(base)?;
    let ctrl = mem::read::<usize>(event_man + EVENT_SOS_SIGN_CTRL)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + SOS_SIGN_CTRL_VTABLE))?;
    let sign_man = mem::read::<usize>(ctrl + SOS_CTRL_SIGN_MAN)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + SOS_SIGN_MAN_VTABLE))?;
    mem::read::<u64>(sign_man + SOS_PENDING_SUMMONS)
}

/// Every friendly and every hostile participant is an NPC this module will make leave.
fn npc_counts_match(found: (usize, usize), counts: (u32, u32)) -> bool {
    found.0 == counts.0 as usize && found.1 == counts.1 as usize
}

/// Every NPC party member (helper or invader). `None` when they do not account for the party's
/// counts (another kind of participant): the caller must leave the death to stock loading.
fn npc_members(base: usize, game_man: usize) -> Option<NpcMembers> {
    let party = party(base, game_man)?;
    let counts = party_counts(party)?;
    let mut ids = [0; MEMBER_COUNT];
    let (mut len, mut friendly, mut hostile) = (0, 0, 0);
    type IsHostile = unsafe extern "system" fn(*const u32) -> u8;
    // SAFETY: `HOSTILE_TEAM` is a game function with this signature, checked at arming.
    let is_hostile: IsHostile = unsafe { std::mem::transmute(base + HOSTILE_TEAM) };
    for slot in 0..MEMBER_COUNT {
        let member = party + PARTY_MEMBER_FIRST + slot * PARTY_MEMBER_SIZE;
        let id = mem::read::<u64>(member)?;
        if id as u32 == u32::MAX {
            continue;
        }
        if mem::read::<u32>(member + PARTY_MEMBER_KIND)? != NPC_KIND {
            continue;
        }
        let team = mem::read::<u32>(member + PARTY_MEMBER_TEAM)?;
        // SAFETY: the checked team classifier; the pointer is a readable local value.
        if unsafe { is_hostile(&team) } != 0 {
            hostile += 1;
        } else {
            friendly += 1;
        }
        ids[len] = id;
        len += 1;
    }
    npc_counts_match((friendly, hostile), counts).then_some(NpcMembers {
        ids,
        len,
        helpers: friendly as u32,
        invaders: hostile as u32,
    })
}

struct NpcMembers {
    ids: [u64; MEMBER_COUNT],
    len: usize,
    helpers: u32,
    invaders: u32,
}

/// Makes every NPC party member leave with the routine the stock session teardown calls for each
/// departing participant. Run as the fade begins (so the map scripts see the departure) and again
/// before the world reset; true once both counts are 0.
pub(super) fn leave_npc_members(base: usize, game_man: usize) -> bool {
    let Some(NpcMembers {
        ids,
        len,
        helpers,
        invaders,
    }) = npc_members(base, game_man)
    else {
        return false;
    };
    let Some(party) = party(base, game_man) else {
        return false;
    };
    type Leave = unsafe extern "system" fn(usize, u64, u32) -> usize;
    // SAFETY: `LEAVE_PARTY_MEMBER` is the game's `LeavePartyMember`, checked at arming.
    let leave: Leave = unsafe { std::mem::transmute(base + LEAVE_PARTY_MEMBER) };
    for id in ids.into_iter().take(len) {
        // Resolved before the leave, which frees the participant record.
        let chr = npc_character(base, id);
        // SAFETY: main game thread, validated PartyMemberInfo and participant ID. Stock callers
        // pass reason 0 for NPC departures.
        if unsafe { leave(party, id, 0) } == 0 {
            return false;
        }
        if chr.is_some_and(|chr| send_home(base, chr)) {
            NPC_SENT_HOME.fetch_add(1, Relaxed);
        }
    }
    NPC_HELPERS_LEFT.fetch_add(helpers, Relaxed);
    NPC_INVADERS_LEFT.fetch_add(invaders, Relaxed);
    party_counts(party) == Some((0, 0))
}

/// The NPC participant's character (`PlayerIns`), as `LeavePartyMember` resolves it.
fn npc_character(base: usize, id: u64) -> Option<usize> {
    let world = world(base)?;
    type Lookup = unsafe extern "system" fn(usize, *const u64) -> usize;
    // SAFETY: the checked entry; main game thread with the live WorldChrMan, as the game's own
    // `LeavePartyMember` calls it. It only searches the sets.
    let chr = unsafe { std::mem::transmute::<usize, Lookup>(base + CHR_BY_HANDLE)(world, &id) };
    (chr != 0 && places_with_stock(base, chr)).then_some(chr)
}

/// A home position the placement accepts: finite and a point (w = 1).
pub(super) fn home_ok(home: &[f32; 4]) -> bool {
    home.iter().all(|v| v.is_finite()) && (home[3] - 1.0).abs() < 1e-3
}

/// Puts a departed NPC's map character back at its home position, as a map load recreates it:
/// its map scripts (the summon sign's waits for the player near this character) expect it there.
fn send_home(base: usize, chr: usize) -> bool {
    let Some(home) = mem::read::<[f32; 4]>(chr + CHR_HOME_POSITION).filter(home_ok) else {
        return false;
    };
    let position = Vector(home);
    let rotation = Vector([0.0; 4]);
    // SAFETY: `npc_character` checked that this `PlayerIns`'s placement virtual is the entry
    // checked at arming; main game thread, character just resolved by the game's own lookup.
    unsafe {
        std::mem::transmute::<usize, Place>(base + PLACE_PLAYER)(chr, &position, &rotation, 1)
    };
    true
}

#[cfg(test)]
mod tests {
    use super::{home_ok, npc_counts_match};

    #[test]
    fn only_a_finite_point_is_a_home() {
        assert!(home_ok(&[-9.6, 0.4, -8.7, 1.0]));
        assert!(!home_ok(&[-9.6, 0.4, -8.7, 0.0]), "not a point");
        assert!(!home_ok(&[f32::NAN, 0.4, -8.7, 1.0]), "not finite");
    }

    #[test]
    fn every_participant_must_be_an_npc_that_will_leave() {
        assert!(npc_counts_match((0, 0), (0, 0)), "alone");
        assert!(npc_counts_match((1, 0), (1, 0)), "one summoned helper");
        assert!(npc_counts_match((2, 1), (2, 1)), "helpers and an invader");
        assert!(
            !npc_counts_match((0, 0), (1, 0)),
            "a friendly participant that is not an NPC"
        );
        assert!(
            !npc_counts_match((1, 0), (0, 1)),
            "a member the team table classifies differently from the counts"
        );
    }
}
