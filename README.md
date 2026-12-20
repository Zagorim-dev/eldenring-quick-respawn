# Elden Ring Quick Respawn

Die, get back up, try again. Quick Respawn skips the loading screen when you die close to where
you respawn: the world resets behind a short cover and you stand up a moment later. It also makes
the loading screens that remain shorter.

![The same death side by side: the game's own respawn and Quick Respawn](assets/demo.gif)

It is a native DLL for Elden Ring **1.17.2** (`eldenring.exe` version 2.7.2.0), loaded with
[me3](https://github.com/garyttierney/me3) or
[EldenModLoader](https://github.com/techiew/EldenRingModLoader). It switches itself off on any
other version.

**[Download the latest release](https://github.com/Zagorim-dev/eldenring-quick-respawn/releases/latest)**

> **Offline only.** me3 runs the game without Easy Anti-Cheat. EldenModLoader does not: turn Easy
> Anti-Cheat off yourself before you start the game with it.

This is a beta: see [Known issues](#known-issues) and [Reporting a problem](#reporting-a-problem).

## Compatibility

Compatibility with other mods is untested. It should work fine alongside mods that do not change
how the game handles death, respawning or loading. Mods that do are not compatible for now;
Seamless Co-op is one of them.

## Install

Use one of the two loaders, not both. me3 is the recommended one: it also turns off the game's
own tamper protection, which EldenModLoader leaves on.

### With me3

1. Install [me3](https://github.com/garyttierney/me3).
2. Download the
   [latest release](https://github.com/Zagorim-dev/eldenring-quick-respawn/releases/latest) and
   unzip it anywhere, keeping `quick_respawn.dll` and `quick-respawn.me3` in the same folder.
3. With Steam running, open `quick-respawn.me3` (double-click it), or run
   `me3 launch --game eldenring --profile quick-respawn.me3` from that folder.

### With EldenModLoader

1. Install [EldenModLoader](https://github.com/techiew/EldenRingModLoader) in the game's `Game`
   folder (the one with `eldenring.exe`).
2. Download the
   [latest release](https://github.com/Zagorim-dev/eldenring-quick-respawn/releases/latest) and
   copy only `quick_respawn.dll` into `Game\mods`, not into a subfolder.
3. Start the game with Easy Anti-Cheat off.

The settings file and the log appear in `Game\mods`, next to the DLL.

### Update or uninstall

To update, close the game and replace the files you installed with those of the new zip. Your
`quick_respawn.ini` is kept; the [changelog](CHANGELOG.md) says what changed.

To uninstall, close the game and delete the folder you unzipped. With EldenModLoader, delete the
`quick_respawn` files in `Game\mods` instead.

## What to expect

- By default only deaths in a boss fight use the quick respawn. Set `quick_respawn = enabled` to
  use it for every death.
- A quick respawn is only possible when the place you respawn is still loaded, which usually
  means you died near it. Every other death uses the game's normal respawn, and so does any death
  the mod is not sure about.
- Runes are dropped as a bloodstain, enemies and the boss reset, flasks refill: the same result as
  the normal respawn.
- If the game offers a choice between a Stake of Marika and the last grace, the choice shows up
  right away instead of after a fade to black.

## Settings

The first launch writes `quick_respawn.ini` next to the DLL. Edit it while the game runs: changes
apply about two seconds after you save.

| Setting | Default | What it does |
|---|---|---|
| `quick_respawn` | `boss_only` | `boss_only`: only deaths with a boss health bar on screen. `enabled`: every death. `disabled`: none. |
| `respawn_effect` | `black` | What hides the world reset: `black` (plain fade), `grace` (a spark of grace grows and reveals the world), `grace_veil` (the same over your frozen death scene), `gold_fog` or `grey_fog` (a fog wall closes in and parts). |
| `respawn_speed` | `fast` | `safe`: the game's own death timing, only the loading screen is replaced. `fast`: death plays twice as fast and you stand up quickly. `instant`: as short as possible. |
| `respawn_at_gate` | `false` | After a boss death, respawn in front of the boss's fog gate instead of at the grace or a Stake of Marika. A boss with no fog gate keeps the normal respawn (grace, or the Stake / grace choice). |
| `kill_key` | `off` | A function key (`F1` to `F24`) that kills your character, for practice. |
| `faster_loading_screens` | `true` | Shorter loading screens for normal respawns, fast travel and area changes. |
| `log_level` | `verbose` | `verbose`, `normal`, `error` or `off`. |

About `respawn_speed`: a boss can still die after you do (poison, rot, bleed, or a trade). The
game only counts that kill while your death is still playing. `fast` and `instant` shorten that
window, so pick `safe` if you rely on it.

Every timing behind these presets, the fog and fade durations and the individual loading-screen
options can be set one by one: see [ADVANCED-SETTINGS.md](ADVANCED-SETTINGS.md).

## Known issues

- A boss's line when you die can sometimes be wonky when it is cut or plays under the
  transition cover (`fast` and `instant`). `respawn_speed = safe`, or `boss_voice_lines = wait`,
  waits for it to finish first.

## Troubleshooting

- **Some respawns still show a loading screen.** The log (`quick_respawn.log`, next to the DLL)
  gives the reason for each one. Remember the default is `boss_only`.
- **The transition effect is always a black fade.** Look for a line starting with `cover:` in the
  log. Tools that wrap the game's frames (ReShade, Special K) can keep the cover from being drawn.
  The respawn itself still works.
- **Quick respawn is off after a crash.** If the game ever crashes in the middle of a quick
  respawn, the mod stays off for the next launch. Set `disable_after_crash = false` in the ini to
  turn it back on.
## Reporting a problem

Open an issue with:

- `quick_respawn.log` (and `quick_respawn.prev.log` if the problem was in the previous session);
- your `quick_respawn.ini`;
- where you died (the boss or the area) and what you saw;
- the mod loader you use, and the other mods you run, if any.

Leave `log_level = verbose` (the default) so the log has the reason for every respawn.

## Building

Windows and [rustup](https://rustup.rs); the toolchain is pinned in `rust-toolchain.toml`.

```powershell
cargo test --workspace
powershell -File scripts/package.ps1   # builds the release DLL into dist/quick-respawn
```

| Crate | Role |
|---|---|
| [`er-patch`](crates/er-patch) | Checked memory access, code patches and inline hooks. |
| [`er-loading`](crates/er-loading) | The shorter loading screens. |
| [`er-respawn`](crates/er-respawn) | The respawn itself and the Direct3D 12 cover drawn over it. |
| [`quick-respawn`](crates/quick-respawn) | The DLL: settings file, log, startup. |

In short: the mod hooks the game's death step. When the respawn point's map block is still
loaded, it runs the game's own world reset, puts the player at the spawn point and restarts the
map's event scripts, all under the cover. Anything unexpected hands the death back to the game's
normal respawn. Every game function it calls is checked byte for byte before the hooks go in.

## Credits

- [me3](https://github.com/garyttierney/me3) and
  [EldenModLoader](https://github.com/techiew/EldenRingModLoader), the mod loaders this DLL runs
  under.
- The [`from-singleton`](https://crates.io/crates/from-singleton),
  [`pelite`](https://crates.io/crates/pelite) and [`windows`](https://crates.io/crates/windows)
  crates.
- The Elden Ring modding and reverse-engineering community, whose published work made this
  possible.

## Support

The mod is free and will stay free. If you enjoy it, tips are welcome on
[Ko-fi](https://ko-fi.com/zagorim).

## AI assistance

This mod was developed with AI assistance, for the reverse engineering as well as the code.

It ships no generated images, textures or audio. The transition effects are shaders: the grace
light and the fog are drawn by math, every frame.

## Disclaimer

This is an unofficial fan project. It is not affiliated with or endorsed by FromSoftware or
Bandai Namco Entertainment; Elden Ring is their trademark. Use it at your own risk.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your option.
