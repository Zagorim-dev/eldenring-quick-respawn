//! Addresses (offsets from the executable base), object layouts and entry-byte signatures used
//! by the respawn, all for Elden Ring 2.7.2.0. Every native function is checked against its
//! entry bytes before arming (`lifecycle::arm`), so another executable version is refused.

// ---- Native functions ----

/// World reset of a stock respawn (no arguments).
pub(super) const WORLD_RESET: usize = 0x5f48c0;
pub(super) const WORLD_RESET_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x28, 0x48, 0x8b, 0x0d, 0x1d];
/// `CS::PartyMemberInfo::LeavePartyMember` and the native team classifier.
pub(super) const LEAVE_PARTY_MEMBER: usize = 0x9fbd00;
pub(super) const LEAVE_PARTY_MEMBER_ENTRY: [u8; 8] =
    [0x48, 0x89, 0x54, 0x24, 0x10, 0x55, 0x57, 0x41];
pub(super) const HOSTILE_TEAM: usize = 0x4c8780;
pub(super) const HOSTILE_TEAM_ENTRY: [u8; 8] = [0x48, 0x63, 0x01, 0x83, 0xf8, 0x16, 0x77, 0x11];
/// `CSEventFlagMan` map-load reset `(flag_man)`: clears the temporary flag categories 2, 3 and 5
/// of every map, as the stock map setup does before the blocks' events start.
pub(super) const RESET_TEMPORARY_FLAGS: usize = 0x5d2e90;
pub(super) const RESET_TEMPORARY_FLAGS_ENTRY: [u8; 8] =
    [0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0xba, 0x05];
/// `CSEventFlagMan` singleton slot.
pub(super) const EVENT_FLAG_MAN_SLOT: usize = 0x3d6f4d8;
/// GameMan bytes the stock map setup checks: any of them set skips the flag reset.
pub(super) const GAME_MAN_FLAG_RESET_BLOCKERS: [usize; 6] =
    [0xdad, 0xdb4, 0xdb5, 0xdb6, 0xdb8, 0xdb9];
/// `WorldChrMan` character lookup by field handle `(world_chr_man, &handle)` -> `ChrIns` or 0.
pub(super) const CHR_BY_HANDLE: usize = 0x508cd0;
pub(super) const CHR_BY_HANDLE_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x28, 0xe8, 0x17, 0xff, 0xff];
/// `ChrIns` home position (f32 x 4, w = 1): its map-data position in the current world frame.
pub(super) const CHR_HOME_POSITION: usize = 0x90;
/// `ChrIns` NpcParam row id (u32).
pub(super) const CHR_NPC_PARAM: usize = 0x60;
/// The world reset's respawn check `(chr) -> bool` (full eax): whether a character the reset
/// keeps is rebuilt fresh by the next block setup. False when its NpcParam disables respawn: the
/// character then keeps its HP, effects and AI state. Hooked.
pub(super) const RESPAWN_CHECK: usize = 0x3f39b0;
pub(super) const RESPAWN_CHECK_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x28, 0x48, 0x8b, 0x01, 0xff];
/// Bytes of [`RESPAWN_CHECK`]'s entry that are whole relocatable instructions (`sub`, `mov`).
pub(super) const RESPAWN_CHECK_STEAL: usize = 7;
/// Full recovery of a `PlayerIns` (HP, FP, status).
pub(super) const FULL_RECOVERY: usize = 0x65a7c0;
pub(super) const FULL_RECOVERY_ENTRY: [u8; 8] = [0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83];
/// Refills carried items from the storage chest (no arguments). Reads PlayerGameData without a
/// null check and does nothing without its replenish tracker.
pub(super) const STORAGE_REPLENISH: usize = 0x24dff0;
pub(super) const STORAGE_REPLENISH_ENTRY: [u8; 8] =
    [0x40, 0x53, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41];
