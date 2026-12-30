# DukkanGames Port — Repository AI Guide (`AGENTS.md`)

**Canonical Path:** `C:\DUKKAN\Dukkan-Port-Launcher\dukkangames-port`  
**GitHub:** `Lhbsh12/dukkangames-port`  
**Engine Base:** Untouched upstream **Tequila `v1.0.0`** (`tequila-upstream` pinned at `e5ae11a553eb8b06925acf306d99958245f9bce5`, fetch-only remote `tequila-src` → `https://github.com/recompdev/tequila.git`)  
**Architecture:** Single-Package **Dual-Engine** (`DukkanGamesEngine.exe` Direct Native + `presets/classic-engine/DukkanGamesClassic.exe` Classic Compatibility) with Tauri + TypeScript bilingual EN/AR launcher (`DukkanGamesPort.exe`)  
**6 GB VRAM Experimental Channel (`feat/lmb-v0.7.0-hotfix2`):** `v0.9.0-exp.4` (**MUST stay pinned at `3d01af0`** — never move, delete, or rebase)

---

## 1. Rebaseable Fork Architecture & Upstream Parity

DukkanGames Port maintains **1:1 upstream engine parity** by keeping the standard top-level Tequila workspace layout (`apps/larp`, `crates/*`, `native/*`, `shaders/*`, `third-party/*`) and layering Dukkan customizations as a small, 3-way rebaseable commit stack on top of `tequila-upstream`:

1. **Commit 1:** Dukkan-only launcher (`launcher/`), presets (`presets/`), licenses (`licenses/`), Arabic pack/tools (`tools/arabic/`, `native/crates/tequila-pc/src/arabic/`, `native/locales/ar.json`), icons/resources (`apps/larp/resources/`, `dukkan_logo.rgba.zlib`), standalone modules (`cpu_guard.rs`, `panels/pause.rs`), docs (`docs/mods.md`).
2. **Commit 2:** Dual-binary split (`DukkanGamesEngine.exe` + classic-only `DukkanGamesClassic.exe`, `--native` exit `2`, `DUKKAN_PORT_BUILD_ID`).
3. **Commit 3:** Branding, icons, `DukkanGames.GTAVI` `AppUserModelID`, WASAPI session branding, `OverlayPalette::DUKKAN`, scrubbed user-visible strings & locales.
4. **Commit 4:** Mod loader (`LARP_MODS_DIR_ONLY`, per-folder `all-off.txt`, `LARP_NATIVE_CONTROLS`, duplicate `native_input.dll` skip, VISE/ViceHook handoff).
5. **Commit 5:** Native Arabic hooks (`arabic::install`, `LAF1` `data.rpf` font override).
6. **Commit 6:** CLI & runtime customizations (`--console` on Classic `prepare-shaders`, `nvprofile --status/--mb/--exe` + NVIDIA rBAR, `LARP_PC_ADAPTER_LUID`, `SleepLockGuard`, `ABOVE_NORMAL_PRIORITY_CLASS`, `native-card --json`).
7. **Commit 7:** Menu/prep UX parity (Exit Game kept in BOTH Classic & Native, Trophies removed cleanly incl. dead `pub mod trophy;` in `tequila-overlay`, Stage-2 `Play now` hard-blocked in BOTH Classic & Native).
8. **Commit 8:** Packaging/CI/EOL hygiene (`build-release.ps1` `RETIRED` shader filter, exact Classic build-ID check, `-SkipBuild`, RenoDX + faster-startup licenses, raw shader freshness, `.gitattributes` LF rules for `larp-shader`/`larp-pack`/`shaders/*replace*`), plus `scripts/verify-upstream-parity.ps1`, `scripts/upstream-allowlist.txt`, and `scripts/update-tequila.md`.
9. **Commit 9:** This `AGENTS.md`.

### Upstream Parity Guard & Future Tequila Updates

