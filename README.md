# Game Manager

`GameManager.exe` is the app. `gm.exe` does the same from a command line.

## For AI agents

Use `gm.exe` in this folder for everything. The open window picks up launch options within seconds.
Run it with no arguments to see every command and flag. Put a game's name in quotes; copy it from `gm list`.

    .\gm.exe list                          games, stores and folders
    .\gm.exe saves "Skyrim"                the game's program and save folders
    .\gm.exe backup "Skyrim"               back up its saves
    .\gm.exe backups "Skyrim"              list backups, newest first
    .\gm.exe restore "Skyrim" 1            put a backup back (1 = newest)
    .\gm.exe launch "Skyrim"               show its launch options

### Modding a game

1. Back up the saves: `.\gm.exe backup "Skyrim"`.
2. Install the mod in the game's folder, shown by `gm list`. Keep a copy of every file you replace.
3. If the mod needs its own way to start, add a launch option:

       .\gm.exe launch "Skyrim" set Modded --default -- skse64_loader.exe -forcesteamloader

   A relative program path starts at the game's folder. With `--default`, the Play button uses this option.
   Without it, the option is only in the cover's right-click menu.
4. Check it with `.\gm.exe launch "Skyrim"`, then tell the user which option Play now uses.

To undo: `gm launch "Skyrim" default normal`, or `gm launch "Skyrim" remove Modded`.
Options can also set a working folder, environment variables, and commands to run before and after the game
(`--dir`, `--env`, `--before`, `--after`). If the game runs from a folder outside its own, add `--watch <folder>`,
or its saves are not backed up when it closes.

### Cheat Engine

`gm launch "Skyrim" cheats on "C:\path\Skyrim.CT"` makes Play also open Cheat Engine attached to the game, with that table.
It closes when the game closes, unless the user added addresses to its list. One still open is used again on the next run of the same game and table.
The table is optional. `cheats off` stops it.

Built-in cheats work in every game and are switched one by one, also while the game runs:

    .\gm.exe cheats                                        list them
    .\gm.exe launch "Skyrim" cheat focus-shot on 0.6     switch one on, here at 0.6x (also turns Cheat Engine on)

To add one, put a Lua file in `cheats`. Its first line is `-- ` and the name to show.
A second line `-- range 0.5 1 0.75` adds a slider: lowest, highest and usual amount, passed to `tick`. It returns a table with any of
`tick` (called about 60 times a second while the cheat is on and a game is attached) and `off` (called when it is switched off).
Copy `cheats\focus-shot.lua` to start. Errors go to `data\cheat-engine\errors.log`.
Game Manager puts `game-manager.lua` in Cheat Engine's `autorun` folder to run them; it does nothing in a Cheat Engine opened by hand.

Game Manager finds Cheat Engine by itself; another copy can be picked in Settings (`cheat_engine` in `data\config.json`).

Cheat Engine is off by default. Turn it or a cheat on only when the user asks for it.

### Rules

- Ask the user before `gm restore` (it replaces current saves) and before `gm play` (it starts the game).
- Do not edit files in `data`. The app rewrites `config.json` while it is open.
- Leave the games listed under `no_saves` in `data\config.json` alone: no backups, no restores, no mods.
- Do not stop a `GameManager.exe --watch` process. It backs up the saves when the game closes.

## Files

- `data\launch.json`: launch options. Change them with `gm launch`.
- `data\config.json`: settings. `no_saves` lists games whose saves are never touched.
- `data\art`: downloaded covers. Safe to delete.
- `cheats`: the built-in cheats, one Lua file each.
- Backups are plain zip files, one folder per game, in the backup folder shown in Settings.

Build: `cargo build --release`. Tests: `cargo test`.
Save locations come from the Ludusavi manifest (MIT), with data from PCGamingWiki. The font is Inter (OFL).
