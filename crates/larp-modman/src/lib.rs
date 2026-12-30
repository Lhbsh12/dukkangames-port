//! Manages the `mods\` folder beside `DukkanGamesEngine.exe`: listing,
//! enabling, disabling, adding, soft-removing, and ordering `.dll`/`.asi` mods.
//! Both the engine (`apps/larp`), the CLI (`DukkanGamesEngine.exe mods` /
//! `DukkanGamesMods.exe`), and the desktop launcher go through this crate so
//! they agree on state, safety boundaries, and load order.
//!
//! Inside `mods\`:
//! - `arabic_data\`, `gta6_arabic_fr.{dll,ini}`, `gta6_arabic_subs.{dll,ini}`:
//!   owned by the launcher's Arabic localization manager (`arabic_mod.rs`).
//!   Exposed read-only in [`list`] as [`ManagedOwner::ArabicLocalization`] and
//!   refused with [`ErrorKind::PermissionDenied`] on every mutating operation.
//! - `*.dll`, `*.asi`: enabled user mods.
//! - `disabled\`: disabled user mods, never loaded.
//! - `removed\`: soft-deleted backups (`<stem> (N).<ext>`), never unlinked.
//! - `load-order.txt`: optional, one user mod file name per line, first loads first.
//! - `all-off.txt`: while it exists, third-party user mods (and `vicehook.dll`)
//!   are skipped on launch while active Arabic localization remains enabled.
//!   (`LARP_NO_MODS=1` turns 100% of mods off, including Arabic.)

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub mod lcp1;
pub mod truekeys;

pub const DISABLED_DIR: &str = "disabled";
pub const REMOVED_DIR: &str = "removed";
pub const ORDER_FILE: &str = "load-order.txt";
pub const OFF_MARKER: &str = "all-off.txt";
/// `LARP_NO_MODS=1` disables 100% of mods (including Arabic localization) for one run.
pub const NO_MODS_ENV: &str = "LARP_NO_MODS";

/// Directory inside `mods\` reserved for Arabic localization payloads; ignored on mod scans.
pub const ARABIC_DATA_DIR: &str = "arabic_data";
/// Hidden directory inside `mods\` storing `.zip` package companion manifests.
pub const MANIFESTS_DIR: &str = ".manifests";
/// Filenames inside `mods\` reserved exclusively for Arabic localization management.
pub const ARABIC_MANAGED_FILES: &[&str] = &[
    "gta6_arabic_fr.dll",
    "gta6_arabic_subs.dll",
    "gta6_arabic_fr.ini",
    "gta6_arabic_subs.ini",
];
/// Active Arabic localization DLLs that may be loaded first by the engine.
pub const ARABIC_MOD_DLLS: &[&str] = &["gta6_arabic_fr.dll", "gta6_arabic_subs.dll"];
/// Plugin host DLLs that own neighboring `.asi` files inside the same folder.
pub const ASI_HOSTS: &[&str] = &["vicehook.dll", "vise.dll"];

/// Game executable and package descriptor used to identify the game install folder.
pub const GAME_EXE: &str = "game_scarlett_master.exe";
pub const GAME_CONFIG: &str = "MicrosoftGame.config";

const OFF_TEXT: &str = "All third-party user mods are off while this file exists (Arabic localization stays active).\r\n\
Delete this file, or run `DukkanGamesEngine.exe mods on`, to turn user mods back on.\r\n";
const ORDER_HEADER: &str = "# Load order: one mod file name per line, the first loads first.";

/// Returns `true` if `name` is reserved exclusively for Arabic localization management.
pub fn is_arabic_managed(name: &str) -> bool {
    let trimmed = name.trim();
    ARABIC_MANAGED_FILES
        .iter()
        .any(|managed| managed.eq_ignore_ascii_case(trimmed))
}

fn is_arabic_data_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(ARABIC_DATA_DIR)
}

fn is_game_root(folder: &Path) -> bool {
    folder.join(GAME_EXE).is_file() || folder.join(GAME_CONFIG).is_file()
}

