# DukkanGames Port changelog

## 1.1.0-dukkangames.1 - Tequila v1.1.0 Engine Upgrade, Clean UI Redesign, Auto Setup & Arabic Pause Fix

- Rebased cleanly onto upstream **Tequila `v1.1.0`** (`156812b6`), keeping 1:1 upstream engine parity across core performance, rendering, streaming/VRAM, Ray Reconstruction Auto (Preset D), DLSS SR retries, glass-ray sync, `LARP_MESH_PACK=0` default, and Mod Manager v2 improvements.
- **Pick Your Save:** removed the Delete action so players cannot accidentally delete their saves.
- **Graphics Profiles:** cleared descriptions and badges (incl. green Recommended highlight on 8 GB) from all 6 VRAM cards, keeping only VRAM title and resolution pills with an unmistakable active highlight (including `Custom`).
- **UI & Setup polish:** removed the NVIDIA 621.xx Frame Generation warning banner everywhere; replaced Guide in the sidebar footer with a Discord icon (`https://discord.gg/nbqBrWMuZ5`); kept Advanced Mode always ON; fixed the spurious **"Faster Mode Available"** banner while Direct Native is already active/building; compacted Runtimes (no descriptions) and consolidated elevated setup (`nv-profile --dxcache-dir` + pre-UAC dir creation, `auto_enable_rebar`, `ensure_nvprofile`) onto one single-UAC flow; compacted all Settings tabs with minimal descriptions.
- **Arabic Quit & English Overlays:** fixed reversed/unshaped Arabic pause-menu **Quit** (`الخروج من اللعبة`) via presentation-form shaping + BiDi reordering inside `pause::label_text()` only; reverted Direct Native **F9** and **F10** overlays (including cached `self.note` messages) back to English only while keeping in-game Arabic localization active.
- **Graphics Profiles, Quick Settings & Mode Naming:** added one-time `v9|` → `v10|` startup config migration with a hardcoded `1080p` default across graphics profiles, raised Home Graphics Profiles vertical spacing, defaulted **RCAS** sharpening to `0.5` across all 6 profiles (Classic & Native), renamed `"Fast Mode"` → `"Native Mode"`, `"Standard Mode"` → `"Classic"`, and `"Faster Mode Available"` → `"Native Mode Available"`, added the DLSS/RT quick-settings section (`DLSS INT8`, `Ray Reconstruction`, `DLSS Render Preset`, `Max Ray Tracing`), and compacted PC Setup and Mods cards.
- **Preset Tuning & MFG-Unlocker:** tuned Classic console targets (`series-s` for 6–12 GB VRAM, `series-x` for 16–24 GB VRAM), set `balanced` upscaler and `30 FPS` cap across all 6 cards, enabled RTX `DLSS Preset L` (with `l-int8` on RTX 20/30), turned `perf_alerts` off by default, and enabled `use_mfg_unlocker` across all tiers (runtime skips `MFGUnlocker.dll` on RTX 50 and when `dlss_int8 != off`).
- **Classic Arabic & Self-Heal Guards:** enabled Classic Arabic DLL loading as deferred (now respecting `all-off.txt`), and added `is_classic_active(cfg)` plus busy/running guards around background self-heal.
- **Input Prompt Consistency:** added prompt hysteresis and external-input-mod hook skipping across Classic and Native input modules, and updated `tequila-disabled-bindings.ini` generation (`process.rs`) to preserve the player's configured `Prompts = ...` choice instead of hardcoding `xbox`. (For Bluetooth DualSense pads with the upstream `native_input.dll` `own=Auto` timing race, selecting **In-Game Button Icons → PlayStation** locks in PlayStation icons immediately.)

## 1.0.0-dukkangames.1 - Single-Package Dual-Engine v1.0 (Direct Native + Classic Compatibility), 16 VRAM Profiles, Quick Play, HDR & Save Profiles

