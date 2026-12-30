# Updating Upstream Tequila (`scripts/update-tequila.md`)

Runbook for rebasing DukkanGames Port's clean 9-commit stack onto a new upstream Tequila release tag (e.g., `v1.0.1`, `v1.1.0`) while preserving 1:1 upstream engine parity, clean EOL hygiene, and full `/gta6` compliance.

All commands use **Windows PowerShell 5.1** (`;` + `$LASTEXITCODE`). Never run `git push`, `git tag`, signing, or publish commands until explicitly approved.

---

## 1. Pre-Flight & Backup (Before Touching Any Branch)

```powershell
# Confirm zero busy build/game processes and clean working tree
Get-Process | Where-Object { $_.ProcessName -match 'cargo|rustc|link|game_scarlett|DukkanGames|vodka|virage' }
git status --short
git rev-parse --is-shallow-repository   # MUST be false
git rev-parse --short feat/lmb-v0.7.0-hotfix2   # MUST be 3d01af0

# Optional: export current stack as patch series for reference/rollback
$stamp = (Get-Date).ToString('yyyyMMdd-HHmmss')
git format-patch tequila-upstream..HEAD -o "dist\patches-before-update-$stamp"
```

---

## 2. Fetch New Upstream Tequila Tag (Fetch-Only Remote)

`tequila-src` is configured fetch-only (`push = no_push`, `tagOpt = --no-tags`) so upstream tags never pollute Dukkan's local tags or trigger release workflows.

```powershell
$newTag = 'v1.0.1'   # Replace with target upstream Tequila tag

git fetch --no-tags tequila-src "refs/tags/${newTag}:refs/remotes/tequila-src/tags/${newTag}"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$oldBase = (git rev-parse tequila-upstream).Trim()
$newBase = (git rev-parse "refs/remotes/tequila-src/tags/${newTag}^{commit}").Trim()
Write-Host "Advancing tequila-upstream: $oldBase -> $newBase ($newTag)"

# Inspect what changed upstream before rebasing
git log --oneline "$oldBase..$newBase"
git diff --stat "$oldBase..$newBase"
```

---

## 3. Dry-Run Rebase on a Scratch Branch

Always test the rebase on a scratch branch first so your working branch stays untouched if conflicts need study.

```powershell
$workBranch = "chore/tequila-$newTag-rebase"
git checkout -b $workBranch
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

git rebase --onto $newBase $oldBase
```

### Per-Commit Conflict Resolution Guide

| Commit | Scope | Typical Conflict Resolution |
| --- | --- | --- |
| **1** | Dukkan-only assets, `launcher/`, `presets/`, `tools/` | Keep Dukkan's `launcher/` & `presets/`; review upstream `launcher/` changes separately for any new IPC/env vars needed in Dukkan's launcher. |
| **2** | Dual-binary split (`DukkanGamesEngine` / `DukkanGamesClassic`) | Refresh `Cargo.toml`/`Cargo.lock` version (`<newTag>-dukkangames.1`) and verify `classic-only` `--native` exit 2 guard in `apps/larp/src/main.rs` and `apps/larp/build.rs`. |
| **3** | Branding, icons, AppUserModelID, WASAPI, `OverlayPalette::DUKKAN`, locales | Keep upstream logic; re-apply Dukkan strings/icons and re-scrub any newly added `native/locales/*.json` keys. |
| **4** | Mod loader (`LARP_MODS_DIR_ONLY`, `all-off.txt`, `LARP_NATIVE_CONTROLS`, VISE) | Preserve Dukkan's `mods.rs` guards alongside any new upstream mod hooks. |
| **5** | Arabic hooks (`arabic::install`, `LAF1` `data.rpf`) | Re-verify `reads.rs` hook around upstream's `streamed` / `unpacked` decompression path. |
| **6** | CLI & runtime (`--console`, `nvprofile`, `LARP_PC_ADAPTER_LUID`, `SleepLockGuard`, priority, `native-card --json`) | Keep upstream `nvprofile.rs`/`card.rs` improvements and retain Dukkan's CLI flags & rBAR binary settings. |
| **7** | Menu/prep UX parity (Exit Game kept, Trophies removed, Stage-2 Play now blocked) | If upstream adds new achievement/trophy files, delete them and add their paths to `scripts/upstream-allowlist.txt`. |
| **8** | Packaging, CI, `.gitattributes`, parity verifier | Keep upstream `.gitattributes` LF rules merged with Dukkan's 2 mod-locale rules; check `RETIRED` shaders and any new third-party licenses in `build-release.ps1`. |
| **9** | `AGENTS.md` | Update version/architecture notes if upstream introduced new crates or runtime files. |

After resolving any conflicts (`git add <files>; git rebase --continue`), advance `tequila-upstream` locally:

```powershell
git branch -f tequila-upstream $newBase
```

---

## 4. Mandatory Verification Gates (`/gta6`)

```powershell
# 1. Upstream parity & EOL hygiene gate
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-upstream-parity.ps1
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 2. Verify larp-pack LF digest integrity
cargo test --manifest-path Cargo.toml --target x86_64-pc-windows-msvc -p larp-pack
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

# 3. Run full /gta6 Steps 1, 2, 4, 5A, 5B, 5C (BAR1-matched), 6 (inspect every PNG), and 7.
```