/// The game install folder that `dir` is inside of (or equal to), if any.
pub fn game_folder_of(dir: &Path) -> Option<PathBuf> {
    let dir = std::path::absolute(dir).ok()?;
    // A standalone game EXE in a downloads directory must not lock every
    // independent portable installation beneath it. Never exempt the game
    // directory itself or an ancestor containing game archives.
    let mut portable = false;
    for folder in dir.ancestors() {
        if is_game_root(folder) {
            if !portable || folder.join(GAME_CONFIG).is_file() || folder.join("shaders.rpf").is_file() || folder.join("common.rpf").is_file()
                || folder.join("update.rpf").is_file() {
                return Some(folder.to_owned());
            }
        }
        portable |= ["tequila-portable.txt", "tequila-launcher.exe", "tequila.exe"]
            .iter().all(|name| folder.join(name).is_file())
            || ["DukkanGamesPort.exe", "DukkanGamesEngine.exe"]
                .iter().all(|name| folder.join(name).is_file());
    }
    None
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

/// Resolves `path` to where it actually sits on disk: the longest existing
/// prefix canonicalized (following links/junctions, plus dangling `read_link`
/// targets when detectable), with any non-existent suffix re-attached.
fn resolved(path: &Path) -> io::Result<PathBuf> {
    resolved_depth(path, 0)
}

fn resolved_depth(path: &Path, depth: usize) -> io::Result<PathBuf> {
    const MAX_SYMLINK_HOPS: usize = 16;
    let abs = std::path::absolute(path)?;
    let mut rest = Vec::new();
    let mut existing = abs.as_path();
    loop {
        match fs::canonicalize(existing) {
            Ok(real) => {
                return Ok(rest.iter().rev().fold(real, |acc, part| acc.join(part)));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if depth < MAX_SYMLINK_HOPS
                    && let Ok(meta) = fs::symlink_metadata(existing)
                    && is_reparse_or_symlink(&meta)
                    && let Ok(target) = fs::read_link(existing)
                {
                    let base_target = if target.is_absolute() {
                        target
                    } else if let Some(parent) = existing.parent() {
                        parent.join(target)
                    } else {
                        target
                    };
                    let joined = rest.iter().rev().fold(base_target, |acc, p| acc.join(p));
                    return resolved_depth(&joined, depth + 1);
                }
                match (existing.parent(), existing.file_name()) {
                    (Some(parent), Some(name)) => {
                        rest.push(name.to_owned());
                        existing = parent;
                    }
                    _ => return Ok(abs),
                }
            }
            Err(error) => return Err(error),
        }
    }
}

/// Verifies `dir` (and `disabled\`/`removed\`, links/junctions followed) is outside
/// the game folder, then creates `dir` if missing.
pub fn ensure_writable_dir(dir: &Path) -> io::Result<()> {
    check_writable(dir)?;
    fs::create_dir_all(dir)
}

/// Refuses any write if `mods\`, `mods\disabled\`, or `mods\removed\` sits inside
/// the game folder directly or via a symlink/NTFS junction.
fn check_writable(dir: &Path) -> io::Result<()> {
    for folder in [dir.to_owned(), dir.join(DISABLED_DIR), dir.join(REMOVED_DIR)] {
        let real = resolved(&folder)?;
        if let Some(game) = game_folder_of(&folder).or_else(|| game_folder_of(&real)) {
            return Err(fail(
                ErrorKind::PermissionDenied,
                format!(
                    "{} is inside the game folder ({}), links and junctions followed, \
                     where DukkanGames Port never writes; keep the engine and its mods in a \
                     folder of their own",
                    folder.display(),
                    game.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Refuses to write through a symlink or NTFS junction/reparse point (`0x400`).
fn check_not_link(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => Err(fail(
            ErrorKind::PermissionDenied,
            format!(
                "{} is a link or junction; DukkanGames Port does not write through links",
                path.display()
            ),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModKind {
    Dll,
    Asi,
}

impl ModKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ModKind::Dll => "dll",
            ModKind::Asi => "asi",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagedOwner {
    ArabicLocalization,
}

impl ManagedOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            ManagedOwner::ArabicLocalization => "arabic_localization",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModEntry {
    /// File name, which is also how every operation refers to the mod.
    pub name: String,
    pub path: PathBuf,
    pub kind: ModKind,
    pub size: u64,
    pub enabled: bool,
    /// Load-order position, from 1, among enabled user mods (`None` for disabled or Arabic-managed rows).
    pub position: Option<usize>,
    /// External subsystem that owns this file read-only, if any.
    pub managed_by: Option<ManagedOwner>,
}

pub fn env_off() -> bool {
    std::env::var(NO_MODS_ENV).is_ok_and(|v| v.trim() == "1")
}

/// The kind of mod `path` names, by its extension.
pub fn mod_kind(path: &Path) -> Option<ModKind> {
    let ext = path.extension()?;
    if ext.eq_ignore_ascii_case("dll") {
        Some(ModKind::Dll)
    } else if ext.eq_ignore_ascii_case("asi") {
        Some(ModKind::Asi)
    } else {
        None
    }
}

/// Returns user-managed `.dll` and `.asi` files directly in `folder`, excluding
/// `arabic_data` and Arabic localization files (`ARABIC_MANAGED_FILES`), in no
/// particular order. Returns an empty `Vec` when `folder` does not exist.
pub fn mod_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(OsStr::to_str) else {
                return false;
            };
            if name.starts_with("._") || is_arabic_data_dir(name) || is_arabic_managed(name) {
                return false;
            }
            path.is_file() && mod_kind(path).is_some()
        })
        .collect())
}

/// Returns active Arabic localization DLLs directly in `dir` (`gta6_arabic_fr.dll` /
/// `gta6_arabic_subs.dll`) in deterministic order, or empty when none are active.
pub fn active_arabic_mods(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let Some(name) = path.file_name().and_then(OsStr::to_str) else {
                return false;
            };
            ARABIC_MOD_DLLS
                .iter()
                .any(|dll| dll.eq_ignore_ascii_case(name))
                && path.is_file()
        })
        .collect();
    found.sort_by_key(|path| {
        let name = file_name(path);
        ARABIC_MOD_DLLS
            .iter()
            .position(|dll| same_name(dll, &name))
            .unwrap_or(usize::MAX)
    });
    Ok(found)
}

/// The names listed in the text of a `load-order.txt`: blank lines and lines
/// starting with `#` are skipped, and of a repeated name (in any case) the
/// first counts.
pub fn parse_order(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter(|line| seen.insert(line.to_ascii_lowercase()))
        .map(str::to_owned)
        .collect()
}

fn order_text(dir: &Path) -> io::Result<String> {
    match fs::read(dir.join(ORDER_FILE)) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// The load order of `dir`; empty when there is no readable `load-order.txt`.
pub fn read_order(dir: &Path) -> Vec<String> {
    order_text(dir)
        .map(|text| parse_order(&text))
        .unwrap_or_default()
}

/// Sorts `files` into load order: those listed in `order` first, as listed,
/// then the rest by path. Listed names with no file are ignored.
pub fn apply_order(order: &[String], files: &mut [PathBuf]) {
    files.sort();
    if order.is_empty() {
        return;
    }
    // Stable, so unlisted files stay sorted by path.
    files.sort_by_key(|path| {
        let name = file_name(path);
        order
            .iter()
            .position(|listed| same_name(listed, &name))
            .unwrap_or(usize::MAX)
    });
}

/// Returns enabled user mods in `dir` ordered by `load-order.txt` then ASCII-sorted.
pub fn resolve_load_order(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut enabled = mod_files(dir)?;
    apply_order(&read_order(dir), &mut enabled);
    Ok(enabled)
}

/// Lists active Arabic localization mods (read-only pinned entries), followed by
/// enabled user mods in load order, followed by disabled user mods sorted by name.
pub fn list(dir: &Path) -> io::Result<Vec<ModEntry>> {
    let arabic = active_arabic_mods(dir)?;
    let enabled = resolve_load_order(dir)?;
    let mut disabled = mod_files(&dir.join(DISABLED_DIR))?;
    disabled.sort();

    let make_entry = |path: PathBuf,
                      enabled: bool,
                      position: Option<usize>,
                      managed_by: Option<ManagedOwner>| {
        mod_kind(&path).map(|kind| ModEntry {
            name: file_name(&path),
            kind,
            size: fs::metadata(&path).map_or(0, |m| m.len()),
            enabled,
            position,
            managed_by,
            path,
        })
    };

    Ok(arabic
        .into_iter()
        .filter_map(|path| make_entry(path, true, None, Some(ManagedOwner::ArabicLocalization)))
        .chain(
            enabled
                .into_iter()
                .enumerate()
                .filter_map(|(index, path)| make_entry(path, true, Some(index + 1), None)),
        )
        .chain(
            disabled
                .into_iter()
                .filter_map(|path| make_entry(path, false, None, None)),
        )
        .collect())
}

/// Moves a user mod between `mods\` and `mods\disabled\`. Refuses Arabic-managed
/// files with [`ErrorKind::PermissionDenied`].
pub fn set_enabled(dir: &Path, name: &str, enabled: bool) -> io::Result<()> {
    check_writable(dir)?;
    check_editable_name(name)?;
    let disabled = dir.join(DISABLED_DIR);
    let (from, to) = if enabled {
        (disabled.as_path(), dir)
    } else {
        (dir, disabled.as_path())
    };
    match (find(from, name)?, find(to, name)?) {
        (Some(_), Some(_)) => Err(fail(
            ErrorKind::AlreadyExists,
            format!("{name} is both enabled and disabled; remove it, then add the copy you want"),
        )),
        (Some(source), None) => {
            fs::create_dir_all(to)?;
            let dest = to.join(file_name(&source));
            check_not_link(&dest)?;
            fs::rename(&source, dest)
        }
        (None, Some(_)) => Ok(()),
        (None, None) => Err(not_found(name)),
    }
}

/// Enables a disabled user mod by moving it from `mods\disabled\` to `mods\`.
pub fn enable(dir: &Path, name: &str) -> io::Result<()> {
    set_enabled(dir, name, true)
}

/// Disables an enabled user mod by moving it from `mods\` to `mods\disabled\`.
pub fn disable(dir: &Path, name: &str) -> io::Result<()> {
    set_enabled(dir, name, false)
}

/// Copies a `.dll` or `.asi` file into `mods\`, enabled, using `.part` atomic
/// staging. Refuses Arabic-managed filenames with [`ErrorKind::PermissionDenied`].
/// Existing copies (enabled or disabled) require `overwrite = true` and are
/// moved non-destructively to `mods\removed\`.
pub fn add(dir: &Path, source: &Path, overwrite: bool) -> io::Result<PathBuf> {
    check_writable(dir)?;
    let name = source.file_name().and_then(OsStr::to_str).ok_or_else(|| {
        fail(
            ErrorKind::InvalidInput,
            format!("{} is not a mod file", source.display()),
        )
    })?;
    check_editable_name(name)?;
    if !source.is_file() {
        return Err(fail(
            ErrorKind::NotFound,
            format!("{} is not a file", source.display()),
        ));
    }
    let disabled = dir.join(DISABLED_DIR);
    let existing: Vec<PathBuf> = [find(dir, name)?, find(&disabled, name)?]
        .into_iter()
        .flatten()
        .collect();
    if existing
        .iter()
        .any(|installed| same_file(installed, source))
    {
        return Err(fail(
            ErrorKind::InvalidInput,
            format!("{name} is that file already; use enable or disable"),
        ));
    }
    if !existing.is_empty() && !overwrite {
        return Err(fail(
            ErrorKind::AlreadyExists,
            format!("{name} is already installed"),
        ));
    }
    fs::create_dir_all(dir)?;
    let part = dir.join(format!("{name}.part"));
    let target = dir.join(name);
    check_not_link(&part)?;
    check_not_link(&target)?;
    let copied = fs::copy(source, &part)
        .and_then(|_| {
            existing
                .iter()
                .try_for_each(|old| move_to_removed(dir, old))
        })
        .and_then(|()| fs::rename(&part, &target));
    if let Err(error) = copied {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    Ok(target)
}

/// Removes a user mod by moving all active/disabled copies to `mods\removed\`.
/// Refuses Arabic-managed filenames with [`ErrorKind::PermissionDenied`].
pub fn remove(dir: &Path, name: &str) -> io::Result<()> {
    check_writable(dir)?;
    check_editable_name(name)?;
    let found: Vec<PathBuf> = [find(dir, name)?, find(&dir.join(DISABLED_DIR), name)?]
        .into_iter()
        .flatten()
        .collect();
    if found.is_empty() {
        return Err(not_found(name));
    }
    found.iter().try_for_each(|path| move_to_removed(dir, path))?;
    remove_package_companions(dir, name);
    Ok(())
}

/// Moves an enabled user mod to `position` (1-based; clamped to the end) and
/// atomically updates `load-order.txt`. Refuses Arabic-managed filenames with
/// [`ErrorKind::PermissionDenied`].
pub fn set_position(dir: &Path, name: &str, position: usize) -> io::Result<()> {
    check_writable(dir)?;
    check_editable_name(name)?;
    if position == 0 {
        return Err(fail(ErrorKind::InvalidInput, "positions start at 1".into()));
    }
    let text = order_text(dir)?;
    let old_order: Vec<String> = parse_order(&text)
        .into_iter()
        .filter(|item| !is_arabic_managed(item))
        .collect();
    let mut files = mod_files(dir)?;
    apply_order(&old_order, &mut files);
    let mut names: Vec<String> = files.iter().map(|path| file_name(path)).collect();
    let from = names
        .iter()
        .position(|n| same_name(n, name))
        .ok_or_else(|| fail(ErrorKind::NotFound, format!("{name} is not an enabled mod")))?;
    let moved = names.remove(from);
    if moved.starts_with('#') || moved != moved.trim() {
        return Err(fail(
            ErrorKind::InvalidInput,
            format!("{moved}: a name starting with # or a space cannot be listed; rename it"),
        ));
    }
    names.insert((position - 1).min(names.len()), moved);

    let mut previous: Option<usize> = None;
    for old in old_order {
        match names.iter().position(|n| same_name(n, &old)) {
            Some(index) => previous = Some(index),
            None => {
                let index = previous.map_or(0, |i| i + 1);
                names.insert(index, old);
                previous = Some(index);
            }
        }
    }

    let mut lines: Vec<&str> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('#'))
        .collect();
    if lines.is_empty() {
        lines.push(ORDER_HEADER);
    }
    lines.extend(names.iter().map(String::as_str));

    let order_path = dir.join(ORDER_FILE);
    let part = dir.join(format!("{ORDER_FILE}.part"));
    check_not_link(&order_path)?;
    check_not_link(&part)?;
    if let Err(error) = fs::write(&part, lines.join("\r\n") + "\r\n")
        .and_then(|()| fs::rename(&part, &order_path))
    {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    Ok(())
}

/// Alias for [`set_position`].
pub fn set_order(dir: &Path, name: &str, position: usize) -> io::Result<()> {
    set_position(dir, name, position)
}

/// Turns all third-party user mods off or back on via `mods\all-off.txt`.
/// Does not affect active Arabic localization.
pub fn set_all_off(dir: &Path, off: bool) -> io::Result<()> {
    check_writable(dir)?;
    let marker = dir.join(OFF_MARKER);
    check_not_link(&marker)?;
    if off {
        fs::create_dir_all(dir)?;
        let part = dir.join(format!("{OFF_MARKER}.part"));
        check_not_link(&part)?;
        if let Err(error) =
            fs::write(&part, OFF_TEXT).and_then(|()| fs::rename(&part, &marker))
        {
            let _ = fs::remove_file(&part);
            return Err(error);
        }
        Ok(())
    } else {
        match fs::remove_file(marker) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

pub fn is_all_off(dir: &Path) -> bool {
    dir.join(OFF_MARKER).exists()
}

fn fail(kind: ErrorKind, message: String) -> io::Error {
    io::Error::new(kind, message)
}

fn not_found(name: &str) -> io::Error {
    fail(ErrorKind::NotFound, format!("there is no mod named {name}"))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn same_name(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Validates a normalized relative path inside a `.zip` mod package against Zip-Slip,
/// Windows reserved device names, Arabic localization files, and mod-manager directories.
pub fn validate_archive_rel_path(rel: &str) -> io::Result<PathBuf> {
    if rel.is_empty() || rel.contains('\0') || rel.starts_with(['/', '\\']) {
        return Err(fail(ErrorKind::InvalidInput, format!("unsafe archive entry: {rel}")));
    }
    let mut out = PathBuf::new();
    for (idx, part) in rel.split(['/', '\\']).enumerate() {
        if part.is_empty() || part == "." || part == ".." || part.contains(':') {
            return Err(fail(
                ErrorKind::InvalidInput,
                format!("unsafe archive path component: {rel}"),
            ));
        }
        if part.ends_with([' ', '.'])
            || part
                .chars()
                .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
            || windows_reserved(part)
        {
            return Err(fail(
                ErrorKind::InvalidInput,
                format!("invalid Windows name in archive: {rel}"),
            ));
        }
        if idx == 0 {
            let reserved_top = is_arabic_data_dir(part)
                || is_arabic_managed(part)
                || part.eq_ignore_ascii_case(DISABLED_DIR)
                || part.eq_ignore_ascii_case(REMOVED_DIR)
                || part.eq_ignore_ascii_case(MANIFESTS_DIR)
                || part.eq_ignore_ascii_case(ORDER_FILE)
                || part.eq_ignore_ascii_case(OFF_MARKER);
            if reserved_top {
                return Err(fail(
                    ErrorKind::PermissionDenied,
                    format!("{part} is reserved and cannot be overwritten by a mod archive"),
                ));
            }
        }
        out.push(part);
    }
    Ok(out)
}

fn remove_package_companions(dir: &Path, mod_name: &str) {
    let manifest = dir
        .join(MANIFESTS_DIR)
        .join(format!("{}.txt", mod_name.to_ascii_lowercase()));
    let Ok(raw) = fs::read_to_string(&manifest) else {
        return;
    };
    let mut parents = Vec::new();
    for rel in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Ok(clean) = validate_archive_rel_path(rel) {
            let target = dir.join(&clean);
            if target.is_file() && check_not_link(&target).is_ok() && move_to_removed(dir, &target).is_ok()
                && let Some(parent) = target.parent()
            {
                parents.push(parent.to_path_buf());
            }
        }
    }
    for start in parents {
        let mut cur = Some(start.as_path());
        while let Some(parent) = cur {
            if parent == dir || !parent.starts_with(dir) {
                break;
            }
            if check_not_link(parent).is_err() || fs::remove_dir(parent).is_err() {
                break;
            }
            cur = parent.parent();
        }
    }
    let _ = fs::remove_file(&manifest);
}

/// Validates that `name` is a bare `.dll`/`.asi` filename, not a Windows DOS
/// reserved device name, and not reserved for Arabic localization.
fn check_editable_name(name: &str) -> io::Result<()> {
    let path = Path::new(name);
    let has_bad_chars = name.chars().any(|c| {
        c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
    });
    let bare = !has_bad_chars && path.file_name() == Some(OsStr::new(name));
    if !bare || windows_reserved(name) {
        return Err(fail(
            ErrorKind::InvalidInput,
            format!("{name} is not a mod file name (a .dll or .asi file, without folders)"),
        ));
    }
    if is_arabic_managed(name) {
        return Err(fail(
            ErrorKind::PermissionDenied,
            format!(
                "{name} is managed by Arabic localization and cannot be modified by the mod manager"
            ),
        ));
    }
    if mod_kind(path).is_some() {
        Ok(())
    } else {
        Err(fail(
            ErrorKind::InvalidInput,
            format!("{name} is not a mod file name (a .dll or .asi file, without folders)"),
        ))
    }
}

#[cfg(test)]
fn check_name(name: &str) -> io::Result<()> {
    check_editable_name(name)
}

/// A name Windows does not treat as an ordinary file name: a device (`CON`,
/// `NUL`, `COM1`, `LPT²` and so on, in any case, whatever follows the first
/// dot) or one ending in a dot or a space.
fn windows_reserved(name: &str) -> bool {
    if name.ends_with(['.', ' ']) {
        return true;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|digit| {
            let mut chars = digit.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
            )
        })
    };
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
}

/// The mod file of `folder` called `name`, in any case.
fn find(folder: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    Ok(mod_files(folder)?
        .into_iter()
        .find(|path| same_name(&file_name(path), name)))
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Moves `file` into `removed\`, numbering it rather than replacing an earlier
/// removal.
fn move_to_removed(dir: &Path, file: &Path) -> io::Result<()> {
    let removed = dir.join(REMOVED_DIR);
    fs::create_dir_all(&removed)?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file.extension().unwrap_or_default().to_string_lossy();
    let mut target = removed.join(file_name(file));
    let mut number = 2;
    while target.symlink_metadata().is_ok() {
        target = removed.join(format!("{stem} ({number}).{ext}"));
        number += 1;
    }
    check_not_link(&target)?;
    fs::rename(file, target)
}

#[cfg(test)]
mod tests;

pub mod compat;
pub mod catalog;