/// `PlayerGameData*` in GameDataMan (at [`GAME_DATA_SLOT`]).
pub(super) const GAME_DATA_PLAYER: usize = 0x8;
/// Spawn pose of a block and spawn-point id, as the stock respawn resolves it.
pub(super) const RESOLVE_REGION: usize = 0x620f80;
pub(super) const RESOLVE_REGION_ENTRY: [u8; 8] = [0x48, 0x8b, 0xc4, 0x55, 0x53, 0x56, 0x57, 0x41];
/// Respawn-point resolver of the GameMan+0xb5e route.
pub(super) const RESOLVE_SPECIAL: usize = 0x620cd0;
pub(super) const RESOLVE_SPECIAL_ENTRY: [u8; 8] = [0x40, 0x55, 0x53, 0x56, 0x57, 0x41, 0x56, 0x41];
/// Native block readiness check `(owner, &block)`, as the stock map move uses it.
pub(super) const READY_CHECK: usize = 0x66e6e0;
pub(super) const READY_CHECK_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x28, 0x48, 0x63, 0x81, 0x40];
/// Player placement (the `PlayerIns` virtual at +0x5a0).
pub(super) const PLACE_PLAYER: usize = 0x658e60;
pub(super) const PLACE_PLAYER_ENTRY: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c];
/// The death step's per-frame update (hooked).
pub(super) const DEATH_UPDATE: usize = 0xafbeb0;
pub(super) const DEATH_UPDATE_ENTRY: [u8; 8] = [0x48, 0x8b, 0xc4, 0x55, 0x41, 0x54, 0x41, 0x55];
/// Bytes of [`DEATH_UPDATE`]'s entry that are whole relocatable instructions.
pub(super) const DEATH_UPDATE_STEAL: usize = 6;
/// Restores GameMan's recorded last standing pose `(GameMan, &position, &rotation)` in the
/// block's live frame, as a load does. Returns 0 when the block's area is unavailable.
pub(super) const RESTORE_POSE: usize = 0x67e4c0;
pub(super) const RESTORE_POSE_ENTRY: [u8; 8] = [0x40, 0x53, 0x56, 0x57, 0x48, 0x83, 0xec, 0x50];
/// `PlayRegionParam::IsPcPosSave(&play_region)`: whether the game keeps recording that pose in
/// the play region. A boss arena says no while its boss lives, which holds the pose at the gate.
pub(super) const IS_PC_POS_SAVE: usize = 0xa62030;
pub(super) const IS_PC_POS_SAVE_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x38, 0x48, 0x8b, 0xd1, 0x48];
/// `FieldArea` slot; the player's play region id (u32) at +0xe8.
pub(super) const FIELD_AREA_SLOT: usize = 0x3d70268;
pub(super) const FIELD_AREA_PLAY_REGION: usize = 0xe8;
/// The game's save / load request service, run once per frame: turns the save request
/// (GameMan+0xb72) into a save. Hooked to do nothing while a respawn runs, so a request raised
/// meanwhile waits instead of saving a half-reset world.
pub(super) const SAVE_SERVICE: usize = 0xafd060;
pub(super) const SAVE_SERVICE_ENTRY: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x6c];
/// Bytes of [`SAVE_SERVICE`]'s entry that are whole relocatable instructions (one `mov`).
pub(super) const SAVE_SERVICE_STEAL: usize = 5;
/// The game's save request `(u8 throttled)`: sets GameMan+0xb72; 0 skips the 60 s throttle.
pub(super) const SAVE_REQUEST: usize = 0x67b720;
pub(super) const SAVE_REQUEST_ENTRY: [u8; 8] = [0x40, 0x53, 0x48, 0x83, 0xec, 0x60, 0x0f, 0xb6];
/// Sets the GameMan warp request (u8).
pub(super) const SET_WARP_REQUEST: usize = 0x67c1a0;
pub(super) const SET_WARP_REQUEST_ENTRY: [u8; 8] = [0x48, 0x8b, 0x05, 0x01, 0x48, 0x6f, 0x03, 0x88];
/// Timed fade setter of the fade manager (plate, colour, time, flag).
pub(super) const FADE_SET: usize = 0xb3f000;
pub(super) const FADE_SET_ENTRY: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x57, 0x48, 0x83];
/// Area info and area map data of a block (`(owner, &block)`), used by [`RESOLVE_REGION`].
pub(super) const AREA_INFO: usize = 0x66b0f0;
pub(super) const AREA_INFO_ENTRY: [u8; 8] = [0x48, 0x63, 0x41, 0x28, 0x85, 0xc0, 0x7e, 0x23];
pub(super) const AREA_MSB: usize = 0x66b1a0;
pub(super) const AREA_MSB_ENTRY: [u8; 8] = [0x48, 0x83, 0xec, 0x28, 0x48, 0x63, 0x41, 0x28];
/// Exact map-data part lookup into an 80-byte temporary, and its release.
pub(super) const FIND_MSB_PART: usize = 0xcf0030;
pub(super) const DROP_MSB_PART: usize = 0xceff30;
pub(super) const MSB_PART_ENTRY: [u8; 8] = [0x48, 0x89, 0x4c, 0x24, 0x08, 0x53, 0x48, 0x83];

// ---- Singletons and player ----

