//! The player's follow camera: snapping it behind the player, waiting until it is still, and
//! projecting the character for the cover's sparks. Main thread, read-mostly game access.

use std::cell::Cell;

use super::*;

/// `WorldChrMan` -> `ChrCam` -> `ChrExFollowCam`: its orbit target points and angles.
const CHR_CAM: usize = 0x1ecf0;
const FOLLOW_CAM: usize = 0x60;
const FOLLOW_TARGET: usize = 0xe0;
const FOLLOW_ANGLES: usize = 0x150;
/// `ChrCam` vtable, reset request, camera type (7 = death camera, 0 for the living player), the
/// death camera's target, and the rendered view matrix (rows right, up, forward, position).
const CHR_CAM_VTABLE: usize = 0x2a2ca18;
const CAMERA_RESET_REQUEST: usize = 0x78;
const CAMERA_TYPE: usize = 0x7c;
const DEATH_CAMERA: u32 = 7;
const DEATH_CAMERA_TARGET: usize = 0x1128;
const CAMERA_VIEW: usize = 0x10;
/// ChrModules+0x18 `CSChrTimeActModule`: ten {anim id, play time, play time, length} entries at
/// +0x20, read index +0xc4.
const TIME_ACT: usize = 0x18;
const TIME_ACT_VTABLE: usize = 0x2a39680;
const ANIM_QUEUE: usize = 0x20;
const ANIM_QUEUE_LEN: usize = 10;
const ANIM_ENTRY: usize = 16;
const ANIM_READ_INDEX: usize = 0xc4;
/// The follow camera's target must be this close to the player to count as following it.
const CAMERA_TARGET_RADIUS_M: f32 = 4.0;
/// Stillness: the camera's catch-up tail moves 3-7 mm per frame, which must not count as still.
pub(super) const CAMERA_STILL_RADIUS_M: f32 = 0.01;
pub(super) const CAMERA_STILL_ANGLE_RAD: f32 = 0.003;
pub(super) const CAMERA_STILL_MS: u64 = 120;
/// Without the stand-up seen this long into the camera wait, it already ended (a sped-up one
/// lasts ~0.1 s).
pub(super) const GET_UP_MISSED_MS: u64 = 250;
const CAMERA_STILL_SAMPLES: u8 = 3;
/// Height of the body centre above the player's position, m (the spark column's centre).
pub(super) const SPARK_BODY_M: f32 = 0.9;
/// Camera-to-body distance the shader's spark column is sized at (`grace.hlsl`).
pub(super) const SPARK_REF_M: f32 = 3.5;
/// The game's vertical field of view: tan(fov / 2).
pub(super) const TAN_HALF_FOV: f32 = 0.4452;
/// Nearest body distance the sparks follow (closer: behind or inside the camera).
const SPARK_MIN_Z: f32 = 0.3;

thread_local! {
    /// The camera wait of the current revive (main thread).
    pub(super) static CAMERA_SETTLE: Cell<CameraSettle> =
        const { Cell::new(CameraSettle::new(0)) };
}

pub(super) fn player_position(player: usize) -> Option<[f32; 3]> {
    mem::read::<usize>(player + CHR_MODULES)
        .filter(|&p| p != 0)
        .and_then(|modules| mem::read::<usize>(modules + PHYSICS_MODULE))
        .filter(|&p| p != 0)
        .and_then(|physics| mem::read::<[f32; 3]>(physics + PHYSICS_POSITION))
}

/// The rendered view matrix (rows right, up, forward, position) of a live `ChrCam`.
pub(super) fn camera_view(camera: usize) -> Option<[[f32; 4]; 4]> {
    mem::read(camera + CAMERA_VIEW)
}

/// Projects the character's body centre with this frame's camera and hands it to the cover, so
/// the sparks follow the character. Skipped when anything is unreadable.
pub(super) fn update_spark_anchor(base: usize, aspect: f32) {
    let Some(world) = world(base) else {
        return;
    };
    let Some(player) = pointer_at(world + MAIN_PLAYER) else {
        return;
    };
    let Some(view) = chr_cam(base, world).and_then(camera_view) else {
        return;
    };
    // The view is in the frame of the player's physics position (as `follow_pose` compares them).
    let Some(position) = player_position(player) else {
        return;
    };
    if let Some((ndc, scale)) = project_body(&view, position, aspect) {
        cover::set_spark_anchor(ndc, scale);
    }
}

