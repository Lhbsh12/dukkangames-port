# DukkanGames Port changelog

## 1.0.3 - Nyquist Mip Bias Default, Identity & VEH Lock-Free Fix, Pacing & Locale Parity

- Defaulted auto mip LOD bias in `sampler.rs` to the **Nyquist anti-shimmer curve** (`-0.585` Quality / `-0.786` Balanced / `-1.0` Performance & Ultra Performance; `LARP_TEXTURE_BIAS=nvidia` remains opt-in). *(Note: measured flat within run-to-run noise vs prior baseline on RTX 3070 8 GB.)*
- Restored all 6 **`Grand Theft Auto VI`** window/shell/audio session identity hookups (`shell_identity::init`, caption/icons, lifecycle, WASAPI & spatial audio sessions).
- Replaced global `PROMOTE_LOCK` mutex in `gut_uma.rs` with lock-free per-span atomic commit state (`commit_state: AtomicU64`) to avoid blocking inside the VEH.
- Raised `<7 GiB` FG stream ceiling to `2880 MiB`, kept process-affinity-aware worker scheduling (`8` subrender workers on `>=16` LP uniform & ring-only 6P hybrid CPUs), and honored explicit `LARP_FRAME_PACING_FPS` even with unlimited sentinel.
- Added the 6 missing lighting keys across all 9 non-EN locales, pinned LF on `audit/golden.json`, updated `IngameQuicksheetArabic` golden, removed unfulfilled Agility `620` exports from `larp-gpu` lib tests (kept in `DukkanGamesEngine.exe`), and aligned stale `larp-gpu`/`larp-hle` unit tests (`bindings.ini` untouched).

## 1.0.2 - 6 GB/8 GB VRAM Pacing, Lighting Split & FG Stability

- Raised `<7 GiB` FG stream cap, added `LARP_HOST_RAM_FLOOR_MB=512`, `low_spec_8gb` Balanced default, live XeSS FG audit, and native 4-way lighting split for `threads >= 4` (`cache-v08` compatible).

## 1.0.1 - Clean lmb-upstream v0.8.1 Engine Foundation

- Rebased standalone `DukkanGamesEngine.exe` onto clean `lmb-upstream v0.8.1` (`82a3657`) with isolated `cache-v08` shader ABI and GPL-3.0 corresponding source packaging.

## 0.9.0-exp.4 - Visual, WCAG Contrast, Mods Gallery & Arabic Polish Pass

- Achieved **WCAG AA contrast** (`0` low-contrast failures across all `13` EN/AR views) by darkening `--accent` to `#2563eb` (`5.17:1` with white text) and `--accent-hover` to `#1d4ed8`.
- Made **Play** the sole bright gradient hero CTA; refined active segmented controls (`PlayStation`, `Full Arabic`, `Series S`, `Borderless`, etc.) to a matte Vice tint with crisp blue/pink borders.
- Redesigned **Mods** with a full-width compact **Mod Engine (VISE)** host strip above a symmetrical **`2×2`** feature grid, fixed the **Arabic Localization** (`gta6_arabic_fr.dll`) full-width card layout, locked byte-size units (`\u00A0` + `nowrap`), split mutual-exclusion pills into **`Active` / `نشط`** and **`Exclusive` / `بديل حصري`**, and fixed RTL hotkey/badge alignment.
- Fixed **`Dukkan Enhanced`** badge overflow at `1280×720`, trimmed Home padding (`play_ar` `815/815`), made **Settings** `.section-jump-bar` `fit-content`, aligned footer pager button radius, kept `DukkanGames Port` / `دكّان الألعاب بورت` on 1 line, raised sidebar link/fact hit targets, improved disabled Profile button legibility, and expanded hero `max-height` when shader/runtime progress is active.
- Fixed Arabic `formatChoiceLabel` lowercase lookup so **`HDR tone mapper`** renders **`تلقائي (المُحوّل الافتراضي)`**, added `Auto (...)` + dynamic shader heap regex translations, translated all `Native Dukkan Engine shaders active` PC Setup strings, tightened AR hero copy to `"جاهز للتشغيل"`, refined VRAM/DualSense phrasing (`USB و Bluetooth`), and simplified the NativeFirstPerson AR control hint.

## 0.9.0-exp.3 - Dual Optimized Profiles, Vice City Redesign, Reset Profile, F10×2 Overlay & Arabic-Enabled Standard Mods