pub(super) const MAP_SLOT: usize = 0x3d713b0;
/// `WorldChrMan` slot; the main player at +0x1e508, the world reset state at +0x1e524.
pub(super) const WORLD_SLOT: usize = 0x3d6d018;
pub(super) const MAIN_PLAYER: usize = 0x1e508;
/// `ChrIns` fields: its `ChrModules` (+0 data, +0x18 TimeAct, +0x58 event, +0x68 physics), the
/// block it stands in (set for the player, -1 for most others), the block that owns it (from its
/// handle, set for every map character), its map origin and its body alpha (f32, 1.0 alive).
pub(super) const CHR_MODULES: usize = 0x190;
pub(super) const CHR_BLOCK: usize = 0x38;
pub(super) const CHR_OWNER_BLOCK: usize = 0x0c;
pub(super) const CHR_ORIGIN: usize = 0x80;
pub(super) const BODY_ALPHA: usize = 0x238;
/// `ChrIns` handle of the collision part the character stands on (u32; a part when bits 28..30
/// are 0). Each frame the game sets every block's group masks from the main player's part.
pub(super) const CHR_HIT_HANDLE: usize = 0x2c8;
/// HP and max HP (i32) in the data module.
pub(super) const DATA_HP: usize = 0x138;
pub(super) const DATA_MAX_HP: usize = 0x13c;
/// ChrModules+0x68: the physics module, whose position (f32 x 3) is at +0x70.
pub(super) const PHYSICS_POSITION: usize = 0x70;
pub(super) const RESET_STATE: usize = 0x1e524;
/// `GameMan` slot and the fields the respawn reads or writes.
pub(super) const GAME_MAN_SLOT: usize = 0x3d709a8;
/// u8: a load (the death step's loading respawn included) is pending; 1 while a death waits.
pub(super) const GAME_MAN_LOAD_PENDING: usize = 0x10;
/// u32: the block the death step staged for the respawn, and the last block loaded.
pub(super) const GAME_MAN_STAGED_BLOCK: usize = 0x14;
pub(super) const GAME_MAN_LAST_BLOCK: usize = 0x18;
/// u8: the death warp is staged (1 during a real death).
pub(super) const GAME_MAN_DEATH_WARP: usize = 0xb5a;
/// u8: the respawn-point route (`RESOLVE_SPECIAL`) instead of the spawn-point route.
pub(super) const SPECIAL_ROUTE: usize = 0xb5e;
/// u32: the saved respawn-point id, and the one-shot id the stock respawn consumes.
pub(super) const GAME_MAN_RESPAWN_POINT: usize = 0xb60;
pub(super) const SPECIAL_ONE_SHOT_ID: usize = 0xb64;
/// u32: the staged spawn-point id.
pub(super) const GAME_MAN_SPAWN_POINT: usize = 0xb68;
/// u8: a warp is in progress.
pub(super) const GAME_MAN_WARPING: usize = 0xbc8;
/// `PartyMemberInfo*`.
pub(super) const GAME_MAN_PARTY: usize = 0xd90;
/// u8: the stock resolver's fallback flag.
pub(super) const GAME_MAN_FALLBACK: usize = 0xe5c;
pub(super) const WORLD_GEOM_SLOT: usize = 0x3d70c38;
/// Objects behind the stock death flags, with their vtables (checked before every write).
pub(super) const GAME_DATA_SLOT: usize = 0x3d64fb8;
pub(super) const LUA_EVENT_SLOT: usize = 0x3d6eed8;
pub(super) const EVENT_VTABLE: usize = 0x2a3a378;
pub(super) const DEAD_RESET_VTABLE: usize = 0x2a77938;
/// `LuaEventMan`+8: its event proxy (vtable below), whose flags (u32) are at +0x88.
pub(super) const LUA_PROXY: usize = 8;
pub(super) const LUA_PROXY_VTABLE: usize = 0x2a65718;
pub(super) const LUA_FLAGS: usize = 0x88;
/// `LuaEventMan`+0 -> its condition container (vtable below): a list sentinel at +0x10 and the
/// count at +0x18; nodes are {next, prev, condition}. Each condition is updated every frame.
pub(super) const LUA_CONDITIONS_VTABLE: usize = 0x2a653b8;
pub(super) const LUA_CONDITIONS_LIST: usize = 0x10;
pub(super) const LUA_CONDITIONS_COUNT: usize = 0x18;
pub(super) const LUA_CONDITION_NODE: usize = 0x10;
/// `CSLuaEventConditionTextEffect`: a countdown (FD4Time at +0x28, seconds left at +0x30, 1.5 at
/// first) that fires event +0x10 at 0. The death's one (event 4006) starts the death-restart
/// script, which kicks the death step: the wait between the body fade and the death step.
pub(super) const TEXT_EFFECT_VTABLE: usize = 0x2a6e5e0;
/// `FD4Time`: the countdown's timer here, and the fade plate's timed-fade object (`plate.rs`).
pub(super) const FD4_TIME_VTABLE: usize = 0x29cde58;
pub(super) const CONDITION_EVENT: usize = 0x10;
pub(super) const TEXT_EFFECT_TIMER: usize = 0x28;
pub(super) const TEXT_EFFECT_LEFT: usize = 0x30;
pub(super) const DEATH_RESTART_EVENT: u32 = 4006;
/// The countdown's starting value (s).
pub(super) const TEXT_EFFECT_MAX_S: f32 = 1.5;
/// Conditions walked at most.
pub(super) const LUA_CONDITIONS_MAX: usize = 512;
/// The stand-up animation (TimeAct id) and the Lua pause bits of a pending death.
pub(super) const ALIVE_MOTION: i32 = 63000;
pub(super) const PAUSE_BITS: u32 = 3;
/// The Lua proxy's bit set by the death handler (`CSDeathRestartEvent::Start`) as it handles a
/// death; the handler returns at once while it is set.
pub(super) const DEATH_HANDLED_BIT: u32 = 2;
/// GameDataMan's death count (u32). Only the death handler raises it, through [`ADD_DEATHS`], and
/// it skips the raise for a host whose session has more than one member (a summoned NPC) unless
/// the session state is 3.
pub(super) const GAME_DATA_DEATHS: usize = 0x94;
/// The game's death-count adder `(u32 n)`: GameDataMan+0x94 += n, saturating at u32::MAX.
pub(super) const ADD_DEATHS: usize = 0x255b80;
pub(super) const ADD_DEATHS_ENTRY: [u8; 8] = [0x48, 0x8b, 0x15, 0x31, 0xf4, 0xb0, 0x03, 0x48];
/// The death step's transition state byte.
pub(super) const TRANSITION_STATE: usize = 0x12a;
pub(super) const EVENT_MAN_SLOT: usize = 0x3d6f788;

// ---- HUD ----

/// `CSFeMan` slot and vtable. Its three boss-bar source slots start at +0x5bf8, 0x20 apart; the
/// per-frame HUD update hides a bar when its slot's field-instance handle (u64, -1 = none)
/// resolves to no character.
pub(super) const FE_MAN_SLOT: usize = 0x3d72910;
pub(super) const FE_MAN_VTABLE: usize = 0x2aa2af8;
pub(super) const BOSS_SLOT_FIRST: usize = 0x5bf8;
pub(super) const BOSS_SLOT_STRIDE: usize = 0x20;
pub(super) const BOSS_SLOT_COUNT: usize = 3;
pub(super) const NO_HANDLE: [u8; 8] = [0xff; 8];
/// The "YOU DIED" banner is the Scaleform clip "TextEffect_<resId>" (`FeTextEffectParam` row's
/// first s16). The FrontEnd queues a task on a player inside the FrontEndView (`CSFeMan`+0x20,
/// root scene at +0xa38, player at +0x250f0; current task +8, 0 = none, queued count +0x38):
/// show the clip, wait for its timeline, hide it. Only the hide ends the clip's fade.
pub(super) const FRONT_END_VIEW: usize = 0x20;
pub(super) const TEXT_EFFECT_PLAYER: usize = 0xa38 + 0x250f0;
pub(super) const PLAYER_CURRENT: usize = 0x8;
pub(super) const PLAYER_QUEUED: usize = 0x38;
/// `CS::SceneObjProxy` the clips are children of.
pub(super) const TEXT_EFFECT_ROOT: usize = 0xa38 + 0x15e48;
pub(super) const SCENE_OBJ_PROXY_VTABLE: usize = 0x2a99be0;
/// Size of a `CS::SceneObjProxy` (0x28 header + its `CS::CSScaleformValue` at +0x28).
pub(super) const SCENE_OBJ_PROXY_SIZE: usize = 0x60;
/// The value's Scaleform type (u32) inside the proxy; `& 0x8f == 10` is a display object.
pub(super) const PROXY_VALUE_TYPE: usize = 0x28 + 0x20;
pub(super) const PROXY_VALUE: usize = 0x28;
/// `(root proxy, out proxy, format, arg)`: the child named by the printf-style format.
pub(super) const SCENE_CHILD: usize = 0x74b5f0;
pub(super) const SCENE_CHILD_ENTRY: [u8; 8] = [0x4c, 0x89, 0x44, 0x24, 0x18, 0x4c, 0x89, 0x4c];
/// `(proxy, visible)`: sets the display object's visible flag (the task's own final hide).
pub(super) const SET_VISIBLE: usize = 0x734640;
pub(super) const SET_VISIBLE_ENTRY: [u8; 8] = [0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b];
/// `(value)`: `CS::CSScaleformValue` destructor body (releases a managed reference).
pub(super) const SCALEFORM_VALUE_DROP: usize = 0xd82cf0;
pub(super) const SCALEFORM_VALUE_DROP_ENTRY: [u8; 8] =
    [0x48, 0x89, 0x4c, 0x24, 0x08, 0x53, 0x48, 0x83];
