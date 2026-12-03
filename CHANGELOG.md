# Changelog

## Unreleased

- `respawn_at_gate` also applies when a Stake of Marika is near: the Stake / grace choice is
  not shown.
- `respawn_at_gate` works the same with `boss_only` and `enabled` and at every `respawn_speed`,
  also when the boss dies just after you.
- Fixed: in the open world, some map scripts stayed stopped after a quick respawn until the
  area was loaded again.
- Fixed: a quick respawn to a place away from where you died (the grace picked at a Stake of
  Marika, for example) could fail halfway and fall back to the loading screen.
- Fixed: fast travel was written to the log as a normal-respawn fallback.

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
