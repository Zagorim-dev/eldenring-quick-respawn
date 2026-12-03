# Quick Respawn: advanced settings

`quick_respawn.ini` lists only the main settings. Everything below is optional. To use one, add
its line anywhere in `quick_respawn.ini` and save. A line you add replaces the value that
`respawn_speed` or `faster_loading_screens` would give it; the log lists these as `overridden`.
An invalid value keeps the normal one and is reported in the log, as is a setting that does
nothing with your other settings.

## Changing settings while the game runs

Changes apply about two seconds after you save the file, without a restart. A change made while
you are dying or respawning applies right after that respawn.

- `quick_respawn = disabled` pauses quick respawn: deaths use the normal loading screen and the
  game's own "YOU DIED" time again. `boss_only` or `enabled` turns it back on.
- If quick respawn switched itself off after an internal error, it stays off until the game
  restarts.
- If quick respawn was kept off because the game crashed during one last time, set
  `disable_after_crash = false`, or set `quick_respawn = disabled`, save, wait two seconds, then
  set it back and save. The log says when it is allowed again.

The file may be saved as UTF-8 or UTF-16. A file that cannot be read is never overwritten.

## What each `respawn_speed` sets

| Setting | `safe` | `fast` (default) | `instant` |
|---|---|---|---|
| `death_timed_cover` | `false` | `true` | `true` |
| `death_speed` | `1` | `2` | `8` |
| `you_died_seconds` | `game` | `0` | `0` |
| `fast_cover` | `false` | `true` | `true` |
| `fast_uncover` | `false` | `false` | `true` |
| `stand_up_speed` | `1` | `2` | `20` |
| `skip_boss_voice_lines` | `false` | `true` | `true` |
| `cut_boss_voice_lines` | `false` | `false` | `true` |

Anything that makes the respawn come sooner (a `death_speed` above 1, `death_timed_cover` with
`fast_cover`, a `you_died_seconds` below the game's 3.8) also shortens the time in which a boss
that dies after you (poison, scarlet rot, bleed, or dying at the same moment) still counts as
defeated. Only `safe` keeps the game's own timing for it.

## Death and respawn timing

| Setting | Values | What it does |
|---|---|---|
| `death_timed_cover` | `true` / `false` | `true`: the cover starts during your death, once "YOU DIED" has been fully shown for 1 second and the game's 1.5-second dead pose has played (right away with `fast_cover`). The death animation plays at `death_speed`. `false`: your death plays exactly as in the game and the cover starts when the game would start its loading screen. |
| `death_speed` | `1` to `8` | With `death_timed_cover = true`: speed of your death animation. `1` is the game's own. |
| `you_died_seconds` | `0` to `10`, or `game` | Seconds "YOU DIED" stays before the respawn starts. `game` leaves the game's own time (3.8) alone. Any number changes the game's own setting, so it also applies to deaths that use the normal loading screen. With `death_timed_cover = true`, a long time keeps the covered screen waiting. |
| `fast_cover` | `true` / `false` | No waits of the mod's own before the world shows: the cover comes in within 0.15 seconds, starts as soon as "YOU DIED" appears (with `death_timed_cover`), the game's 1.5-second dead pose is cut. A boss's line is still waited for unless `skip_boss_voice_lines` or `cut_boss_voice_lines` is `true`. |
| `fast_uncover` | `true` / `false` | The world opens in about 0.15 seconds, the stand-up plays at 20x (`stand_up_speed` is then ignored), and the world opens without waiting for the scenery to finish fading in. |
| `stand_up_speed` | `1` to `20` | Speed of the stand-up animation. `1` is the game's own 2-second stand-up. |
| `fade_in_timeout_ms` | `0` to `4500` (default `3000`) | Safety limit on how long the screen stays covered after the revive, for example if you keep moving the camera. Values shorter than the stand-up may show it. |

## Boss lines when you die

| Setting | Values | What it does |
|---|---|---|
| `skip_boss_voice_lines` | `true` / `false` | `false`: a boss's line when you die (Margit's taunt, ...) plays to its end, up to 8 seconds, before the respawn starts. `true`: the respawn starts at once and the line goes on during it. |
| `cut_boss_voice_lines` | `true` / `false` | `true`: the respawn starts at once and the line is silenced when it starts (whatever `skip_boss_voice_lines` says). |

## Cover look