/// Every distinct `FeTextEffectParam` resId: the banner clips that can be playing during a
/// death. A missing child is not a display object and is skipped.
pub(super) const TEXT_EFFECT_CLIPS: [i32; 20] = [
    1, 2, 3, 4, 5, 7, 8, 9, 11, 13, 14, 15, 16, 17, 21, 22, 30, 40, 41, 50,
];
/// The HP bar's auto-hide timer (f32 s, reset value 2.0). The bar shows while it is > 0, and it
/// counts down from the revive's HP restore, which would put a full HP bar over the reveal.
pub(super) const HP_BAR_TIMER: usize = 0x4e84;
/// Timer value that leaves the bar hidden (already expired).
pub(super) const HP_BAR_HIDDEN: f32 = -1.0;

// ---- Talk ----

/// `CSWorldTalkManImpl` slot and vtable. +0x92d0 is the handle of the character whose talk line
/// is playing (low dword -1 = none); the map refuses to open while it is set. +0x9328/+0x9329
/// are the fall-death flags that only its constructor clears.
pub(super) const TALK_MAN_SLOT: usize = 0x4592c28;
pub(super) const TALK_MAN_VTABLE: usize = 0x2c05db0;
pub(super) const TALK_FALL_DEATH: usize = 0x9328;
pub(super) const TALK_PLAYING: usize = 0x92d0;
/// The talk manager embeds one `CSWorldBlockTalk` per map block (vtable below) from +0x1010, 0xa8
/// apart. Each holds its talk-script entries: array at +0x80, count (u32) at +0x88, owning
/// `TalkesdbndFileCap` at +0x90 (all 0 when the block has no talk scripts). Entries are 0x60
/// bytes: `CSEzStateTalkEnv` at +0x10, talk id (u32) at +0x20, `CSNpcTalkIns` at +0x28, whose
/// speaker handle (u64) is at +0x40 and voice handle at +0x48.
pub(super) const TALK_BLOCKS: usize = 0x1010;
pub(super) const TALK_BLOCK_SIZE: usize = 0xa8;
pub(super) const TALK_BLOCK_VTABLE: usize = 0x2c05980;
/// Blocks walked at most (the walk also ends at the first slot without the vtable).
pub(super) const TALK_BLOCKS_MAX: usize = 160;
pub(super) const TALK_ENTRIES: usize = 0x80;
pub(super) const TALK_ENTRY_COUNT: usize = 0x88;
pub(super) const TALK_ENTRIES_CAP: usize = 0x90;
pub(super) const TALK_ESD_CAP_VTABLE: usize = 0x29e1908;
pub(super) const TALK_ENTRY_SIZE: usize = 0x60;
pub(super) const TALK_ENTRY_ENV: usize = 0x10;
pub(super) const TALK_ENTRY_INS: usize = 0x28;
pub(super) const TALK_ENV_VTABLE: usize = 0x2c05018;
pub(super) const TALK_INS_SPEAKER: usize = 0x40;
/// Entries walked at most.
pub(super) const TALK_ENTRIES_MAX: usize = 1024;
/// `CSNpcTalkIns` end `(ins)`: stops the line's voice, resets the speaker's talk state and clears
/// the instance; the game calls it when a talk cannot go on.
pub(super) const END_TALK: usize = 0xe9d380;
pub(super) const END_TALK_ENTRY: [u8; 8] = [0x48, 0x89, 0x5c, 0x24, 0x08, 0x48, 0x89, 0x74];
/// Longest the death step is held for a talk line (a stuck talk must not trap the player).
pub(super) const TALK_WAIT_MAX_MS: u64 = 8_000;

// ---- Talk-script restart ----

