ELDEN RING QUICK RESPAWN
========================

Die, get back up, try again. Quick Respawn skips the loading screen when you die close to
where you respawn: the world resets behind a short cover and you stand up a moment later. It
also makes the loading screens that remain shorter.

For Elden Ring 1.17.2 (eldenring.exe version 2.7.2.0). It switches itself off on any other
version. This is a beta.

OFFLINE ONLY. me3 runs the game without Easy Anti-Cheat. EldenModLoader does not: turn Easy
Anti-Cheat off yourself before you start the game with it.

Project page: https://github.com/Zagorim-dev/eldenring-quick-respawn


COMPATIBILITY
-------------

Compatibility with other mods is untested. It should work fine alongside mods that do not
change how the game handles death, respawning or loading. Mods that do are not compatible for
now; Seamless Co-op is one of them.


INSTALL
-------

Use one of the two loaders, not both. me3 is the recommended one: it also turns off the
game's own tamper protection, which EldenModLoader leaves on.

With me3:
  1. Install me3: https://github.com/garyttierney/me3
  2. Unzip this download anywhere, keeping quick_respawn.dll and quick-respawn.me3 in the
     same folder.
  3. With Steam running, double-click quick-respawn.me3.

With EldenModLoader:
  1. Install EldenModLoader in the game's "Game" folder (the one with eldenring.exe):
     https://github.com/techiew/EldenRingModLoader
  2. Copy only quick_respawn.dll into Game\mods, not into a subfolder.
  3. Start the game with Easy Anti-Cheat off.

To update: close the game and replace the files you installed with the new ones. Your
quick_respawn.ini is kept.

To uninstall: close the game and delete the folder you unzipped. With EldenModLoader, delete
the quick_respawn files in Game\mods instead.


WHAT TO EXPECT
--------------

- By default only deaths in a boss fight use the quick respawn. Set quick_respawn = enabled
  to use it for every death.
- A quick respawn is only possible when the place you respawn is still loaded, which usually
  means you died near it. Every other death uses the game's normal respawn, and so does any
  death the mod is not sure about.
- Runes are dropped as a bloodstain, enemies and the boss reset, flasks refill: the same
  result as the normal respawn.
- If the game offers a choice between a Stake of Marika and the last grace, the choice shows
  up right away instead of after a fade to black.


SETTINGS
--------

The first launch writes quick_respawn.ini next to the DLL. Each setting is explained in that
file. Edit it while the game runs: changes apply about two seconds after you save, without
restarting the game.

More settings for fine-tuning are listed in ADVANCED-SETTINGS.txt.


KNOWN ISSUES
------------

- A boss's line when you die can sometimes be wonky when it is cut or plays under the
  transition cover (fast and instant). respawn_speed = safe, or boss_voice_lines = wait,
  waits for it to finish first.


TROUBLESHOOTING
---------------

Some respawns still show a loading screen.
    The log (quick_respawn.log, next to the DLL) gives the reason for each one. Remember the
    default is boss_only.

The transition effect is always a black fade.
    Look for a line starting with "cover:" in the log. Tools that wrap the game's frames
    (ReShade, Special K) can keep the cover from being drawn. The respawn itself still works.

Quick respawn is off after a crash.
    If the game ever crashes in the middle of a quick respawn, the mod stays off for the next
    launch. Set disable_after_crash = false in the ini to turn it back on.


REPORTING A PROBLEM
-------------------

Open an issue at https://github.com/Zagorim-dev/eldenring-quick-respawn/issues with:

- quick_respawn.log (and quick_respawn.prev.log if the problem was in the previous session);
- your quick_respawn.ini;
- where you died (the boss or the area) and what you saw;
- the mod loader you use, and the other mods you run, if any.

Leave log_level = verbose (the default) so the log has the reason for every respawn.


ABOUT
-----

The mod is free and will stay free. If you enjoy it, tips are welcome:
https://ko-fi.com/zagorim

Thanks to the authors of me3 and EldenModLoader, and to the Elden Ring modding and
reverse-engineering community.

This mod was developed with AI assistance, for the reverse engineering as well as the code.
It ships no generated images, textures or audio.

This is an unofficial fan project. It is not affiliated with or endorsed by FromSoftware or
Bandai Namco Entertainment; Elden Ring is their trademark. Use it at your own risk.

License: MIT (LICENSE-MIT) or Apache 2.0 (LICENSE-APACHE), at your option.
