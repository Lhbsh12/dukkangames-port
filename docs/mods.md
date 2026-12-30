# Mods

> **Warning. Mods are native code with full access to your PC.** A mod runs inside the game
> process with your user account's rights: it can read, change and delete your files and use
> the network. Only install mods from sources you trust. DukkanGames Port does not check,
> sandbox or sign third-party mods, and it downloads only built-in Standard Mods packages
> verified by SHA-256.

A mod is a `.dll` or `.asi` file in the `mods` folder beside `DukkanGamesEngine.exe`. Graphics,
audio and input proxy DLLs (such as `dxgi.dll`, `xinput1_4.dll` and `winmm.dll`) load early
before the game image is mapped; native mods and plugin hosts (`ViceHook.dll`, trainers and
`.asi` plugins) load after the title image, TLS rewrites, import binding and DukkanGames
Engine's hooks are in place, right before the title starts. DukkanGames Engine's job-system
CPU hooks clash with most ASI mods, so they are off while external mods are loaded, which is
a little slower. Built-in native Arabic localization runs inside the engine via `arabic_data\v1\`
without placing DLLs in `mods\`, keeping all 6 CPU job hooks active.
`LARP_MODS_KEEP_JOB_HOOKS=1` keeps job hooks on if your mods run well with them;
`LARP_MODS_DISABLE_JOB_HOOKS=<list>` (for example `LARP_TTAS_SPINFIX`) turns off only the ones
you name. Changes made in the launcher or CLI apply at the next start.

## The mods folder (`mods\`)

```
DukkanGamesEngine.exe
DukkanGamesMods.exe       command-line mod manager (optional)
mods\
  xinput1_4.dll           built-in Standard Mods host (VISE)
  vise-menu.asi           built-in Trainer & Cheats Menu (or MangoMenu.asi)
  example.dll             enabled custom mod
  trainer.asi             enabled custom ASI mod
  mod-order.txt           optional load order
  all-off.txt             present only while all mods are off
  disabled\               switched off; never loaded
  removed\                taken out; restore via Undo or delete yourself
```

`<root>\mods\` is the single source of truth for Standard Mods and VISE companions (`ViceHook.dll`,
`vise_core.dll`, `vise-bundle.json`, `vise.ini`, `profiles\`, `locales\`, `MangoMenu\`); no proxy
DLLs are ever copied into the engine root folder. The engine also loads mods from the folder
named by `LARP_MODS_DIR`, if set, before `mods\`. When two folders hold a file with the same
name, only the first is loaded.

DukkanGames Port never writes into the game folder. If `DukkanGamesEngine.exe` sits inside the
game folder (the one with `game_scarlett_master.exe`, or a folder under it), the command line
and the launcher can list the mods but refuse to change them. Move `DukkanGamesEngine.exe`
into a folder of its own. The same refusal applies when `mods`, `mods\disabled` or `mods\removed`
is a link or junction that leads into the game folder, and DukkanGames Port never writes a file
through a link. These checks run when a change starts; a link created while it runs is not
seen. Mod file names that Windows reserves for devices (`CON`, `NUL`, `COM1`, `LPT1` and so on)
or that end in a dot or a space are refused.

## Turning mods off

| How | What it does |
|---|---|
| Disable one mod | Moves it to `mods\disabled\`. Enabling moves it back. |
| `mods\all-off.txt` | While the file exists, no mod is loaded. `DukkanGamesMods off` / `on` and the launcher create and delete it. |
| `LARP_NO_MODS=1` | Environment variable: no mod is loaded. The tools cannot unset it for you. |

The off file is not called `DISABLED` because Windows ignores case, so that name would clash
with the `disabled\` folder. An `all-off.txt` in `LARP_MODS_DIR` turns off only that folder;
`mods\all-off.txt` turns off `mods\`.

The built-in ultrawide fix (`LARP_ULTRAWIDE=1`) and native Arabic localization (`arabic_data\v1\`)
are part of the engine, so neither switch affects them.

## Removing a mod

Removing a custom mod moves the file to `mods\removed\`. Nothing is deleted: to get it back,
use **Undo** in the launcher or move it into `mods\` again. A second file of the same name is
kept as `name (2).dll`. Replacing a mod with `--overwrite` puts the old copy in `mods\removed\`
too.

The launcher's **Remove** also moves `Name.ini`, `.json`, `.toml`, `.cfg`, `.txt` and the folder
`Name\` to `mods\removed\`. Built-in Standard Mods (`xinput1_4.dll`, `vise-menu.asi`,
`MangoMenu.asi`, VISE companions) and managed Arabic packs cannot be overwritten or deleted
by drag-and-drop installs or **Remove**.

## Load order

Without `mod-order.txt` (or `load-order.txt`), mods load alphabetically by path. With it, the
listed files load first, in the listed order, and the rest follow alphabetically.

```
# One file name per line. The first loads first.
hooks.dll
overlay.asi
```

- Write the file name with its extension. Case does not matter.
- Blank lines and lines starting with `#` are ignored.
- A repeated name counts the first time only.
- A name with no matching file is ignored.
- A file whose name starts with `#`, or starts or ends with a space, cannot be listed.

