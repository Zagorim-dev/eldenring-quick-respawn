# Quick Respawn: advanced settings

`quick_respawn.ini` lists only the main settings. Everything below is optional. To use one, add
its line anywhere in `quick_respawn.ini` and save. A line you add replaces the value that
`respawn_speed` or `faster_loading_screens` would give it; the log lists these as `overridden`.
An invalid value keeps the normal one and is reported in the log, as are a line that is not a
setting and a setting that does nothing with your other settings. The exception is
`quick_respawn`: it takes `disabled`, `boss_only` or `enabled` (`false` and `true` also work, as
`disabled` and `enabled`), and an invalid value switches it off, unless another line sets it.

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
| `death_speed` | `1` | `2` | `8` |
| `you_died_seconds` | `game` | `2` | `0` |
| `fast_cover` | `false` | `true` | `true` |
| `fast_uncover` | `false` | `false` | `true` |
| `stand_up_speed` | `1` | `2` | `20` |
| `boss_voice_lines` | `wait` | `play_on` | `cut` |
| `fog_in_seconds` | `0.55` | `0.15` | `0.15` |
| `fog_out_seconds` | `0.9` | `0.9` | `0.15` |

Anything that makes the respawn come sooner (a `death_speed` above 1, a `you_died_seconds` other
than `game`) also shortens the time in which a boss that dies after you (poison,
scarlet rot, bleed, or dying at the same moment) still counts as defeated. Only `safe` keeps the
game's own timing for it.

## Death and respawn timing

| Setting | Values | What it does |
|---|---|---|
| `death_speed` | `1` to `8` | Speed of your death animation. `1` is the game's own. "YOU DIED" appears at a fixed point of the animation, so a faster death also brings it sooner. |
| `you_died_seconds` | `0` to `10`, or `game` | When the respawn starts. A number: seconds from the moment the "YOU DIED" letters start to appear until the cover comes in. The letters take about 1.3 seconds to fade in and the game fades them out again after 3 to 3.5 seconds: `0` hides them at once, `2` leaves them readable for a moment, and above about `3` you only wait longer on your dead character (`5` is about the game's own wait). `game`: the game's own timing, untouched; the cover starts when the game would start its loading screen. |

`death_speed` and `you_died_seconds` are independent: `death_speed = 1` with `you_died_seconds =
game` is exactly the game's death, and each can be changed without the other.

With a number:

- A death that ends in the Stake of Marika choice or in the normal loading screen waits for
  that time as well.
- A time under `1.5` also ends the game's 1.5-second pause on your dead character as soon as
  the screen is covered.
- With `quick_respawn = boss_only`, deaths outside a boss fight are not touched: they keep the
  game's own speed and "YOU DIED" time.

| Setting | Values | What it does |
|---|---|---|
| `fast_cover` | `true` / `false` | The shortest covered time: no minimum time in the dark and no pause before the world opens, and the Grace lights come in within 0.15 seconds. It does not change when the cover starts (`you_died_seconds`), the fog times, or the wait for a boss's line. |
| `fast_uncover` | `true` / `false` | The world opens without waiting for the scenery to finish fading in, and the Grace lights clear at full speed. It does not change the fog times or `stand_up_speed`. |
| `stand_up_speed` | `1` to `20` | Speed of the stand-up animation. `1` is the game's own 2-second stand-up. |
| `fade_in_timeout_ms` | `0` to `4500` (default `3000`) | Safety limit on the wait for the stand-up and the camera after the revive, for example if you keep moving the camera. It matters mostly when a cover cannot be drawn and the plain black fade stands in. |

## Boss lines when you die

| Setting | Values | What it does |
|---|---|---|
| `boss_voice_lines` | `wait` / `play_on` / `cut` | What happens to a boss's line when you die (Margit's taunt, ...). `wait`: it plays to its end, up to 8 seconds, before the respawn starts. `play_on`: the respawn starts at once and the line goes on during it. `cut`: the respawn starts at once and the line is silenced. |

## Cover look

| Setting | Values | What it does |
|---|---|---|
| `fog_in_seconds` | `0` to `0.8` | `grey_fog` and `gold_fog`: the fog coming in. |
| `fog_out_seconds` | `0` to `2` | `grey_fog` and `gold_fog`: the fog clearing. |

The `black` fade has one fixed, short time each way.

A setting you write is used exactly as written, under every `respawn_speed` and with
`fast_cover` and `fast_uncover`.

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

Every effect, `black` included, works the same way: the world opens once the world reset is done,
the camera is placed behind the character and the scenery around the respawn point has finished
fading in (`fast_uncover` does not wait for the scenery). The stand-up starts at the same moment,
so you see it as after a normal respawn.

Only when a cover cannot be drawn and the game's plain black fade stands in, the screen stays
black until the stand-up has finished and the camera has stopped moving; `fade_in_timeout_ms`
bounds that wait. After 5 seconds the screen always opens.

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