/// Talk manager: number of `CSWorldBlockTalk` slots (u32), and the default talk range (f32, 17.0)
/// that a talk instance without its own range (+0x84 < 0) is updated within.
pub(super) const TALK_BLOCK_COUNT: usize = 0x28;
pub(super) const TALK_DEFAULT_RANGE: usize = 0x92e4;
/// `CSWorldBlockTalk`: state (u32; 2 = active, entries built, 3 = deactivated) and the "entries
/// built" byte. The activation sets both after the build.
pub(super) const TALK_BLOCK_STATE: usize = 0x18;
pub(super) const TALK_BLOCK_BUILT: usize = 0x8c;
pub(super) const TALK_BLOCK_ACTIVE: u32 = 2;
pub(super) const TALK_BLOCK_DEACTIVATED: u32 = 3;
/// Open-world (grid) talk: the talk manager's per-area talk objects, pointers at +0x91a0, count
/// (u32) at +0x92b0. A `CS::CSWorldGridAreaTalk` (vtable below) keeps its tiles'
/// `CSWorldBlockTalk` objects (the same class as the embedded ones) in a
/// `std::map<u32 block id, CSWorldBlockTalk*>` whose head node is at +0x88. Map node: left +0,
/// parent +8, right +0x10, is-nil byte +0x19, key +0x20, value +0x28.
pub(super) const TALK_AREAS: usize = 0x91a0;
pub(super) const TALK_AREA_COUNT: usize = 0x92b0;
/// Area slots walked at most.
pub(super) const TALK_AREAS_MAX: usize = 64;
pub(super) const GRID_AREA_TALK_VTABLE: usize = 0x2c060b0;
pub(super) const GRID_AREA_BLOCKS: usize = 0x88;
pub(super) const MAP_NODE_LEFT: usize = 0x0;
pub(super) const MAP_NODE_PARENT: usize = 0x8;
pub(super) const MAP_NODE_RIGHT: usize = 0x10;
pub(super) const MAP_NODE_IS_NIL: usize = 0x19;
pub(super) const MAP_NODE_VALUE: usize = 0x28;
/// Grid block talks restarted at most.
pub(super) const GRID_BLOCKS_MAX: usize = 256;
/// Frees one talk-script entry `(entry)`: machine holder, env, event, talk instance.
pub(super) const TALK_ENTRY_FREE: usize = 0xea23b0;
pub(super) const TALK_ENTRY_FREE_ENTRY: [u8; 8] = [0x40, 0x57, 0x48, 0x83, 0xec, 0x30, 0x48, 0xc7];
/// The heap that owns an allocation `(ptr)`; free = its vtable +0x68 `(heap, ptr)`. Frees the
/// entry array.
pub(super) const HEAP_OF: usize = 0xe1d770;
pub(super) const HEAP_OF_ENTRY: [u8; 8] = [0x4c, 0x63, 0x05, 0xb1, 0x0c, 0xf7, 0x02, 0x33];
pub(super) const HEAP_FREE_SLOT: usize = 0x68;
/// The block release's step after freeing the entries `(block)`, and the activation's step after
/// the build `(block)`. Both are protected thunks.
pub(super) const TALK_RELEASE_STEP: usize = 0xeadf20;
pub(super) const TALK_RELEASE_STEP_ENTRY: [u8; 8] =
    [0xe9, 0x4b, 0x8d, 0xf6, 0x03, 0x33, 0xc0, 0x48];
pub(super) const TALK_ACTIVATE_STEP: usize = 0xeae160;
pub(super) const TALK_ACTIVATE_STEP_ENTRY: [u8; 8] =
    [0xe9, 0x99, 0xf1, 0x04, 0x04, 0x48, 0x8d, 0x15];
/// Builds a block's talk-script entries from its loaded ESD file `(block) -> bool`, each script
/// at its first state.
pub(super) const TALK_BUILD: usize = 0xeaeb10;
pub(super) const TALK_BUILD_ENTRY: [u8; 8] = [0x48, 0x89, 0x4c, 0x24, 0x08, 0x55, 0x53, 0x56];
/// One entry's per-frame update `(entry, f32 dt)`: steps its script only while the speaker is
/// within the talk range.
pub(super) const TALK_ENTRY_UPDATE: usize = 0xea2b10;
pub(super) const TALK_ENTRY_UPDATE_ENTRY: [u8; 8] =
    [0xf3, 0x0f, 0x11, 0x4c, 0x24, 0x10, 0x57, 0x48];
/// Default talk range used for the rebuilt scripts' first update only, so every script takes its
/// first steps (which set its own range) wherever its speaker stands.
pub(super) const TALK_FIRST_STEP_RANGE: f32 = 1.0e6;

// ---- Map event scripts (EMEVD) ----

/// `CSEmkSystemImp`: +0 live and +8 pending event-instance lists; an instance links on at +0x28
/// and holds its block at +0x7c (-1 = common.emevd). A stock block unload calls
/// [`EMK_UNLOAD_BLOCK`] `(emk, block info)` (unload event, then the block's instances are
/// destroyed); a block load calls [`EMK_LOAD_BLOCK`] `(emk, block info)` (events 50 and 0). The
/// block info comes from [`AREA_INFO`] (vtable, block id +8, loaded flag +0xb8).
pub(super) const EMK_SYSTEM_SLOT: usize = 0x3d6ec60;
pub(super) const EMK_LIVE: usize = 0;
pub(super) const EMK_PENDING: usize = 8;
pub(super) const EMK_EVENT_NEXT: usize = 0x28;
pub(super) const EMK_EVENT_BLOCK: usize = 0x7c;
/// Bound on each list walk (a corrupt list must not loop forever).
pub(super) const EMK_LIST_LIMIT: usize = 16_384;
pub(super) const EMK_UNLOAD_BLOCK: usize = 0x5883a0;
pub(super) const EMK_UNLOAD_ENTRY: [u8; 8] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xec, 0x70];
pub(super) const EMK_LOAD_BLOCK: usize = 0x587e70;
pub(super) const EMK_LOAD_ENTRY: [u8; 8] = [0x40, 0x57, 0x48, 0x81, 0xec, 0x80, 0x00, 0x00];
/// The same pair for an open-world tile that spans several map blocks: it runs the script file
/// of every block it covers under its own id.
pub(super) const EMK_UNLOAD_TILE: usize = 0x5884d0;
pub(super) const EMK_LOAD_TILE: usize = 0x587f90;
pub(super) const EMK_TILE_ENTRY: [u8; 8] = [0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55];
/// Open-world areas are `OVERWORLD_AREA_FIRST..OVERWORLD_AREA_FIRST + OVERWORLD_AREAS`.
pub(super) const OVERWORLD_AREA_FIRST: u32 = 0x32;
pub(super) const OVERWORLD_AREAS: u32 = 0x27;
pub(super) const BLOCK_INFO_VTABLE: usize = 0x2a82620;
pub(super) const BLOCK_INFO_ID: usize = 8;
pub(super) const BLOCK_INFO_LOADED: usize = 0xb8;
/// Distinct event blocks the respawn handles; a death with more is left to the game.
pub(super) const EVENT_BLOCKS_MAX: usize = 128;

