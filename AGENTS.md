# DukkanGames Port — Repository AI Guide (`AGENTS.md`)

**Canonical Path:** `C:\DUKKAN\Dukkan-Port-Launcher\dukkangames-port`  
**GitHub:** `Lhbsh12/dukkangames-port`  
**Mainline Stable (`main`):** `v0.8.4-dukkangames.2` (LMB v0.6.3 engine, native shaders, Arabic pack `v0.8.3`, self-healing MangoMenu + VISE Menu)  
**6 GB VRAM Experimental Channel (`feat/lmb-v0.7.0-hotfix2`):** `v0.9.0-exp.4` (**ACTIVE** via `experimental.flag` — never delete or mark retired)

---

## 1. Fast Code Map (Where to Edit Directly)

### Rust Backend (`launcher/src-tauri/src/`)
| File | Owns |
| --- | --- |
| `pcsetup.rs` | Smart PC Auto-Tune presets (`dukkan-enhanced` / `dukkan-enhanced-2` / `dukkan-enhanced-visuals` / `series-x` / `ps5-pro` / `cinematic` / `custom`), `normalize_tune_mode` legacy aliases, `check_preset`, `settings.ini` generation. |
| `config.rs` | `launcher-config.json` schema, migration from old preset IDs/names, default first-run preset (`dukkan-enhanced-2`). |
| `settings.rs` | `settings.ini` atomic read/write (UTF-8 without BOM), stale key clearing (e.g. removing `texture_detail = 1 level down` on Visuals preset). |
| `process.rs` | Engine launch environment (`LARP_KEPT_MIPS_MB`, DLSS preset, stream budget, async compute, XeSS FG). |
| `arabic_mod.rs` | Arabic pack install/upgrade (`GTA6-Arabic-v0.8.3.zip`, CDN + GitHub fallback, legacy byte-size auto-upgrade from `v0.8` & `v0.8.2`, SHA-256 verification). |
| `mods.rs` | Built-in MangoMenu + VISE Menu management, mutual-exclusion toggle, startup/on-demand self-healing (`ensure_standard_mods`), and SHA-256-verified CDN/GitHub `DukkanGames-StandardMods-v0.8.4.zip` recovery. |
| `updater.rs` | Signed GitHub Releases updater (Ed25519 `dukkan-update-ed25519.pub`), `experimental.flag` (`v0.9.0-exp.*`), and 1-click rollback (`previous-update-backup`). |
| `shader_prep.rs` | Stage 1 & 2 shader preparation progress and receipt validation. |
| `main.rs` | Tauri IPC commands wired to frontend. |

### Frontend (`launcher/src/`)
| File | Owns |
| --- | --- |
| `main.ts` | UI rendering, `renderSmartTuneCard` (Gold/Green/Pink cards), `applyHardwareTune`, `resolveHardwareProfile`, MFG hide guards for strict XeSS presets. |
| `startupGuard.ts` | Preset-match detection (`doesConfigMatchPreset`) and custom-mode fallback. |
| `types.ts` | `TunePresetId` and shared TS/IPC types. |
| `dukkan.css` | Card themes (`.is-enhanced`, `.is-recommended`, `.is-visuals` + badges). |
| `i18n/en.json` & `i18n/ar.json` | Full bilingual EN/AR strings (must pass `node launcher/scripts/verify-i18n.mjs`). |

---

## 2. Smart PC Auto-Tune Hero Presets (Current Contract)

1. **Card 1 — Gold (`dukkan-enhanced`):** **Dukkan Classic** / **دكّان كلاسيك** (classic anti-stutter settings; Reset target).
2. **Card 2 — Green, `Recommended` (`dukkan-enhanced-2`):** **Dukkan Enhanced Performance** / **دكّان المطوّر — أداء** (first-run default; `streamBudget: 3000`, `keptMipsMb: 1600`, `asyncCompute: false`, `dlssPreset: "default"` [M], `upscaler: dlss` `performance`, `texture_detail: 1 level down`, strict `XeSS 2×` on ALL GPUs incl. RTX 40/50).
3. **Card 3 — Pink, `Best Visuals` (`dukkan-enhanced-visuals`):** **Dukkan Enhanced Visuals** / **دكّان المطوّر — جرافيك** (`streamBudget: 3000`, `keptMipsMb: 1600`, `asyncCompute: false`, `dlssPreset: "L"`, `upscaler: dlss` `balanced`, Full/default textures — clears stale `texture_detail`, `skipIntro: true`, strict `XeSS 2×` on ALL GPUs incl. RTX 40/50).

**Hard Invariants:**
- Never write unknown `hdr` or `ray_reconstruction` keys into `settings.ini`.
- Never rename hardware `console: "series-s"` checks when modifying preset IDs.
- Keep `dukkan-enhanced-2` and `dukkan-enhanced-visuals` strictly `upscaler: dlss` + `frameGenerator: xess` (`2x`) even on RTX 40/50.

---

## 3. Standard Verification, Build & Release Pipeline

Version files to bump together: `launcher/package.json`, `launcher/src-tauri/Cargo.toml`, `launcher/src-tauri/Cargo.lock`, `launcher/src-tauri/tauri.conf.json`, `CHANGELOG.md`.

```powershell
# 1. Verify (run from repo root)
cd launcher; npm.cmd run build; npx.cmd tsx --test tests/startupGuard.test.ts; node scripts\verify-i18n.mjs; node scripts\verify-rollback-preservation.mjs; cd ..
cargo test --manifest-path launcher\src-tauri\Cargo.toml --locked

# 2. Build release package (reusing verified DukkanGamesEngine.exe)
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-release.ps1 `
  -PackageName "dukkangames-port-win64" `
  -NativeShadersOnly `
  -PrebuiltEngineExe "C:\DUKKAN\Backups\Prebuilt-Engine\DukkanGamesEngine.exe"

# 3. Archive source + write header-bound SHA256SUMS.txt + Ed25519 sign & verify (NEVER print/read whiskey-release.key)
git archive --format=zip --output="dist\dukkangames-port-source.zip" HEAD
# Note: SHA256SUMS.txt MUST begin with `# DukkanGames Port Lhbsh12/dukkangames-port <tag>` (UTF-8 without BOM)
node scripts\sign-ed25519.mjs `
  --key "C:\DUKKAN\Private-Data\launcher-keys\whiskey-release.key" `
  --input dist\SHA256SUMS.txt --output dist\SHA256SUMS.txt.sig
node scripts\verify-ed25519.mjs `
  --pub launcher\src-tauri\dukkan-update-ed25519.pub `
  --sums dist\SHA256SUMS.txt --sig dist\SHA256SUMS.txt.sig `
  --asset dist\dukkangames-port-win64.zip --name dukkangames-port-win64.zip
```

---

## 4. Retired Branches (Do NOT Release From)

`retired/engine-v101`, `retired/lmb-v0.8.0-engine-wip`, `retired/v3-upgrade-bridge-08`, and `retired/v3-upgrade-bridge-09` archive the abandoned Launcher 3.x / Engine v1.0.x work. See `C:\DUKKAN\WORKSPACE_MAP.md`.