/// The body centre above `position` in normalized device coordinates (x right, y up) and the
/// spark scale (reference distance / distance). None behind or too close to the camera.
pub(super) fn project_body(
    view: &[[f32; 4]; 4],
    position: [f32; 3],
    aspect: f32,
) -> Option<([f32; 2], f32)> {
    let body = [position[0], position[1] + SPARK_BODY_M, position[2]];
    let [cx, cy, cz, _] = view[3];
    let d = [body[0] - cx, body[1] - cy, body[2] - cz];
    let dot = |row: [f32; 4]| d[0] * row[0] + d[1] * row[1] + d[2] * row[2];
    let (x, y, z) = (dot(view[0]), dot(view[1]), dot(view[2]));
    if !(z > SPARK_MIN_Z && aspect > 0.0) {
        return None;
    }
    let ndc = [x / (z * TAN_HALF_FOV * aspect), y / (z * TAN_HALF_FOV)];
    (ndc.iter().all(|v| v.is_finite())).then_some((ndc, SPARK_REF_M / z))
}

/// One sample of the follow camera.
#[derive(Clone, Copy)]
pub(super) struct FollowPose {
    pub(super) camera: usize,
    /// Orbit target, raw position, the two smoothed copies and the rendered camera position, in
    /// the same unwrapped frame even if the player crosses a floating-origin boundary.
    pub(super) points: [[f32; 3]; 5],
    /// Follow-camera pitch / yaw, then rendered yaw / pitch.
    pub(super) angles: [f32; 4],
}

/// Live, vtable-checked `ChrCam` of this world.
pub(super) fn chr_cam(base: usize, world: usize) -> Option<usize> {
    mem::read::<usize>(world + CHR_CAM)
        .filter(|&camera| camera != 0 && mem::read::<usize>(camera) == Some(base + CHR_CAM_VTABLE))
}

/// Asks the game to snap the camera behind the player on its next update.
pub(super) fn request_camera_reset(base: usize, world: usize) -> bool {
    chr_cam(base, world).is_some_and(|camera| {
        // A death declared mid-fall leaves the camera in its death mode (type 7), which ignores
        // the reset request. Return it to the living player's mode (type 0) first.
        if mem::read::<u32>(camera + CAMERA_TYPE) == Some(DEATH_CAMERA) {
            write(camera + CAMERA_TYPE, &0_u32.to_le_bytes());
            write(camera + DEATH_CAMERA_TARGET, &0_usize.to_le_bytes());
        }
        write(camera + CAMERA_RESET_REQUEST, &[1])
    })
}

/// The player's current TimeAct animation: (id, play time, length).
pub(super) fn current_animation(base: usize, player: usize) -> Option<(i32, f32, f32)> {
    let modules = mem::read::<usize>(player + CHR_MODULES).filter(|&p| p != 0)?;
    let time_act = mem::read::<usize>(modules + TIME_ACT)
        .filter(|&p| p != 0 && mem::read::<usize>(p) == Some(base + TIME_ACT_VTABLE))?;
    let index = mem::read::<u32>(time_act + ANIM_READ_INDEX)? as usize % ANIM_QUEUE_LEN;
    let entry = time_act + ANIM_QUEUE + index * ANIM_ENTRY;
    let (id, time, length) = (
        mem::read::<i32>(entry)?,
        mem::read::<f32>(entry + 4)?,
        mem::read::<f32>(entry + 0xc)?,
    );
    (time.is_finite() && length.is_finite()).then_some((id, time, length))
}

/// Stand-up progress after the stand-up request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GetUp {
    Waiting,
    Playing,
    Done,
}

pub(super) fn distance_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

/// Absolute difference of two angles, wrapped to 0..=pi.
pub(super) fn angle_distance(a: f32, b: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    ((a - b + PI).rem_euclid(TAU) - PI).abs()
}

