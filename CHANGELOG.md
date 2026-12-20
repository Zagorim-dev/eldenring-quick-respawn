# Changelog

## Unreleased

- Fixed a regression from 0.2 that affected `respawn_at_gate`. Now only activating in properly
  gated boss fights.
- Fixed the sky staying black and the evergaol's weather staying on after a quick respawn in an
  evergaol. The sky and weather are now
  put back as a normal respawn would.

## 0.2.4-beta

- Fixed bosses that change their arena mid-fight (such as Morgott's second phase) falling through
  the floor and dying after a quick respawn. Map collision is now put back as a reload would, if needed.

## 0.2.3-beta

- Fixed an issue where certain boss effects weren't fully reset after a quick respawn.

## 0.2.2-beta

- The mod also works with EldenModLoader: see "With EldenModLoader" in the README.
- The README and the advanced settings in the zip are plain text files. The advanced settings are
  much shorter and also list the main settings, so every setting is in one place.

## 0.2.1-beta

- `quick_respawn = true` and `false` work again, as `enabled` and `disabled`. A misspelt value
  still switches quick respawn off.

## 0.2.0-beta

- `respawn_at_gate` also applies when a Stake of Marika is near: the Stake / grace choice is
  not shown.
- `respawn_at_gate` works the same with `boss_only` and `enabled` and at every `respawn_speed`,
  also when the boss dies just after you.
- `respawn_speed = fast` leaves "YOU DIED" on screen just long enough to be read.
- Advanced settings are simpler: `you_died_seconds` is the time from "YOU DIED" appearing to the
  respawn (`game` keeps the game's own timing), `death_speed` works on its own, and
  `boss_voice_lines` sets what happens to a boss's line. A setting you write is always used
  exactly as written: `fast_cover` and `fast_uncover` leave the fog times, the stand-up speed and
  the moment the cover starts alone.
- Fixed: in the open world, some map scripts stayed stopped after a quick respawn until the
  area was loaded again.
- Fixed: a quick respawn to a place away from where you died (the grace picked at a Stake of
  Marika, for example) could fail halfway and fall back to the loading screen.
- Fixed: fast travel was written to the log as a normal-respawn fallback.

**Settings files from 0.1.0-beta need an update.** These lines are not read any more; each one
is reported in the log and the rest of the file still applies:

| 0.1.0-beta | Now |
|---|---|
| `quick_respawn = true` / `false` | `quick_respawn = enabled` / `disabled` (or `boss_only`); any other value, `true` included, switches it off |
| `death_timed_cover = false` | `you_died_seconds = game` and `death_speed = 1` |
| `skip_boss_voice_lines`, `cut_boss_voice_lines` | `boss_voice_lines = wait`, `play_on` or `cut` |
| `grace_fast_cover`, `grace_fast_uncover` | `fast_cover`, `fast_uncover` |
| `black_fade_duration` | removed: the black fade has one fixed time |

To start from a fresh file, close the game and delete `quick_respawn.ini`; the next launch
writes a new one.

## 0.1.0-beta

First public beta, for Elden Ring 1.17.2.

- Deaths respawn without a loading screen when the respawn point is still loaded; any other
  death uses the game's own respawn.
- Three ways to use it: boss fights only (the default), every death, or off.
- Five effects hide the world reset: a black fade, two Grace effects and two fog walls.
- Three speeds: `safe`, `fast` and `instant`.
- Optional respawn in front of the boss's fog gate instead of at the grace.
- Optional kill key for practice.
- Shorter loading screens for normal respawns, fast travel and area changes.
- Settings can be changed while the game runs.