Changing the order with a tool rewrites the file. Comment lines move to the top, and names of
mods that are not currently installed or enabled are kept.

One exception: in a folder that holds the VISE plugin host (`xinput1_4.dll` / `vise_core.dll` /
`ViceHook.dll`), the `.asi` files are handled by the host without double-loading them through
the engine's `.asi` loader.

## Command line

```
DukkanGamesMods [--dir <mods folder>] <command>

  list                       show every mod, its state and its load position
  enable <name>              move a mod back from mods\disabled
  disable <name>             move a mod to mods\disabled
  add <file> [--overwrite]   copy a .dll or .asi into the mods folder
  remove <name>              move a mod to mods\removed
  order <name> <position>    set the load position (1 = first)
  off                        turn all mods off
  on                         turn mods back on
```

`<name>` is the file name with its extension, such as `example.dll`. Without `--dir`, the
folder is `mods` beside `DukkanGamesMods.exe`. `LARP_MODS_DIR` is not read; pass it to `--dir`
if you want to manage that folder. The exit code is 0 on success, 1 on a file error and 2 on
a wrong command line.

`add` refuses other file types, and refuses to replace an installed mod without
`--overwrite`. An added mod is enabled.

To build it:

```
cargo build --release -p larp-modman
```

The program is `target\release\DukkanGamesMods.exe`.

## Launcher

The **Mods** tab lists the built-in Standard Mods menus (`vise-menu.asi` and `MangoMenu.asi`)
and custom mods beside `DukkanGamesEngine.exe`, with a switch for each and any problem found in
the file (`broken`, `not64Bit`, `notDll`, `unreadable`, `duplicate`, `missingDlls`, or host
linkage such as `Loaded by ViceHook.dll`). To install custom mods, drop a `.zip`, a folder, or a
`.dll` or `.asi` file onto the **Mods** page, or use **Add files…** / **Add folder…**. If a
file is already installed, the launcher asks before replacing it and moves the previous copy to
`mods\removed\`. **Remove** moves a custom mod, its companion settings, and its folder to
`mods\removed\` and offers an **Undo** action.

There are buttons to load a mod earlier or later, **Open folder**, **Refresh**, **Restore
built-in mods**, and a switch for all mods (`mods\all-off.txt`). The page shows a notice when
`LARP_NO_MODS=1` is set (which the game inherits from the launcher) and is read-only when
`DukkanGamesEngine.exe` is inside the game folder. It does not manage the `LARP_MODS_DIR`
folder.

## Log lines

The engine prints these at startup. `<name>` is the file name without its extension.

```
Mod <name> loaded (<path>).
Mod <name> did not load (Windows error <code>: <meaning>): running without it.
Mod <name>: left to <host file>, which loads the .asi files beside it.
Mod <name>: skipped (disabled).
mods: off (<path to all-off.txt> exists)
mods: <N> loaded, <M> failed, <K> disabled
```

With `LARP_NO_MODS=1` it writes `mods: off (LARP_NO_MODS=1)` to the log only, not to the
console. With no `mods` folder, or an empty one, it prints nothing.

| Error code | Meaning |
|---|---|
| 126 | a DLL it depends on was not found |
| 127 | a function it needs is missing from a DLL it depends on |
| 193 | not a valid 64-bit Windows DLL |

Other codes are printed without a meaning. Mods left to a plugin host are not counted in the
summary line.

## If the game crashes or will not start

Toggle **Turn all mods off** in the launcher (or run `DukkanGamesMods off`) and start again. If
that fixes it, turn mods back on and disable them one at a time to find the one responsible.