| Setting | Values | What it does |
|---|---|---|
| `fog_in_seconds` | `0` to `0.8` (default `0.55`) | `grey_fog` and `gold_fog`: the fog coming in. |
| `fog_out_seconds` | `0` to `2` (default `0.9`) | `grey_fog` and `gold_fog`: the fog clearing (cut to 0.15 seconds by `fast_uncover`). |
| `black_fade_duration` | `0` to `0.8` (default `0.12`) | `black`: the fade each way. Also used whenever a cover cannot be drawn. |

The cover is drawn by the DLL itself, in a small Direct3D 12 pass just before each frame is
shown, and only while it is on screen. If it cannot be drawn (an unusual display format, or
another tool wrapping the game's frames), the respawn uses the black fade and the log says why
in a line starting with `cover:`.

## Other

| Setting | Values | What it does |
|---|---|---|
| `choice_without_blackout` | `true` (default) / `false` | Show the Stake of Marika / site of grace choice without fading to black first. |
| `disable_after_crash` | `true` (default) / `false` | If the game crashed during a quick respawn, keep quick respawn off for the next launch. Checked at launch; setting it to `false` while the game runs turns quick respawn back on for the current launch. |
| `fast_loading` | `true` / `false` | Part of `faster_loading_screens`: no 60 fps cap while the screen is black (loading screens and the black part of a quick respawn). Another mod's frame rate setting is left alone. |
| `parallel_loading_setup` | `true` / `false` | Part of `faster_loading_screens`: set up the map geometry in one frame instead of over ~70. |
| `fast_weather_transitions` | `true` / `false` | Part of `faster_loading_screens`: finish a weather change while black instead of waiting up to 15 seconds. |

The loading-screen options act only while the screen is fully black. If another mod in the game
already runs the same changes, it keeps them and this DLL leaves them off.

`kill_key` accepts `F1` to `F24` only (letter and number keys are game controls). A press while
you are dying, respawning or loading, or while the game window is not in front, is ignored.

## When the screen fades back in

Quick respawn starts once your character and camera have been ready for five seconds after
loading a save; until then, deaths use the normal respawn.

With a cover (every effect but `black`), the uncover starts once the world reset is done and the
camera is placed behind the character, as the stand-up starts. With the black fade, the screen
stays black until:

1. the world reset has finished and the character is at the grace or Stake;
2. the stand-up animation has finished;
3. the camera has been placed behind the character and has stopped moving.

With the game's own stand-up speed this takes a bit over 2 seconds. `fade_in_timeout_ms` is only
a safety limit: if these steps take longer, the screen fades in anyway, and after 5 seconds of
black it always does.

## Respawning at the fog gate

With `respawn_at_gate = true`, a boss death that the quick respawn handles puts you in front of
the fog gate, also when a Stake of Marika is in reach: the Stake / grace choice is not shown. It
works the same with `boss_only` and `enabled` and at every `respawn_speed`, also when the boss
dies just after you.
Deaths outside a boss fight, and deaths that use the normal loading screen, respawn as in the
game (with its choice, if there is a Stake).

## Log

`quick_respawn.log` sits next to the DLL; the previous session is kept as
`quick_respawn.prev.log`. `log_level` sets how much it records:

- `error`: startup failures, internal errors, crash detection, and every quick respawn that
  failed after it had started (where and why, and the respawn's state at that moment). The
  game's own respawn then takes over, and quick respawn stays on for the next death.
- `normal`: also startup and settings changes.
- `verbose` (default): also one line per quick respawn and per normal-respawn fallback, with
  the reason. Keep it when you report a problem.
- `off`: nothing.

## Safety

- The DLL checks the game version and the exact code bytes it calls before enabling. Any
  mismatch leaves the game untouched and is logged.
- An internal error inside a respawn switches the mod off for the rest of the session; deaths
  then use the normal respawn.
- Each quick respawn has watchdogs. If the revive does not finish, or the character is lost
  during it (for example you quit to the title screen), the screen fades back in and the game
  falls back to its own respawn. Quick respawn stays on for the next death.
- If the game stops running its death sequence for 10 seconds in the middle of a quick respawn,
  a background thread uncovers the screen and ends that respawn.
- Deaths in places with an unusually large number of map scripts use the normal respawn.
- While a respawn is in progress, `quick_respawn.busy` exists next to the DLL. If the game
  crashes before it is removed, the next launch reports it and, with `disable_after_crash =
  true`, stays off for that one launch or until you turn it back on in the settings.