- Shipped **Single-Package Dual-Engine v1.0** uniting the **Direct Native Engine** (`DukkanGamesEngine.exe` + `native/` Agility SDK 1.620.2 Direct3D 12 runtime) and **Classic Compatibility Engine** (`presets/classic-engine/DukkanGamesClassic.exe`, materialized to root with 184 compiled replacement shaders) inside one portable archive — automatically routing every PC via the embedded 7-case GPU probe (`dukkan-gpu-probe`) with automatic switching if hardware changes, strict 3-way shader cache isolation (`cache-native/`, `cache-classic/`, `cache-v06/`), hard no-skip shader guard (`Quit` only during preparation), clean 6-item stock GTA VI pause menu, and 100% DukkanGames branding across F9/F10 overlays and launcher.
- Added customer-proofing setup hardening: **Smart Pagefile** targeting internal fixed NTFS SSDs (with 1-click Restore Windows Default), persistent **Reboot Guard** (Home banner + EN/AR Play/Quick-Play confirmation modal), **Single-UAC** elevated setup (Pagefile + HAGS + Windows Developer Mode + NVIDIA DRS Native/Classic profiles + VC++), and always-visible **Switch to v0.8.4** / one-click title-bar rollback preserving `cache-v06/`, `saves/`, `save-profiles/`, `storage/`, and `arabic_data/v1/`.
- Upgraded Home (`1360×880` zero-scroll Vice City blue/pink studio) with **16 hardware-tuned, engine-specific graphics profiles** (`6 / 8 / 10 / 12 GB VRAM` × `Performance | Balanced | Quality | Ultra`, conservative VRAM flooring defaulting to `Balanced`, Custom Quick Settings as single source of truth), dedicated **HDR** tab, **JF PC Native Controls `v1.5.3`** (`F5` in-game menu, automatically migrating stock `F2` configs without overwriting custom binds), mutually exclusive **Vise Menu (`Insert` / `F4`, default active)** and **MangoMenu (`F4`)** with automatic EN/AR language parity across `Full Arabic`, `Subtitles Only`, and `English`, plus **Restore Classic Controls & Keybinds**.
- Added atomic **`save-profiles/`** (`saves/` + `storage/`) switching with `ASAV` mission title and story-% decoding (`+ New Save` / `+ تخزين جديد`), **Quick Play** (`780×500`) single-instance launch with default-ON Desktop shortcuts (`Grand Theft Auto 6.lnk --quick-play` using `game-icon.ico` + `DukkanGames Port.lnk`), native **Arabic** (`arabic_data/v1/` font chunk + text hooks + compacted `<= 512 KiB` `vise-menu` Arabic locale), and **Native Mods Manager**.

## 0.8.4-dukkangames.2 - Safe Built-In Mods Auto-Recovery & Empty Mods Tab Hotfix

