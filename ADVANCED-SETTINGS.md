# Quick Respawn: all settings

Edit `quick_respawn.ini` and save. Changes apply about two seconds later, without restarting the
game.

## Main settings

These are already in `quick_respawn.ini`.

| Setting | Values | Default | What it does |
|---|---|---|---|
| `quick_respawn` | `disabled` / `boss_only` / `enabled` | `boss_only` | Which deaths skip the loading screen: none, only those in a boss fight, or any death close to where you respawn. |
| `respawn_effect` | `black` / `grace` / `grace_veil` / `gold_fog` / `grey_fog` | `black` | What hides the world reset: a plain fade, a grace light, the same light over your death scene, or a fog wall. |
| `respawn_speed` | `safe` / `fast` / `instant` | `fast` | How quickly you are back up. `safe` keeps the game's own death timing. |
| `respawn_at_gate` | `true` / `false` | `false` | After a boss death, respawn in front of the fog gate (bosses without one: the normal respawn). |
| `kill_key` | `F1` to `F24`, or `off` | `off` | A key that kills your character, for practice. |
| `faster_loading_screens` | `true` / `false` | `true` | Shortens the loading screens that remain. |
| `log_level` | `verbose` / `normal` / `error` / `off` | `verbose` | How much `quick_respawn.log` records. |

The settings below are optional and not in the file. To use one, add a line such as
`death_speed = 3` anywhere in it.

## Respawn

`respawn_speed` already sets these. A line you add replaces its value.

| Setting | Values | `safe` | `fast` | `instant` | What it does |
|---|---|---|---|---|---|
| `death_speed` | `1` to `8` | `1` | `2` | `8` | Speed of your death animation. `1` is normal. |
| `you_died_seconds` | `0` to `10`, or `game` | `game` | `2` | `0` | Seconds from "YOU DIED" appearing to the respawn. `game` keeps the normal timing. |
| `fast_cover` | `true` / `false` | `false` | `true` | `true` | Keeps the screen covered for as short a time as possible. |
| `fast_uncover` | `true` / `false` | `false` | `false` | `true` | Shows the world without waiting for the scenery to finish fading in. |
| `stand_up_speed` | `1` to `20` | `1` | `2` | `20` | Speed of the stand-up animation. `1` is normal. |
| `boss_voice_lines` | `wait` / `play_on` / `cut` | `wait` | `play_on` | `cut` | A boss's line when you die: wait for it to end, let it play during the respawn, or silence it. |
| `fog_in_seconds` | `0` to `0.8` | `0.55` | `0.15` | `0.15` | Time the fog takes to close in (`gold_fog` and `grey_fog` only). |
| `fog_out_seconds` | `0` to `2` | `0.9` | `0.9` | `0.15` | Time the fog takes to clear (`gold_fog` and `grey_fog` only). |

A faster death or a shorter "YOU DIED" also leaves less time for a boss that dies just after you
to count as defeated.

## Loading screens

`faster_loading_screens` turns these three on or off together.

| Setting | Values | What it does |
|---|---|---|
| `fast_loading` | `true` / `false` | Removes the 60 fps cap while the screen is black. |
| `parallel_loading_setup` | `true` / `false` | Sets up the map faster. |
| `fast_weather_transitions` | `true` / `false` | Finishes weather changes at once while the screen is black. |

## Other

| Setting | Values | Default | What it does |
|---|---|---|---|
| `choice_without_blackout` | `true` / `false` | `true` | Shows the Stake of Marika / grace choice without fading to black first. |
| `disable_after_crash` | `true` / `false` | `true` | Keeps quick respawn off for one launch if the game crashed during a respawn. |
| `fade_in_timeout_ms` | `0` to `4500` | `3000` | Longest wait, in milliseconds, for you to stand up and the camera to settle. Rarely needs changing. |