/// The follow camera now, if it follows this player and is not about to reset.
pub(super) fn follow_pose(base: usize, world: usize, player: usize) -> Option<FollowPose> {
    let chr_cam = chr_cam(base, world)?;
    // A pending reset has not been applied yet; the camera is about to jump.
    if mem::read::<u8>(chr_cam + CAMERA_RESET_REQUEST) != Some(0) {
        return None;
    }
    let camera = mem::read::<usize>(chr_cam + FOLLOW_CAM).filter(|&pointer| pointer != 0)?;
    let raw = mem::read::<[[f32; 4]; 4]>(camera + FOLLOW_TARGET)?;
    let [follow_pitch, follow_yaw] = mem::read::<[f32; 2]>(camera + FOLLOW_ANGLES)?;
    let view = camera_view(chr_cam)?;
    let [fx, fy, fz, _] = view[2];
    let angles = [
        follow_pitch,
        follow_yaw,
        fx.atan2(fz),
        fy.clamp(-1.0, 1.0).asin(),
    ];
    let position = player_position(player)?;
    let [x, y, z, _] = raw[0];
    if distance_sq([x, y, z], position) > CAMERA_TARGET_RADIUS_M.powi(2) {
        return None;
    }
    let [ox, oy, oz] = mem::read::<[f32; 3]>(player + CHR_ORIGIN)?;
    let [r0, r1, r2, r3] = raw;
    let points = [r0, r1, r2, r3, view[3]].map(|[x, y, z, _]| [x - ox, y - oy, z - oz]);
    points
        .iter()
        .flatten()
        .chain(&angles)
        .chain(&position)
        .all(|v| v.is_finite())
        .then_some(FollowPose {
            camera,
            points,
            angles,
        })
}

/// Waits for the stand-up to finish and then for the camera to be still.
#[derive(Clone, Copy)]
pub(super) struct CameraSettle {
    started: u64,
    stable_since: u64,
    samples: u8,
    anchor: Option<FollowPose>,
    pub(super) get_up: GetUp,
}

impl CameraSettle {
    pub(super) const fn new(now: u64) -> Self {
        Self {
            started: now,
            stable_since: now,
            samples: 0,
            anchor: None,
            get_up: GetUp::Waiting,
        }
    }

    /// Tracks the stand-up animation; true once, when it has just finished. The camera follows
    /// the rising character, so stillness counts only after. Another animation
    /// [`GET_UP_MISSED_MS`] into the wait means a fast stand-up already ended unseen.
    pub(super) fn track_get_up(&mut self, now: u64, animation: Option<(i32, f32, f32)>) -> bool {
        let finished = match (self.get_up, animation) {
            (GetUp::Done, _) => return false,
            (_, Some((ALIVE_MOTION, time, length))) => {
                self.get_up = GetUp::Playing;
                time >= length
            }
            (GetUp::Playing, Some(_)) => true,
            // Still dead (death animation 17xxx or the dead idle 18xxx): the stand-up is to come.
            (GetUp::Waiting, Some((id, _, _))) => {
                !matches!(id / 1000, 17 | 18)
                    && now.saturating_sub(self.started) >= GET_UP_MISSED_MS
            }
            _ => false,
        };
        if finished {
            self.get_up = GetUp::Done;
            self.anchor = None;
            self.samples = 0;
            self.stable_since = now;
        }
        finished
    }

    /// Whether the camera has settled, or `max_wait` ms have passed since the wait began (a
    /// camera that never settles must not trap the player behind the fade).
    pub(super) fn ready(&mut self, now: u64, pose: Option<FollowPose>, max_wait: u64) -> bool {
        if now.saturating_sub(self.started) >= max_wait {
            return true;
        }
        if self.get_up != GetUp::Done {
            return false;
        }
        let Some(pose) = pose else {
            self.anchor = None;
            return false;
        };
        if self.anchor.is_some_and(|anchor| still(&anchor, &pose)) {
            self.samples = self.samples.saturating_add(1);
            return self.samples >= CAMERA_STILL_SAMPLES
                && now.saturating_sub(self.stable_since) >= CAMERA_STILL_MS;
        }
        self.anchor = Some(pose);
        self.stable_since = now;
        self.samples = 1;
        false
    }
}

fn still(anchor: &FollowPose, pose: &FollowPose) -> bool {
    anchor.camera == pose.camera
        && anchor
            .points
            .into_iter()
            .zip(pose.points)
            .all(|(a, b)| distance_sq(a, b) <= CAMERA_STILL_RADIUS_M.powi(2))
        && anchor
            .angles
            .into_iter()
            .zip(pose.angles)
            .all(|(a, b)| angle_distance(a, b) <= CAMERA_STILL_ANGLE_RAD)
}