- Fixed customers seeing an empty **Mods** tab after updating from pre-`v0.8.1` releases (whose older updaters skipped `presets/standard-mods/` during extraction) or after manually deleting files in `mods\` or `presets\`.
- Added automatic **multi-layer safe built-in mod recovery** (`ensure_standard_mods` in `mods.rs` & startup background self-heal in `main.rs`):
  - Automatically verifies `presets/standard-mods/` on boot and, if missing or incomplete, downloads the SHA-256-verified **`DukkanGames-StandardMods-v0.8.4.zip`** pack from Cloudflare R2 CDN (`cdn.dukkangames.com`) with GitHub Release fallback (`Zip-Slip`, symlink/junction, size-limit, and game-folder write guards enforced).
  - Safely seeds missing built-in mods (**Mod Engine `xinput1_4.dll`**, **Trainer & Cheats Menu `vise-menu.asi`**, and **Mango Menu `MangoMenu.asi`**) into `mods\disabled\` (disabled by default — never force-enabling unrequested mods) and repairs missing or 0-byte companions while preserving all user-edited configs (`vise.ini`, `vise-menu-settings.json`, `MangoMenu/settings.ini`), custom mods, custom locales, and `all-off.txt`.
  - Automatically re-enables/repairs `xinput1_4.dll` + VISE companions if an `.asi` menu is active and its host DLL was deleted, and syncs Arabic locales seamlessly when Arabic Localization is active.
- Updated the **Mods** tab UI (`mods.ts`, `mods.css`, EN/AR i18n): always displays built-in Mod Menu cards (even when files were deleted or presets are missing), adds live recovery progress feedback (`standard-mods-progress` / `standard-mods-updated`), allows restoring built-in mods even while `all-off.txt` is active, and adds a 1-click **Restore built-in mods** recovery banner (`mods_ensure_standard_mods`) whenever any built-in mod is missing.

## 0.8.4-dukkangames.1 - Dukkan Enhanced Visuals (Best Visuals), Dukkan Classic & Dukkan Enhanced Performance

- Renamed **Dukkan Enhanced** → **Dukkan Classic** (gold card, **`Reset to Dukkan Classic`** button, existing settings untouched) and **Dukkan Enhanced 2** → **Dukkan Enhanced Performance** (green card with **`Recommended`** badge, existing settings untouched).
- Replaced **1080p Balanced** (`series-s`) with **Dukkan Enhanced Visuals** (`dukkan-enhanced-visuals`, pink card with **`Best Visuals`** / **`أفضل جرافيك`** badge): verified 8 GB visual-smoothness preset with **`DLSS Preset L`**, `upscaler_mode = balanced`, **Full textures** (automatically clears stale `texture_detail = 1 level down` overrides), `streamBudget: 3000`, `keptMipsMb: 1600`, `asyncCompute: false`, `skipIntro: true`, strict **XeSS 2× Frame Generation** on all GPUs (including RTX 40 / RTX 50), and all **28** verified `[picture]` + `[untested]` `settings.ini` options.
- Preserved full backward compatibility for legacy preset IDs/names (`Dukkan Enhanced 1`, `Dukkan Enhanced 2`, `1080p Balanced`, `series-s`, `balanced`, `auto`, `optimized`, `dukkan-enhanced-3`) and auto-custom detection (`doesConfigMatchPreset`).

## 0.8.3-dukkangames.1 - Dukkan Enhanced 2 (Recommended), Complete Arabic Menus & Pack, Custom Auto-Tune & Save Recovery Fix

- Added **Dukkan Enhanced 2** as the **Recommended** (emerald-highlighted badge & overlay) and **first-run default** preset: `streamBudget: 3000`, `keptMipsMb: 1600`, `asyncCompute: false`, hardcoded `upscaler: dlss`, strict **XeSS 2× Frame Generation** on all GPUs (including RTX 40 / RTX 50), and all **29** verified `[picture]` + `[untested]` `settings.ini` options (without unknown `hdr` or `ray_reconstruction` keys). Kept **`Reset to Dukkan Enhanced`** intact.
- Overhauled **Smart PC Auto-Tune** cards (`Dukkan Enhanced`, `Dukkan Enhanced 2`, `1080p Balanced`, `1080p High Detail`, `Ray Tracing High`, `Ultra Cinematic`) in EN/AR, added a dedicated full-width **`Custom`** card, and added startup/edit auto-custom detection (`doesConfigMatchPreset`) so customized user settings stay preserved across updates.
- Completed **Arabic mod menus** and upgraded **`GTA6-Arabic-v0.8.3.zip`** (Cloudflare R2 CDN + GitHub Release fallback): expanded **`MangoMenu.asi`** (`20,355` keys, `+1,201`) and **`vise-menu.asi`** (`10,956` keys, `+610`) via Capstone PE64 UI string extraction with legacy-hash auto-upgrade; rebuilt **`LAR1`** game packs (`575,038` full / `490,370` subtitle-only, `24` clean-room overrides fixing `COLOR_GREY`, `Tetn_5` tag, UI size labels, and RTL formatting) with automatic upgrade off `v0.8` and `v0.8.2` packs.
- Fixed **save auto-import / vault recovery** (`SaveProgressionScore` ranking and container-level regression guard in `pcsetup.rs`) so older, larger-byte sibling saves (e.g., `v36`) never overwrite newer save revisions (e.g., `v142`).

## 0.8.2-dukkangames.1 - Full Arabic Overhaul, Challenger Audit Fixes & R2 Pack Auto-Upgrade

- Upgraded **Arabic localization** pack hosting to **`GTA6-Arabic-v0.8.2.zip`** (Cloudflare R2 CDN + GitHub Release fallback) with verified rebuilt **`LAR1`** packs (`575,038` full entries / `490,370` subtitle-only entries, `6` clean-room spacing/punctuation overrides, `0` tag or `printf` mismatches) and automatic upgrade off legacy `Tetn5 v0.8` pack sizes.
- Expanded **`vise-menu.asi`** (`locales/ar.json`, **10,282** keys) and **`MangoMenu.asi`** (`MangoMenu/locales/ar-SA.ini`, **17,413** keys in exact `en-US.ini` order, **100%** UI & item names) with clean-room QA tooling (`tools/arabic/`) and legacy-hash auto-upgrade covering `v0.8.0`, `v0.8.1`, BOM-prefixed, and read-only files.
- Fixed **Mods** tab P0/P1 audit findings: visible 1-based custom mod load-order mapping across hidden engine DLLs (`xinput1_4.dll`, `ViceHook.dll`, `vise_core.dll`), hard backend/UI protection against removing/disabling/overwriting hidden engine DLLs and managed Arabic locales, locked menu switches + `Paused` badge under All-Off/Safe Mode, `auto_manage_vise_host` for custom `.asi` installs, unique atomic temp filenames during locale upgrades, and `unmounted` notification guards.
- Fixed **EN/AR RTL UX polish**: wrapped `Subtitles Only` description so `(490k lines)` / `(490 ألف سطر)` is never clipped, removed duplicate `ar.json` GPU message key, scrubbed stale `"Arabic Transcription"` phrasing, added bidi isolates for `PlayStation:` / `Xbox:` shortcut labels and version tags, fixed `sync_mango_menu_locale()` (`language=ar-SA` without spaces + BOM stripping) and `sync_vise_menu_locale()` (BOM stripping + non-object guard), and hardened `has_valid_lar1_header()` (`symlink_metadata`, sorted table bounds, sampled NUL terminators).
- Hardened `.gitignore`, `.gitattributes` (LF `ar.json`, CRLF `ar-SA.ini`), and `scripts/build-release.ps1` (`en-US.ini` required + block stray untracked preset files).

## 0.8.1-dukkangames.1 - Complete Arabic Mod Menus, Locked Standards, Data Preservation & One-Click Rollback

- Completed full **Arabic UI localization** for both built-in mod menus across submenus, descriptions, and toasts: **`vise-menu.asi`** (`locales/ar.json`, **4,381** UI strings + `_name`, up from `190`) and **`MangoMenu.asi`** (`MangoMenu/locales/ar-SA.ini`, **3,266** `text.*` strings, up from `340` — 100% of `en-US.ini` UI keys with verified printf placeholders).
- Added **legacy-hash auto-upgrade** for shipped companion Arabic locale files (`upgrade_installed_companion_locales` in `mods.rs` / `main.rs`), upgrading existing users on legacy LF/CRLF `ar.json` and `ar-SA.ini` automatically on startup, Arabic mode switch, and Play preflight without overwriting custom translations, `vise-menu-settings.json`, or `MangoMenu/settings.ini`. Added `ar-SA.ini` to `scripts/build-release.ps1` required release checks.
- Simplified the **Mods** tab: hid internal host engine/support files (`xinput1_4.dll`, `ViceHook.dll`, `vise_core.dll`) from UI cards and counts while keeping VISE auto-managed, and locked standard built-in mod menus (`xinput1_4.dll`, `vise-menu.asi`, `MangoMenu.asi`) against removal (`PermissionDenied` in backend + toggle-only cards in UI).
- Added **one-click title-bar rollback** to the previous in-app update (`previous-update-backup/`, distinct from Classic rollback) and hardened update/rollback/startup paths so settings, saves, key bindings, and controller mappings remain intact.
- Fixed **`vise.ini` `plugins_dir` auto-repair**, unconditional legacy `RB+Left` **`menu_pad`** migration for `MangoMenu.asi`, accurate **Xbox & PlayStation** shortcut labels (`Insert / F4 · LB+RB / L1+R1 + Left` and `F4 · LB+RB / L1+R1 + Down`), removed **Custom Profiles** UI/dropdown while preserving all 6 **Smart PC Auto-Tune** cards, and hardened `apps/larp` + `crates/larp-modman` companion handling.

## 0.8.0-dukkangames.5 - Custom Profiles, Arabic Auto-Repair, 6 GB VRAM Tuning & Overlay Fixes

- Overhauled the **Mods** tab with built-in **Mod Engine (`xinput1_4.dll` / VISE)** auto-management, stale `plugins_dir = plugins` → `.` auto-repair for migrated `vise.ini` files, mutually exclusive Arabic-enabled **`vise-menu.asi`** (`Insert / F4` / `LB + RB + D-Pad Left`) and **`MangoMenu.asi`** (`F4` / `LB + RB + D-Pad Down`) mod menus with one-click Restore Default, and hardened **VISE/`larp-modman`** companion loading, directory pruning, `LoadLibraryExW` resolution, and `LARP_MODS_DIR` handling.
- Removed the **Custom Profiles** UI and backend commands (`profiles/*.json` on disk remain untouched and protected across updates), keeping the original **Smart PC Auto-Tune** cards.
- Hardened **Arabic localization** (`arabic_mod.rs`): respects custom `mods_dir`, verifies/repairs the active DLL via SHA-256, prevents startup-vs-Play race conditions (`arabicBusy`), fails fast when offline, and auto-installs/repairs before launch.
- Upgraded the **`6 GB VRAM`** preset (`2 levels down` textures + `2×` Frame Generation by GPU tier), added safe RTX 40 `2×`/`3×`/`4×` MFG selector handling, and fixed **`Apply recommended`** clearing setup warnings reliably.
- Fixed **`Shift+F10` overlay z-order** (loading progress bar now renders behind the menu), localized missing `Shift+F10` Arabic labels/defaults, polished cursive Arabic `(تشغيل أول مرة)` / top pill text, fixed the `Horn = N` vs `b'N'` collision, and guarded `refreshBindings()` against empty payloads.
- Added `+0x2279daa` streaming-pause crash guidance and preserved unknown launcher config keys (`extra`) across future updates.

## 0.8.0-dukkangames.4 - Stabilization Update, Vodka Keyboard Map & 6 GB VRAM Setup

- Replaced the `Low-End PC / Laptop` (`low-pc`) preset with a dedicated **`6 GB VRAM`** (`6gb-vram`) preset (automatic migration for existing configs, `1 level down` textures, `70%` draw scale, `65%` crowd/traffic, and FG `off` for clean `< 5.28 GB` headroom), and fixed the **`vram-fit.ts`** usage bar.
- Aligned Vodka **`bindings.ini`** and HLE keymap/sensitivity handling for keyboard & mouse controls.
- Applied GPU/engine stabilization fixes across **`xefg`**, **`dlss`**, **`pager`** bounded backoff, **`sparse`** 0.5s over-budget unmap, **`rain`** cache/permissions, **`first_person_fov`** pointer safety, **`nvprofile`** migration, **`prepare_shaders`** span cap, and **`title_identity`** `HICON` cleanup, plus launcher diagnostics, `nvprofile`, and boot cleanups.

## 0.8.0-dukkangames.3 - Smooth Pipeline Progress UI & Zero-Rebuild Launcher Updates

- Fixed the shader preparation progress bar appearing stuck at `100%` during `precompile`: **ProcessRunner** now tracks Stage 2 (`Compiling graphics pipelines · done / 60,619`) and final cache merge (`Finalizing & saving pipeline cache…`) across the Hero dock, top live status chip, and sidebar in both **EN & AR RTL**, with a smooth animated progress fill and preserved Stage 1 shader totals.
- Preserved verified LMB `v0.8.0+` shader receipts across launcher and non-shader engine updates whenever `shaderAbiSig`, hardware, game files, and cache path remain unchanged (with valid signed Dukkan Port engine binary), preventing needless 3+ minute `60,619`-pipeline rebuilds on `0.8.0-dukkangames.1` / `.2` -> `.3` upgrades.
- Added `-PrebuiltEngineExe` reuse in `scripts/build-release.ps1` and automatic signed-engine reuse in `.github/workflows/release.yml` when zero engine crate/shader files changed.

## 0.8.0-dukkangames.2 - Arabic Localization Early-Load Hotfix (LMB v0.6.3)

- Fixed **Arabic localization** (`Full Arabic` via `gta6_arabic_fr.dll` and `Arabic Subtitles-Only` via `gta6_arabic_subs.dll`) not activating on LMB **v0.6.3**: moved active Arabic DLLs into `plan.early` (`load_early`) so their `LdrRegisterDllNotification` hook attaches before `larp_loader::load` maps `larp-image-*.dll` and before `gfxfontlib_efigs` DStorage font chunks load, while still keeping Arabic active when `mods/all-off.txt` is present and skipping under `LARP_NO_MODS=1`.

## 0.8.0-dukkangames.1 - LMB v0.6.3 Engine Upgrade, 1080p Auto-Tune, Save Vault & Seamless Classic Revert

- Upgraded `DukkanGamesEngine.exe` to LMB **v0.6.3** with native shader translation, borderless fullscreen default, and `Grand Theft Auto VI` identity + icon.
- Added full **EN/AR RTL** UI localization with **Auto-Arabic** detection and updated the runtime profile to `PandaMart-v6`.
- Overhauled presets around **1080p** targets with a new **Low-End PC / Laptop** preset, monitor-gated 2K/4K options, GPU-tier Frame Generation defaults, and a **DLSS Preset** control in Custom Quick Settings.
- Added **`SavesVault`** backup management with **Auto-Find Game Files**, plus offline `classic-backup/` zero-rebuild revert support.

## 0.7.6 - VODKA v0.7.6 Engine Upgrade & VRAM Fit Guardrails

- Upgraded `DukkanGamesEngine.exe` and runtime subsystems to `skuza-oss/vodka` **v0.7.6**: added automated GPU Perf Alerts advisor (`Auto` with `F11` dismiss / `Always` / `Off`), batched GPU detiling (`VODKA_BATCH_DETILE`), deferred command-list close, NVIDIA DXCache warm-mapping & memory trim, async runtime logging, P-core audio placement (`LARP_AUDIO_CORES=fast`), and Series S Quality default upscaler scaling.
- Upgraded **Dukkan Special** (`v2`) to scale automatically per PC (`CPU × VRAM × GPU` tiering: `1920×1080` lock with Ultrawide off, `11.5 GiB` Series X cutoff protected on Low CPUs, `70%/80%/90%` draw & `65%/75%/85%` crowd/traffic scaling, 6 GB texture/upscaler protection while keeping 8 GB+ Full/Balanced/Quality sharpness, `DLSS Preset L + l-int8` on RTX 20/30, `0.3` RCAS sharpening, and surgical `When::Now` RT/LOD trims) with clean non-technical Home copy.
- Added the **Approx. VRAM fit** estimator (`budget.rs` / `budget.ts` / `vram-fit.ts`) across Home (compact clickable `.facts-bar` pill) and **Settings → Graphics** (segmented usage meter, `Experimental` / `Heavy VRAM` row badges, Turing/Ampere `DLSS Preset M/L` advisory, one-click **Trim to fit** & **Undo**, and `Config fit:` triage line in scrubbed **Copy Diagnostics**).
- Added 4 **HDR10 calibration sliders** (`HDR peak brightness`, `HDR black level`, `HDR brightness`, `HDR HUD brightness`) and **Perf Alerts** control in Graphics + render resolution previews on **Upscaler mode**.
- Hardened crash triage (`#2624` primary exception before `0xC0000409` fast-fail + 160-line rolling ring buffer), `#2623` promoted shader sidecar restoration guard, `#1301` hidden WebView2 Windows startup fallback, and seamless **zero-rebuild shader cache upgrade** from verified `v0.7.5` installations.

## 0.7.5

### v0.7.5-dukkangames.4

- Added the **"Dukkan Special" (`إعدادات دكان الخاصة`)** anti-stutter preset on Home with a clear EN/AR note recommending it whenever stuttering occurs: applies pure-CPU frame-pacing tuning (`90%` draw distance, `75%` crowd & traffic density, `30 FPS` lock, `DLSS Performance / l-perf` on RTX 20/30, `3×/4×` FG on RTX 40/50, and auto-minimize enabled) with zero `[untested]` graphics downgrades and zero shader cache bloat.
- Enabled proven CPU & frame-pacing optimizations across **all** preset modes (`Optimized`, `Dukkan Special`, `Quality`, `Custom`): launches `DukkanGamesEngine.exe` at `ABOVE_NORMAL_PRIORITY_CLASS`, enables `LARP_SUBMIT_AHEAD=1` and `LARP_IN_WORLD_PIPELINE_WORKERS=1` by default (respecting user overrides), pauses minimized WebView2 animations/blur/timers/log IPC so the launcher drops from `~1.35` CPU cores to `~0%` during play, and defaults `autoMinimize` to enabled.
- Preserved customer saves and verified shader caches across updates with zero forced re-compile wait: upgraded `shader_prep.rs` to validate `shader-replace/` by file content SHA-256 and compile-time shader/pipeline ABI instead of file timestamps, while automatically migrating verified `v0.7.5-dukkangames.1/.2/.3` receipts in place.

### v0.7.5-dukkangames.3

- Fixed **Hardware-accelerated GPU scheduling (HAGS)** failing to enable: replaced destructive `New-Item -Force` on `HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers` with non-destructive `reg.exe add ... /v HwSchMode /t REG_DWORD /d 2 /f`, added post-apply registry verification for `hags` and `pagefile`, and stopped attributing partial batch failures to UAC cancellation when another admin fix succeeded.
- Fixed intermittent **"PC Activation Required"** prompts on already-activated PCs: replaced the `reg.exe` subprocess MachineGuid lookup with direct native Win32 Registry reads (`RegOpenKeyExW` + `KEY_WOW64_64KEY`), added retry tolerance for transient file locks, mirrored verified receipts to both `%LOCALAPPDATA%\DukkanGames\Port\activation-receipt.json` and the portable Port folder, and added automatic multi-source recovery + self-healing across primary, portable mirror, and Setup's signed receipt cache.
- Collapsed duplicate Home PC Fix buttons (`Apply all recommended (N)` + `Fix Now`) into a single primary batch button summarizing every pending recommendation when 2+ fixes are available.
- Embedded a Windows **Per-Monitor V2 DPI Awareness** manifest (`PerMonitorV2, PerMonitor`) and added automatic viewport scale protection so the `1140 × 790` studio layout never clips under Windows Display Scaling or Accessibility Text Size settings.

### v0.7.5-dukkangames.2

- Fixed vertical Home clipping on the **Preparing Shaders ("Why wait now?")** callout and enlarged the notice in an unclipped `1140 × 790` non-resizable studio frame (0 px scroll overflow in both English LTR and Arabic RTL).
- Fixed **"Apply all recommended"** and **"Fix Now"** on Home (`pc_fix_batch` single-UAC batching, immediate Home card refresh after applying fixes, honest failure reporting instead of silent success on canceled UAC, `-WindowStyle Hidden` elevation script hardening, case-insensitive registry parsing, and post-apply `nvprofile` verification).
- Hardened update & save preservation guarantees: strictly blocks release archives and transactional update rollback/cleanup from modifying `data/`, `saves/`, `save-backups/`, `launcher-config.json`, `mods/`, or receipts; blocks updates while GTA VI is running; automatically snapshots saves into both `<dataDir>/7952987A/save-backups/` and `%LOCALAPPDATA%\DukkanGames\Port\save-backups\` (retaining newest 5) before applying any update; prevents startup auto-detection from repointing `dataDir` away from existing saves; and expands save discovery across Roaming/Local profiles and sibling folders.

### v0.7.5-dukkangames.1

- Upgraded DukkanGames Engine and shaders to upstream `skuza-oss/vodka` **v0.7.5** foundation: added AVX2 / FMA / BMI / MOVBE (`x86-64-v3`) startup CPU check, AMD RDNA / NVIDIA Blackwell shader fixes (`nvidia-od/191ecaed66eea3b1.compute.dxil`), promoted `.views`/`.interface`/`.cbvs`/`.srvs`/`.tsrvs`/`.tuavs` shader sidecars, retired-shader exclusion, transactional self-updater staging/rollback, `subrender_workers` Auto default (`0`), `gameLanguage`, `prepareMode`, `hidePipelineBanner`, `autoMinimize`, `rainFix`, `gpuCrashDiagnostics`, `keptMipsMb`, `dsInput` (`auto`/`native`/`sdl`), `modsDir`, `autoPadLayout`, and new Vehicles & Aircraft bindings (`Horn`, `AircraftPitchForward`, `AircraftPitchBack`, `AircraftGear`).
- Replaced the Home preset selector with **4 equal modes**: **Optimized**, **Smooth**, **Quality**, and **Custom** — where **Custom** opens a fixed zero-scroll **10-control Quick Settings modal** (`Console Profile`, `Resolution`, `Upscaler`, `Upscaler mode`, `Frame Generation + Generator`, `Draw distance`, `Texture detail`, `Motion blur`, `Upscaler sharpening`, and `Rain Fix`) right over Home in full English & Arabic RTL (`1080 × 700`).
- Enabled Series S **Native / DLAA** up to `2560 × 1440` with NVIDIA DLSS, defaulted `motion_blur = "off"`, `draw_scale = "125%"` (Optimized/Quality) or `"100%"` (Smooth), `upscaler_sharpening = "0.2"` (RCAS), RTX 20/30 Preset `L` + `l-int8`/`l-perf` + XeSS `2×`, RTX 40 Preset `L` + DLSS `2×`/`3×`, RTX 50 Preset `L` + DLSS `2×`/`3×`/`4×`, and added a 1-click conflict alert if `disableNativeMods` is enabled while Arabic Transcription is active.
- Separated optional/experimental add-ons (`NVIDIA Reflex 2 Frame Warp`, `DLSS 5 Neural Rendering`) into a dedicated Runtimes section so Core (`9/9`) verification remains isolated and automatic while keeping experimental options under **Settings → Advanced**.

## 0.6.2

- Fixed local `DKN-XXXX-XXXX-XXXX` code normalization in `receipt_gate.rs` to match Dukkan's exact backend alphabet (`ABCDEFGHJKMNPQRSTUVWXYZ23456789`), restoring full acceptance of codes containing `U` (e.g. `DKN-SCUK-WAZD-ARDJ`) while still catching ambiguous `0/1/O/I/L` characters cleanly.

## 0.6.1

- Added **Direct In-Port 1-PC Code Activation (`DKN-XXXX-XXXX-XXXX`)** directly inside the Home activation dock and **Settings -> Game & Paths**, with clipboard **Paste**, **Enter** submission, Arabic/Unicode digit normalization, instant online verification against `dukkangames.com/api/launcher/activate`, atomic Ed25519 receipt creation (`%LOCALAPPDATA%\DukkanGames\Port\activation-receipt.json`), and pre-filled WhatsApp binding-reset links (`409` / `403`).

## 0.6.0

- Enforced **offline Ed25519 1-PC activation receipt verification** before launching GTA VI (`%LOCALAPPDATA%\DukkanGames\Port\activation-receipt.json` bound to Hardware `MachineGuid` + SMBIOS UUID), with EN/AR status and Setup/Support actions when missing or on a mismatched PC.
- Added **`SetThreadExecutionState` Sleep Lock** during mandatory one-time shader compilation so Windows stays awake until shaders finish, and updated the EN/AR shader notice to clarify the ~5–15 minute first-launch window.
- Added **CDN Primary (`cdn.dukkangames.com/mods/GTA6-Arabic-v0.8.zip`) + GitHub fallback** with identical SHA-256 verification for the native Arabic localization pack.
- Added **1-Click Local Story Saves Backup & Restore (`.zip`)** inside **Settings -> Game & Paths**, preserving existing saves automatically before restoring.

## 0.5.0

- Added a **mandatory one-time shader compilation gate** before launching GTA VI, with clear lay-person EN/AR explanations, hardware/driver/game/pack cache fingerprinting, live Pause / Resume / Retry controls directly inside the Home hero card, and a reminder about the brief in-game `"Compiling pipelines"` bar after clicking Play.
- Changed default **Texture Detail** to **Full** across all GPUs and VRAM capacities (including `< 7 GB` cards and all Smart Auto-Tune presets) unless manually lowered inside **Settings -> Graphics**.
- Upgraded **scroll-wheel-free navigation** with crisp 12 px Chromium drag scrollbars, sticky Settings tabs sized cleanly for 5-tab EN/AR fit, sticky section jump pills, Arabic-IME-safe Advanced Search across English and Arabic strings, and a floating **Page Up / Page Down / Top** stepper.
- Completed 100% English & Arabic localization parity (enforced automatically by `verify-i18n.mjs`), fixed the RTL sidebar Advanced Settings switch knob direction, eliminated startup hardware auto-tune race conditions, removed Home card clutter in Advanced Mode, and kept opening hype music active until Play launches.

## 0.4.0

- Locked fixed non-resizable studio window to **1080 × 700** (100% scale, no zoom/maximize resize) and removed the Home Menu scroll wheel so all controls fit cleanly on screen in English and Arabic.
- Added instant **On-Screen Button Prompts** (`Auto`, `PC Keys`, `PlayStation`, `Xbox`) and **Arabic Transcription** (`English`, `Arabic Subtitles`, `Full Arabic`) quick-access bars directly on the Home Menu.
- Added automatic SHA-256 verified installation & font preset management for the native **Tetn5/GTA6-Arabic v0.8** localization pack (`mods/` DirectStorage font injection + 575k RTL Arabic lines + 4 Arabic font presets).

## 0.3.1

- Streamlined Simple Mode Play card (removed technical "Prepare Shaders" button from the primary hero in Simple Mode; still available in Advanced Mode) and enabled unconditional WebView2 startup audio playback for the opening hype track.

## 0.3.0

- Complete binary & workspace rebrand to **`DukkanGamesPort.exe`** and **`DukkanGamesEngine.exe`** with clean Vice City key-art theme, fixed borderless studio window, and synced start hype clip + mute control.
- Automatic sibling `<Drive>\GTA 6\Game Files` auto-discovery, determinate startup runtime verification progress bar locking `PLAY` until verified, and non-blocking `data-manifest.json` game update notice.
- Upgraded self-updater (`SHA256SUMS.txt.sig` + Ed25519) for `DukkanGamesPort.exe` and `DukkanGamesEngine.exe`.

## 0.2.2

- Fixed `Apply recommended` PC Setup action and Smooth preset VRAM threshold (`>= 11 GB` Series X / `< 11 GB` Series S consistency).
- Restricted Simple Mode keyboard shortcuts (`Ctrl+K`, tab arrows, rail arrows) to visible Simple Mode controls and fixed Home GPU Fix button label.
- Added full Arabic translations for advanced graphics descriptions, runtime descriptions, PC Setup dynamic checks, and crash banners, plus proper `Windows 10` version detection.

## 0.2.1

- Added **Simple Mode** by default with automatic SHA-256 verified installation of all runtimes on first open and before launch.
- Added automatic per-GPU/VRAM hardware optimization (`< 11 GB` Series S / `>= 11 GB` Series X, DLSS Balanced + Preset M, INT8 M + XeSS 2x on RTX 20/30, DLSS 2x/3x/4x MFG on RTX 40/50), one-tap Home tuning presets, and 1-click Home PC fix alerts in full English & Arabic.

## 0.2.0

- Full **DukkanGames Port** (`Lhbsh12/dukkangames-port`) rebrand, updated release package (`dukkangames-port-win64.zip`), and DukkanGames Launcher (`DukkanGamesLauncher.exe`) integration.

## 0.1.1

- Fixed flickering black squares on sunlit railings, docks and foliage by preserving the shadow flags for each tile.
- Updated the engine to the VODKA v0.7.0 foundation while keeping signed launcher updates.
- Kept translated shaders available on disk write failures, corrected masked pipeline fallback and expanded pipeline preloading.
- Added a link to [Spotify Radio v2.0.1](https://github.com/alexguale0508/LARP-SpotifyRadio/releases/tag/v2.0.1) in PC Setup. This optional add-on is distributed separately.

## 0.1.0

- Verify new releases against the publisher key and archive checksum before installation.
- First Windows x64 preview with @frizzynero creator credit and VODKA engine foundation.
- Includes the native UHD lighting dispatch correction, shader replacement set and hardware ray tracing support from the playtested renderer.
- The release ships source and a separate archive of performance research. Frame drops in gunfights and texture flicker near trees remain open.

Earlier version numbers belong to the upstream project. See the historical changelog in the research archive.
