//! Why a death was left to the game's loading respawn, recorded once per death for the log.

use super::*;

/// Why a death was left to the game's loading respawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Decline {
    /// Destination not resident, different area, or player / world state not eligible.
    NotEligible = 1,
    /// The game's spawn pose or map part could not be verified for this frame.
    SpawnCheck = 2,
    /// The fade plate was busy or not in the expected state.
    FadeBusy = 3,
    /// The game's state changed while our fade was running.
    Interrupted = 4,
    /// Revive helpers failed after placement; the game reloads the destination.
    ReviveFailed = 5,
}

impl Decline {
    /// Short log label for a [`Decline`] code (0 or unknown: "none").
    pub fn label(code: u32) -> &'static str {
        match code {
            1 => "destination not resident or death not eligible",
            2 => "spawn point could not be verified",
            3 => "fade busy",
            4 => "interrupted during fade",
            5 => "revive failed after placement",
            _ => "none",
        }
    }
}

/// A check a death must pass to be revived in place (the low byte of [`Ineligible::check`]).
/// Codes are stable: they appear in logs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
// Each check is described by its log label (`Check::label`).
pub(super) enum Check {
    PlayerUnavailable = 1,
    NoDestination = 2,
    NoSpawnPointId = 3,
    OtherArea = 4,
    InvalidMaxHp = 5,
    HpNotZero = 7,
    ResetPending = 8,
    Warping = 9,
    /// The second byte of the stored code lists the missing flags (1 dead reset, 2 recovery,
    /// 4 death warp, 8 Lua pause).
    ReviveFlags = 10,
    ReviveState = 11,
    WorldSingleton = 12,
    NoRespawnPointId = 15,
    MapOwner = 21,
    DeathBlockNotLoaded = 22,
    RespawnBlockNotLoaded = 23,
    DeathGeometry = 24,
    RespawnGeometry = 25,
    AreaLookup = 26,
    MapData = 28,
    SpawnPointNotFound = 29,
    PlayerOrigin = 30,
    StockPose = 31,
    PlacementFunction = 32,
    InvalidPose = 33,
    TooManyEventBlocks = 35,
    GateNotPlaced = 36,
    PartyState = 37,
    VisitingWorld = 38,
    PartyMember = 39,
    SummonArriving = 40,
    EventListUnreadable = 41,
    NotBossFight = 42,
}

impl Check {
    /// Every check, for [`Check::from_code`].
    pub(super) const ALL: [Self; 32] = [
        Self::PlayerUnavailable,
        Self::NoDestination,
        Self::NoSpawnPointId,
        Self::OtherArea,
        Self::InvalidMaxHp,
        Self::HpNotZero,
        Self::ResetPending,
        Self::Warping,
        Self::ReviveFlags,
        Self::ReviveState,
        Self::WorldSingleton,
        Self::NoRespawnPointId,
        Self::MapOwner,
        Self::DeathBlockNotLoaded,
        Self::RespawnBlockNotLoaded,
        Self::DeathGeometry,
        Self::RespawnGeometry,
        Self::AreaLookup,
        Self::MapData,
        Self::SpawnPointNotFound,
        Self::PlayerOrigin,
        Self::StockPose,
        Self::PlacementFunction,
        Self::InvalidPose,
        Self::TooManyEventBlocks,
        Self::GateNotPlaced,
        Self::PartyState,
        Self::VisitingWorld,
        Self::PartyMember,
        Self::SummonArriving,
        Self::EventListUnreadable,
        Self::NotBossFight,
    ];

    pub(super) const fn code(self) -> u32 {
        self as u32
    }