- Split the locked read-only optimized preset into dual GPU-tier profiles: **`optimized (rtx 20/30)`** (`xess 2x`) and **`optimized (rtx 40/50)`** (`mvfg 2x`), retiring legacy `optimized`.
- Defaulted the launcher window to **`1600×900`** with a single **Dukkan Vice City** matte-slate blue/pink theme, proportional zero-scroll **Home** layout, uncropped Jason/Lucia hero, and enlarged **Play** button (full **EN/AR RTL** parity).
- Restored and renamed all 6 **Smart PC Auto-Tune** presets: **Dukkan Enhanced**, **6 GB VRAM**, **Medium**, **High**, **Ultra**, and **Cinematic**; kept Auto-Tune and Saved Profiles mutually exclusive.
- Added a **Profile `Reset`** button restoring original default port settings and re-selecting **Dukkan Enhanced**.
- Added **`F10` twice** quick-to-full in-game overlay switching (`Esc` closes immediately; `Shift+F10` still opens the full menu directly).
- Calibrated the **DXGI VRAM meter** and fixed **PC Setup** `Apply recommended`.
- Bundled Arabic-aware standard mods (**OFF by default** on fresh installs, synced automatically when Full Arabic is active): **Mod Engine (VISE)** (`xinput1_4.dll` + Arabic-enabled `vise_core.dll`), **Trainer & Cheats Menu** (`vise-menu.asi`, `Insert / F4`, Arabic glyph atlas fixed), **Mango Menu** (`MangoMenu.asi`, `F4`, mutually exclusive with `vise-menu.asi`, `update_check=0` to preserve Arabic & hotkey), **First-Person Camera** (`NativeFirstPerson.asi`, Camera Menu → `Y` + visual Arabic-shaped Pause Menu), and **Minimap Speedometer** (`gtavi_minimap_speedometer.asi`, automatic in vehicle with Arabic unit support).

## 0.9.0-exp.2 - Stability, Hardening, Home Profiles, Optimized Preset, Standard Mods & Arabic Pill Fix

- Moved the full **Profiles** card directly below **Smart Tune** on the **Home (`Play`)** tab and fixed profile action refresh states.
- Auto-seeded the **`optimized`** profile (`b09_2x_hibase_cap40`: `sr=8`, `async=0`, `40` FPS cap, `mvfg 2x`, `dlss balanced`) without changing the active profile, preserving customer `language`, theme, Arabic settings, and keybinds via section-merged `settings.ini` and optional `ProfileLauncherSettings` fields (with deletion tombstone).
- Hardened the **Mods** stack: reconciled `modsDir` / `LARP_MODS_DIR` across launcher, `arabic_mod.rs`, and engine; added multi-host `ASI_HOSTS` dedup, companion collision checks, multi-mod ZIP manifests, async race guards, RTL callout border fix, and a data-driven **Standard Mods** registry (`Standard` badge, EN/AR descriptions/hotkeys/credits, `VISE` host auto-enable with notice, Restore default, all OFF by default).
- Fixed engine/runtime hardening findings (`LARP_PLUGIN_HOST` case-insensitive detection, `GetSystemDirectoryW` bounds/separator guard, blind `winmm.dll` MFG misclassification, `LoadLibraryExW` companion DLL resolution, pre-`DllMain` breadcrumbs, quoted `LARP_MODS_DIR`).
- Fixed Arabic loading-pill tail clipping (`locales/ar.json` + exact pixel width in `raster_top_pill`), BiDi paired-bracket grouping (`RTX 4050 (6 GB)`), ZWNJ/ZWJ shaping, RTL switch mirroring, and `.ltr-isolate` helper; aligned `pcsetup.rs` `check_preset` message and `applySetupFix('preset')` error handling.
- Fixed stale `0.8.0.0` PE version on `DukkanGamesEngine.exe` (`0.9.0.2` / `0.9.0-exp.2`).

## 0.9.0-exp.1 - Experimental LMB v0.7.0-hotfix2 Engine, Arabic/RTL Fixes & Custom Profiles

- Upgraded `DukkanGamesEngine.exe` onto the LMB **`v0.7.0`** (`862f596`) + `hotfix1`/`hotfix2` engine baseline with isolated `cache-v07` shader cache and `shader-prep-receipt-v07.json` (preserving `cache-v06`, saves, `SavesVault`, and `profiles/` for seamless switching back to Stable).
- Fixed Arabic localization mod hook coexistence (`ui_text` hook yields cleanly to `gta6_arabic_fr.dll` — `15/15` font chunks patched, zero `prologue mismatch`), restored proportional cursive Arabic rendering in `F10` / `Shift+F10` / boot bar, localized remaining `Shift+F10` Arabic labels/defaults, fixed `F10` tab clipping, and fixed `Shift+F10` z-order above the loading bar.
- Added shared **Custom Profiles** (`profiles/*.json`) + **Switch Back to Stable** channel controls, `arabic_mod.rs` auto-install/SHA-256 repair/offline fast-fail, `6 GB VRAM` (`2 levels down` + `2×` FG) with RTX 40 `2×`/`3×`/`4×` MFG selector, VODKA keybind unification (`Horn = N` fix), `refreshBindings()` empty-payload guard, and CI `clang-cl` native `opus-1.5.2` verification.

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