- **Verify parity (must PASS before any merge or release):**
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-upstream-parity.ps1
  ```
  Fails on any EOL-only diff noise, any modified/deleted upstream file outside `scripts/upstream-allowlist.txt`, or any divergence in core performance modules (`cardmem*`, `shader_cache.rs`, `pipeline/*`, `dlss*`, `fsr*`, `xess*`, `rr*`, `rt*`, `reflex*`, `framewarp*`, `hdr*`, `reno4*`).
- **Update to a newer Tequila release tag:** Follow [scripts/update-tequila.md](scripts/update-tequila.md) (fetch `--no-tags` via `tequila-src`, dry-run `git rebase --onto` on a scratch branch, run parity + `/gta6` gates).

---

## 2. Fast Code Map (Where to Edit Directly)

### Engine & Native Workspaces
| Path | Owns |
| --- | --- |
| `apps/larp/` | `DukkanGamesEngine.exe` (`--features native-pack`) and `DukkanGamesClassic.exe` (`--features classic-only`), CLI, `native-card --json`, `prepare-shaders`, `SleepLockGuard`, Win32 prep window (Quit-only, embedded icon). |
| `crates/larp-gpu/` | Classic D3D12 host (`host.rs`, `LARP_PC_ADAPTER_LUID`), NVIDIA profile + rBAR (`nvprofile.rs`), `OverlayPalette::DUKKAN` & `dukkan_logo.rgba.zlib` (`overlay/`). Core perf modules stay 1:1 upstream. |
| `crates/larp-modman/` | Shared mod folder manager (`ManagedOwner` for Arabic/Standard Mods, `all-off.txt`, soft-remove). |
| `native/crates/tequila-pc/` | Direct Native engine runtime: `arabic/` (`LAF1` `data.rpf` font hook + text hooks), `mods.rs` (`LARP_NATIVE_CONTROLS`, VISE handoff), `panels/pause.rs` (Exit Game only, zero Trophies), `panels/waiting.rs` (Quit-only), `system/{icon,mod,program,window}.rs` (PE icon/version branding, AppUserModelID). |
| `native/crates/tequila-overlay/` | Native F9/F10 overlay bridge (dead `pub mod trophy;` removed). |
| `native/crates/tequila-sound/` | WASAPI audio session display name & icon branding (`endpoint.rs`). |

### Launcher Backend (`launcher/src-tauri/src/`)
| File | Owns |
| --- | --- |
| `pcsetup.rs` | Engine-specific (`PresetEngine::Native` vs `PresetEngine::Classic`) 6-card VRAM Auto-Tune presets (`6gb-vram`, `8gb-vram` [Recommended], `10gb-vram`, `12gb-vram`, `16gb-vram`, `24gb-vram` + `custom`), per-card resolution pills (`720p`/`1080p`, `1080p`/`2k`, `1080p`/`2k`/`4k`), legacy migration (`series-x → 12gb-vram`, `ps5-pro → 16gb-vram`), DPI-aware monitor clamping, `prepare_launch_settings_changes()`. |
| `hardware.rs` | Embedded `dukkan-gpu-probe.exe.zlib` (MSVC Agility SDK 620 — MUST remain byte-identical across `dukkangames-launcher`, `dukkangames-port`, and `dukkangames-port-bridge-084`), 7-case ReBAR + Windows + laptop chassis routing & Case 5/6 `needsAutoDrsSetup`. |
| `process.rs` | Dual-engine launch orchestration (`DukkanGamesEngine.exe` vs `DukkanGamesClassic.exe`), clean Classic env (`configure_classic_env_full()` + `MANAGED_LARP_ENV_KEYS`, `LARP_LAZY_PIPELINES=0`), RTX 50 native MFG exclusion (`resolve_mfg_unlocker`), `LARP_NATIVE_CONTROLS` & `LARP_MODS_DIR_ONLY`. |
| `config.rs` & `dukkan_config.rs` | `launcher-config.json` schema, legacy trophy key deserialization tolerance, `v7| → v8|` first-boot preset reset. |
| `settings.rs` | `settings.ini` atomic UTF-8 (no BOM) read/write (`#[path]`-includes `native/crates/larp-game/src/settings.rs`). |
| `arabic_mod.rs` | Arabic pack install/upgrade (`GTA6-Arabic-v0.8.3.zip`, CDN + GitHub fallback, SHA-256 verification), Classic vs Native staging (`arabic_data\v1\`). |
| `mods.rs` | Built-in Standard Mods (`xinput1_4.dll`, `vise-menu.asi`, `MangoMenu.asi`) mutual exclusion, self-healing (`DukkanGames-StandardMods-v0.8.4.zip`), JF PC Native Controls sync (`native-bindings.default.ini`, `MenuKey = F5`). |
| `saves.rs` | Atomic `save-profiles/` (`saves/` + `storage/`) switching with `ASAV` mission title & story-% decoding. |
| `system_state.rs` & `shortcuts.rs` | Smart Pagefile (internal fixed NTFS SSDs, 1-click restore), Reboot Guard persistence, Desktop & Start Menu shortcuts (`Grand Theft Auto 6.lnk --quick-play` + `DukkanGames Port.lnk`). |
| `updater.rs` | Ed25519-signed GitHub Releases updater (`dukkan-update-ed25519.pub`), 1-click rollback (`previous-update-backup`), `allowed_release_entry` allowlist. |

### Launcher Frontend (`launcher/src/`)
| File | Owns |
| --- | --- |
| `main.ts` | Home (`1360×880` zero-scroll 2×3 6-card VRAM grid + full-width `custom` bar), per-card resolution pills, Quick Play (`780×500` + Fix Now bar), Slim Custom Quick Settings modal, Settings (`Graphics`/`Keybinds`/`Advanced`), Mods. |
| `startupGuard.ts` | `v7| → v8|` first-boot reset, `v8|` edit preservation, `NON_TUNE_SETTING_KEYS` symmetry. |
| `types.ts` & `dukkan.css` | Shared TS/IPC types, Vice City dark-glass styling, LTR/RTL layouts. |
| `i18n/en.json` & `i18n/ar.json` | Bilingual EN/AR strings (must pass `node launcher/scripts/verify-i18n.mjs`, zero foreign branding or BIOS/VBIOS nag copy). |

---

## 3. Hard Execution Rules & Verification Pipeline (Windows PowerShell 5.1)

- **Shell:** Windows PowerShell 5.1 only — use `; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }` (never `&&`/`||`), `npm.cmd`/`npx.cmd`, and `--target x86_64-pc-windows-msvc` for `dukkangames-port`, `native`, and `larp-modman`.
- **Two-Phase BAR1 Rule:** Direct Native (`--engine native`) ONLY with `BAR1 Total > 256 MiB` (ReBAR ON); Classic Compatibility (`--engine classic`) ONLY with `BAR1 Total <= 256 MiB` (ReBAR OFF).
- **Local-Only Default:** Never run `git push`, `git tag`, Ed25519 signing, GitHub Release publish, R2/VirusTotal upload, or Cloudflare deploy without explicit user authorization.
- **Full Pre-Release Runbook:** Follow `/gta6` (`C:\Users\mhxha\.gemini\config\skills\gta6\SKILL.md`) and `C:\DUKKAN\Dukkan-Port-Launcher\MASTER_PRE_RELEASE_CHECKLIST.md`.

### Version Files to Bump Together (7 manifests + lockfiles)
`Cargo.toml`, `Cargo.lock`, `native/Cargo.lock`, `native/crates/tequila-overlay/Cargo.toml`, `launcher/package.json`, `launcher/src-tauri/Cargo.toml`, `launcher/src-tauri/Cargo.lock`, `launcher/src-tauri/tauri.conf.json`, `CHANGELOG.md`.

### Core Local Verification Commands
```powershell
# 1. Upstream parity & larp-pack LF digest integrity
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-upstream-parity.ps1
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path Cargo.toml --target x86_64-pc-windows-msvc -p larp-pack
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 2. Engine, launcher & modman automated tests (/gta6 Step 2)
cargo test --manifest-path native\Cargo.toml --target x86_64-pc-windows-msvc -p larp-game
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path native\Cargo.toml --target x86_64-pc-windows-msvc -p tequila-pc --lib -- mods:: ending:: arabic::
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path Cargo.toml --target x86_64-pc-windows-msvc -p larp-gpu -- nvprofile
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path Cargo.toml --target x86_64-pc-windows-msvc -p larp -- native::
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path launcher\src-tauri\Cargo.toml --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cargo test --manifest-path crates\larp-modman\Cargo.toml --target x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 3. Launcher frontend build, tests & i18n
Push-Location launcher
npm.cmd run build; if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
node --test tests/*.test.ts; if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
node scripts/verify-i18n.mjs; if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
node scripts/verify-rollback-preservation.mjs; if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
Pop-Location

# 4. Local fat-LTO dual-engine release package (packages DukkanGamesClassic.exe at presets/classic-engine/)
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1 -Lto fat
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
```

---

## 4. Protected & Retired Branches (Never Alter)

- **`tequila-upstream`:** Read-only local mirror of upstream Tequila tag (`e5ae11a5` for `v1.0.0`). Only advance during documented Tequila upgrades (`scripts/update-tequila.md`).
- **`feat/lmb-v0.7.0-hotfix2`:** MUST stay pinned at `3d01af0` (`v0.9.0-exp.4`).
- **`upstream`:** Legacy Whiskey `v0.1.1` reference (`08fdb9c`) — keep untouched.
- **`retired/*`:** `retired/engine-v101`, `retired/lmb-v0.8.0-engine-wip`, `retired/v3-upgrade-bridge-08`, `retired/v3-upgrade-bridge-09` — archived Launcher 3.x / Engine v1.0.x work, never release from.