    /// The check of a stored code's low byte.
    pub(super) fn from_code(code: u32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|check| check.code() == code & 0xff)
    }

    /// Short log label.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::PlayerUnavailable => "player or world unavailable",
            Self::NoDestination => "no respawn destination staged",
            Self::NoSpawnPointId => "no spawn point id outside the respawn-point route",
            Self::OtherArea => "death and respawn are in different map areas",
            Self::InvalidMaxHp => "invalid max HP",
            Self::HpNotZero => "player HP is not zero",
            Self::ResetPending => "world reset already pending",
            Self::Warping => "warp already in progress",
            Self::ReviveFlags => "revive flags not pending",
            Self::ReviveState => "revive state unavailable",
            Self::WorldSingleton => "world singleton missing",
            Self::NoRespawnPointId => "respawn-point route without a respawn point id",
            Self::MapOwner => "map owner unavailable",
            Self::DeathBlockNotLoaded => "death block not fully loaded",
            Self::RespawnBlockNotLoaded => "respawn block not fully loaded",
            Self::DeathGeometry => "death block geometry not resident",
            Self::RespawnGeometry => "respawn block geometry not resident",
            Self::AreaLookup => "respawn area lookup failed",
            Self::MapData => "respawn map data unavailable",
            Self::SpawnPointNotFound => "spawn point not found in map data",
            Self::PlayerOrigin => "player origin unavailable",
            Self::StockPose => "stock spawn position not resolved",
            Self::PlacementFunction => "unexpected player placement function",
            Self::InvalidPose => "spawn pose invalid",
            Self::TooManyEventBlocks => "too many map event blocks",
            Self::GateNotPlaced => "fog gate position not placed (respawn_at_gate)",
            Self::PartyState => "party state unavailable",
            Self::VisitingWorld => "visiting NPC world",
            Self::PartyMember => "party member that is not an NPC helper or invader",
            Self::SummonArriving => "summoned NPC still arriving",
            Self::EventListUnreadable => "map event list could not be read to its end",
            Self::NotBossFight => "not a boss fight (quick_respawn = boss_only)",
        }
    }
}

/// The first check that failed, with where the death and the respawn were.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ineligible {
    /// Check code, see [`Ineligible::label`]. For code 10 the second byte holds which revive flags
    /// were missing (1 dead reset, 2 recovery, 4 death warp, 8 Lua pause).
    pub check: u32,
    /// Block of the death.
    pub source: u32,
    /// Block of the respawn.
    pub destination: u32,
    /// Spawn-point id of the respawn (0 = none).
    pub entity: u32,
}

impl Ineligible {
    /// Short log label for a check code (its low byte; "unknown" for any other code).
    pub fn label(check: u32) -> &'static str {
        Check::from_code(check).map_or("unknown", Check::label)
    }
}

static DECLINE_CHECK: AtomicU32 = AtomicU32::new(0);
static DECLINE_SOURCE: AtomicU32 = AtomicU32::new(0);
static DECLINE_DESTINATION: AtomicU32 = AtomicU32::new(0);
static DECLINE_ENTITY: AtomicU32 = AtomicU32::new(0);

pub(super) fn decline(reason: Decline) {
    decline_at(reason, Ineligible::default());
}

/// Leaves this death to the game and records why (once per death).
pub(super) fn decline_at(reason: Decline, detail: Ineligible) {
    // The game's respawn takes over: a death-timed cover must not hide it.
    end_early_cover();
    if !DECLINE_LATCH.swap(true, Relaxed) {
        LAST_DECLINE.store(reason as u32, Relaxed);
        DECLINE_CHECK.store(detail.check, Relaxed);
        DECLINE_SOURCE.store(detail.source, Relaxed);
        DECLINE_DESTINATION.store(detail.destination, Relaxed);
        DECLINE_ENTITY.store(detail.entity, Relaxed);
        DECLINED.fetch_add(1, Relaxed);
    }
}

pub(super) fn last_decline_detail() -> Ineligible {
    Ineligible {
        check: DECLINE_CHECK.load(Relaxed),
        source: DECLINE_SOURCE.load(Relaxed),
        destination: DECLINE_DESTINATION.load(Relaxed),
        entity: DECLINE_ENTITY.load(Relaxed),
    }
}

/// Located fallback for a context that passed eligibility but not a later check (`check` 0: no
/// check, only the location).
pub(super) fn located(context: &ProbeContext, check: u32) -> Ineligible {
    Ineligible {
        check,
        source: context.source,
        destination: context.destination,
        entity: context.entity,
    }
}