// ---- Map collision ----

/// Map collision parts (`CS::HitIns`), reached from the owner singleton: area entries through the
/// pointer list at +0x150e0 (count +0x151f0), each area's block groups (+0x28, count +0x20, stride
/// 0x1b8) and each group's parts (+0x60, count +0x5c, stride 0x368). A part's id is its block id
/// << 32 | part id. Each frame the game adds or removes a part's collision to match its wanted
/// bit; event commands set that bit, and a map load builds it from the part's map data.
pub(super) const HIT_OWNER_SLOT: usize = 0x3d71170;
pub(super) const HIT_OWNER_VTABLE: usize = 0x2a91af0;
pub(super) const HIT_AREAS: usize = 0x150e0;
pub(super) const HIT_AREA_COUNT: usize = 0x151f0;
pub(super) const HIT_AREA_VTABLE: usize = 0x2a914a8;
pub(super) const HIT_AREA_NUMBER: usize = 0x10;
pub(super) const HIT_AREA_GROUPS: usize = 0x28;
pub(super) const HIT_AREA_GROUP_COUNT: usize = 0x20;
pub(super) const HIT_GROUP_STRIDE: usize = 0x1b8;
pub(super) const HIT_GROUP_PARTS: usize = 0x60;
pub(super) const HIT_GROUP_PART_COUNT: usize = 0x5c;
pub(super) const HIT_PART_STRIDE: usize = 0x368;
pub(super) const HIT_PART_VTABLE: usize = 0x2a90d78;
pub(super) const HIT_PART_ID: usize = 8;
/// Map data of a part: the map (+0x70) and the part's index among its collision parts (i16
/// +0x80); the map lists those parts at +0x6f0 (count +0x6e8), each with its hit data at +0x68.
pub(super) const HIT_PART_MAP: usize = 0x70;
pub(super) const HIT_PART_INDEX: usize = 0x80;
pub(super) const MAP_HIT_PARTS: usize = 0x6f0;
pub(super) const MAP_HIT_PART_COUNT: usize = 0x6e8;
pub(super) const MAP_PART_HIT_DATA: usize = 0x68;
/// Hit data making a part start without collision: filter id 0x18 (first byte), or +0x26 == 1.
pub(super) const HIT_DATA_DISABLE: usize = 0x26;
pub(super) const HIT_FILTER_NO_COLLISION: u8 = 0x18;
/// Part state byte: bit 1 = collision wanted.
pub(super) const HIT_PART_STATE: usize = 0x310;
pub(super) const HIT_STATE_WANTED: u8 = 2;
/// Bounds on the counts read from the game.
pub(super) const HIT_AREAS_MAX: usize = 64;
pub(super) const HIT_GROUPS_MAX: usize = 256;
pub(super) const HIT_PARTS_MAX: usize = 16_384;

// ---- Scene: weather, sky and characters' standby ----

/// `WorldAreaWeather` slot. A map load builds a new one whose weather is the old one's from before
/// any force (the saved weather at +0x94 while forced, else the current one at +0x28), unforced;
/// the common weather events then force again what their active weather lots call for.
pub(super) const WEATHER_SLOT: usize = 0x3d70410;
/// Current weather id (u16) and the forced flag (u8).
pub(super) const WEATHER_CURRENT_ID: usize = 0x2a;
pub(super) const WEATHER_FORCED: usize = 0xf9;
/// One-shot request, consumed by the next weather update: id (u16; `WEATHER_CLEAR` ends a force
/// and restores the saved weather), lifespan (f32, -1 = none), immediate (u8), then the pending
/// byte, written last. A force while already forced keeps the first force's saved weather.
pub(super) const WEATHER_REQUEST_ID: usize = 0x88;
pub(super) const WEATHER_REQUEST_LIFESPAN: usize = 0x8c;
pub(super) const WEATHER_REQUEST_IMMEDIATE: usize = 0x90;
pub(super) const WEATHER_REQUEST_PENDING: usize = 0x91;
pub(super) const WEATHER_CLEAR: u16 = u16::MAX;
/// u16: requests are only consumed while it is `u16::MAX`.
pub(super) const WEATHER_REQUEST_LOCK: usize = 0x21c;
/// Common event that forces the weather of each active weather lot, then waits for the lot to end.
/// Its instance holds the next instruction at +0xd0, its event header at +0xa8 (instruction count
/// +8, first instruction +0x10, relative) and its loaded file at +0xa0, whose +8 is the EMEVD data
/// (instruction table offset +0x28, argument data offset +0x78). Instructions are 0x20 bytes: bank
/// (u32), id (u32), argument length (u64), argument offset (u64).
pub(super) const WEATHER_LOT_EVENT: u32 = 1030;
pub(super) const EMK_EVENT_ID: usize = 0x30;
pub(super) const EMK_EVENT_NEXT_INSTRUCTION: usize = 0xd0;
pub(super) const EMK_EVENT_FILE: usize = 0xa0;
pub(super) const EMK_EVENT_HEADER: usize = 0xa8;
pub(super) const EMK_FILE_DATA: usize = 8;
pub(super) const EMEVD_INSTRUCTIONS: usize = 0x28;
pub(super) const EMEVD_ARGUMENTS: usize = 0x78;
pub(super) const EVENT_INSTRUCTION_COUNT: usize = 8;
pub(super) const EVENT_FIRST_INSTRUCTION: usize = 0x10;
pub(super) const INSTRUCTION_SIZE: usize = 0x20;
pub(super) const INSTRUCTION_ARG_LENGTH: usize = 8;
pub(super) const INSTRUCTION_ARG_OFFSET: usize = 0x10;
/// `CSWorldSceneDrawParamManager` slot and vtable: a list (head node at +0x30; node next +0, entry
/// +0x10) of one `CSWorldAreaBlockSceneDrawParam` (vtable below) per loaded area.
pub(super) const SCENE_DRAW_SLOT: usize = 0x3d765e8;
pub(super) const SCENE_DRAW_VTABLE: usize = 0x2b5a4a0;
pub(super) const SCENE_DRAW_LIST: usize = 0x30;
pub(super) const SCENE_DRAW_NODE_ENTRY: usize = 0x10;
pub(super) const SCENE_AREA_VTABLE: usize = 0x2b5a200;
/// Areas walked at most.
pub(super) const SCENE_AREAS_MAX: usize = 64;
/// An area's event gparam override: pending (u8), requested id (i32), active id (i32, -1 = none).
/// The next frame update replaces the active override with the requested one. A new area starts
/// with none, and only an event command clears one.
pub(super) const GPARAM_PENDING: usize = 0x118;
pub(super) const GPARAM_REQUESTED: usize = 0x11c;
pub(super) const GPARAM_ACTIVE: usize = 0x120;
pub(super) const GPARAM_NONE: i32 = -1;
/// `WorldChrMan`'s character sets: pointers at +0x1ded8; a set holds its capacity (u32) at +0x10
/// and its entries (16 bytes, character first) at +0x18.
pub(super) const CHR_SETS: usize = 0x1ded8;
pub(super) const CHR_SET_COUNT: usize = 196;
pub(super) const CHR_SET_CAPACITY: usize = 0x10;
pub(super) const CHR_SET_ENTRIES: usize = 0x18;
pub(super) const CHR_SET_ENTRY_SIZE: usize = 0x10;
/// Entries per set walked at most.
pub(super) const CHR_SET_CAPACITY_MAX: usize = 4096;
/// ChrModules+0x58, the event module ([`EVENT_VTABLE`]): flags (u32) at +0x24, bit 2 = the
/// special standby has ended (set by an event command, cleared only by the constructor).
pub(super) const CHR_EVENT_MODULE: usize = 0x58;
pub(super) const CHR_EVENT_FLAGS: usize = 0x24;
pub(super) const STANDBY_ENDED: u32 = 4;

// ---- Fall state ----

/// ChrIns+0x1c7 bit 7: no gravity while faded out. A fall death sets it; when the fade reaches 0,
/// physics +0x1d3 is set and gravity is disabled every frame, and only event commands clear it.
/// A retained player would freeze mid-air on its next real fall.
pub(super) const CHR_TINT_FLAGS: usize = 0x1c7;
pub(super) const TINT_ALPHA_NO_GRAVITY: u8 = 0x80;
pub(super) const PHYSICS_MODULE: usize = 0x68;
pub(super) const PHYSICS_VTABLE: usize = 0x2a3e890;
pub(super) const PHYSICS_FADE_GRAVITY_OFF: usize = 0x1d3;
pub(super) const PHYSICS_GRAVITY_OFF_SEEN: usize = 0x1d7;
/// ChrModules+0x70 `CSChrFallModule`. Its constructor zeroes +0x10..+0x1e: +0x18 fall timer,
/// +0x1c stuck-fall check, +0x1d forced maximum fall height (set by a fall death's animation event,
/// never cleared on a living character), +0x1e fall motion off.
pub(super) const FALL_MODULE: usize = 0x70;
pub(super) const FALL_MODULE_VTABLE: usize = 0x2a3c8b0;
pub(super) const FALL_STATE: usize = 0x10;
pub(super) const FALL_STATE_FRESH: [u8; 0xf] = [0; 0xf];

// ---- Choice, sound and music ----

/// `CSEventMan`+0xe0 retry manager; its +0x18 retry point is 0 when no Stake / grace choice opens.
pub(super) const RETRY_MANAGER: usize = 0xe0;
pub(super) const RETRY_POINT: usize = 0x18;
/// `CSEventMan` vtable (checked before the retry pick is called).
pub(super) const EVENT_MAN_VTABLE: usize = 0x2a74b28;
/// `CSEventMan`+0x60 `CSEventSosSignCtrl` (vtable below), whose +0x48 is the `CS::SosSignMan`
/// (vtable below). Its summon requests wait on the list at +0x60 (count +0x68) for the arrival
/// delay (10 s); then the NPC is created and joins the party.
pub(super) const EVENT_SOS_SIGN_CTRL: usize = 0x60;
pub(super) const SOS_SIGN_CTRL_VTABLE: usize = 0x2a7a448;
pub(super) const SOS_CTRL_SIGN_MAN: usize = 0x48;
pub(super) const SOS_SIGN_MAN_VTABLE: usize = 0x2a8f670;
pub(super) const SOS_PENDING_SUMMONS: usize = 0x68;
/// `(retry manager) -> retry point`: the nearest respawnable Stake, or 0.
pub(super) const RETRY_PICK: usize = 0x6094a0;
pub(super) const RETRY_PICK_ENTRY: [u8; 8] = [0x48, 0x89, 0x6c, 0x24, 0x18, 0x57, 0x48, 0x83];
/// `CSSoundImp` slot and vtable. +0x350 is a sound fade timer that the stock choice step sets to
/// 1.5 s, used here only as a marker of that step.
pub(super) const LOAD_HELPER_SLOT: usize = 0x3d8ad68;
pub(super) const SOUND_VTABLE: usize = 0x2bc7e30;
pub(super) const CHOICE_TIMER: usize = 0x350;
pub(super) const CHOICE_TIMER_STAGED: u32 = 1.5_f32.to_bits();
/// The sound engine singleton and its setter for the Wwise state "IsVisibleRetryDialog"
/// `(engine, yes)`.
pub(super) const SOUND_ENGINE_SLOT: usize = 0x3d8b348;
pub(super) const SET_RETRY_DIALOG_SOUND: usize = 0xdc71f0;
pub(super) const SET_RETRY_DIALOG_SOUND_ENTRY: [u8; 8] =
    [0x48, 0x89, 0x5c, 0x24, 0x18, 0x57, 0x48, 0x83];
/// `CSSoundBgmController` at `CSSoundImp`+0x328. The boss-music event command stores a one-shot
/// request (+0x1f4 state, -9999 = none, -1 = stop) that the music update consumes. A fight script
/// stopped by the event restart never sends its stop, so the boss track would keep playing and
/// the "in battle" bytes (+3..+6, rebuilt each frame) would make the menu refuse the map.
pub(super) const BGM_CONTROLLER: usize = 0x328;
pub(super) const BGM_PLAYING: usize = 3;
pub(super) const BGM_REQUEST_STATE: usize = 0x1f4;
pub(super) const BGM_NO_REQUEST: i32 = -9999;
pub(super) const BGM_STOP: i32 = -1;
/// The death step with a retry point: state 0 fades plate 2 to black and enters state 1, which
/// only waits for that fade before state 2 opens the dialog.
pub(super) const STATE_IDLE: u8 = 0;
pub(super) const STATE_CHOICE_FADE: u8 = 1;
pub(super) const STATE_CHOICE_OPEN: u8 = 2;

// ---- Bloodstain ----

/// `CSEventMan`+0x80 `CSEventBloodStainCtrl`, whose +8 owns the world stain. A stock death
/// records it and sets GameDataMan+0x40; a map reload respawns the pickup through
/// [`BLOODSTAIN_REFRESH`] `(stain, 1)`.
pub(super) const BLOODSTAIN_CTRL: usize = 0x80;
pub(super) const BLOODSTAIN_CTRL_VTABLE: usize = 0x2a76ab0;
pub(super) const BLOODSTAIN_STAIN: usize = 8;
pub(super) const BLOODSTAIN_INSTANCE: usize = 0x38;
pub(super) const BLOODSTAIN_RECORDED: usize = 0x40;
pub(super) const BLOODSTAIN_REFRESH: usize = 0x6ef510;
pub(super) const BLOODSTAIN_REFRESH_ENTRY: [u8; 8] =
    [0x40, 0x53, 0x55, 0x56, 0x57, 0x41, 0x56, 0x48];

// ---- Fade plate ----

/// The fade manager slot, its vtable and its plate's, as the stock death caller uses them (the
/// plate's timed-fade object is an `FD4Time`, [`FD4_TIME_VTABLE`]).
pub(super) const FADE_SLOT: usize = 0x3d793d0;
pub(super) const FADE_MANAGER_VTABLE: usize = 0x2b6f818;
pub(super) const FADE_PLATE_VTABLE: usize = 0x2b6f310;

// ---- Native signatures ----

/// `AREA_INFO` / `AREA_MSB`: `(map owner, &block) -> area or map data`, 0 when not found.
pub(super) type LookupArea = unsafe extern "system" fn(usize, *const u32) -> usize;
/// The player's placement virtual (`PLACE_PLAYER`): `(player, &position, &rotation, 1)`.
pub(super) type Place =
    unsafe extern "system" fn(usize, *const super::Vector, *const super::Vector, u8);

// ---- Singletons and pointer chains (checked reads; any thread) ----

/// The non-null pointer stored at `addr`.
pub(super) fn pointer_at(addr: usize) -> Option<usize> {
    er_patch::mem::read::<usize>(addr).filter(|&p| p != 0)
}

/// The non-null pointer in the executable's static slot at `addr` (a singleton slot). Image data
/// is always mapped, so it is read directly; what it points to still needs a checked read.
pub(super) fn slot_pointer(addr: usize) -> Option<usize> {
    er_patch::mem::read_image_slot(addr).filter(|&p| p != 0)
}

fn has_vtable(object: usize, base: usize, vtable: usize) -> bool {
    er_patch::mem::read::<usize>(object) == Some(base + vtable)
}

/// The non-null pointer stored at `addr` whose object has the vtable `base + vtable`.
pub(super) fn object_at(addr: usize, base: usize, vtable: usize) -> Option<usize> {
    pointer_at(addr).filter(|&p| has_vtable(p, base, vtable))
}

pub(super) fn world(base: usize) -> Option<usize> {
    slot_pointer(base + WORLD_SLOT)
}

/// The main player (`WorldChrMan` -> `PlayerIns`).
pub(super) fn main_player(base: usize) -> Option<usize> {
    world(base).and_then(|world| pointer_at(world + MAIN_PLAYER))
}

/// `GameMan`. No vtable check; every write to it goes through `state::write`, which refuses
/// non-data pages.
pub(super) fn game_man(base: usize) -> Option<usize> {
    slot_pointer(base + GAME_MAN_SLOT)
}

/// `CSEventMan`, vtable-checked.
pub(super) fn event_man(base: usize) -> Option<usize> {
    slot_pointer(base + EVENT_MAN_SLOT).filter(|&p| has_vtable(p, base, EVENT_MAN_VTABLE))
}

/// The Lua event proxy (`LuaEventMan` +8), vtable-checked.
pub(super) fn lua_proxy(base: usize) -> Option<usize> {
    slot_pointer(base + LUA_EVENT_SLOT)
        .and_then(|lua| object_at(lua + LUA_PROXY, base, LUA_PROXY_VTABLE))
}
