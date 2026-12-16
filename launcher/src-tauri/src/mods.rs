//! Tauri commands for the Launcher's Mods tab, backed by `larp-modman`.
//!
//! Operates on `<engine_dir>\mods\` beside `DukkanGamesEngine.exe`. Active
//! Arabic localization DLLs (`gta6_arabic_fr.dll`, `gta6_arabic_subs.dll`) are
//! exposed read-only with `managedBy: "arabic_localization"` and every
//! mutating operation refuses them with `PermissionDenied`.

use std::{
    io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::{config::Config, process};

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModList {
    pub dir: PathBuf,
    pub all_off: bool,
    /// `LARP_NO_MODS=1` is set in the environment and disables 100% of mods.
    pub env_off: bool,
    /// Present if the mods folder sits inside the game install directory (read-only mode).
    pub game_folder: Option<PathBuf>,
    pub mods: Vec<ModRow>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRow {
    pub name: String,
    pub path: PathBuf,
    pub kind: &'static str,
    pub size: u64,
    pub enabled: bool,
    pub position: Option<usize>,
    pub managed_by: Option<&'static str>,
}

fn mods_dir(config: &Config) -> Result<PathBuf> {
    Ok(process::runtime_dir(&config.paths.larp_exe)?.join("mods"))
}

fn snapshot(dir: PathBuf) -> Result<ModList> {
    let mods = larp_modman::list(&dir)
        .with_context(|| format!("Reading {}", dir.display()))?
        .into_iter()
        .map(|entry| ModRow {
            kind: entry.kind.as_str(),
            name: entry.name,
            path: entry.path,
            size: entry.size,
            enabled: entry.enabled,
            position: entry.position,
            managed_by: entry.managed_by.map(larp_modman::ManagedOwner::as_str),
        })
        .collect();
    Ok(ModList {
        all_off: larp_modman::is_all_off(&dir),
        env_off: larp_modman::env_off(),
        game_folder: larp_modman::game_folder_of(&dir),
        mods,
        dir,
    })
}

fn change(config: &Config, operation: impl FnOnce(&Path) -> io::Result<()>) -> Result<ModList> {
    let dir = mods_dir(config)?;
    operation(&dir)?;
    snapshot(dir)
}

fn folder_to_open(config: &Config) -> Result<PathBuf> {
    let dir = mods_dir(config)?;
    if !dir.is_dir() {
        larp_modman::ensure_writable_dir(&dir).context("Creating the mods folder")?;
    }
    Ok(dir)
}

#[tauri::command]
pub fn mods_list(config: Config) -> Reply<ModList> {
    reply(mods_dir(&config).and_then(snapshot))
}

#[tauri::command]
pub fn mods_set_all_off(config: Config, off: bool) -> Reply<ModList> {
    reply(change(&config, |dir| larp_modman::set_all_off(dir, off)))
}

#[tauri::command]
pub fn mods_enable(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| larp_modman::enable(dir, &name)))
}

#[tauri::command]
pub fn mods_disable(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| larp_modman::disable(dir, &name)))
}

#[tauri::command]
pub fn mods_remove(config: Config, name: String) -> Reply<ModList> {
    reply(change(&config, |dir| larp_modman::remove(dir, &name)))
}

#[tauri::command]
pub fn mods_add(config: Config, source: PathBuf, overwrite: bool) -> Reply<ModList> {
    reply(change(&config, |dir| {
        if source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
        {
            add_zip_package(dir, &source, overwrite)
        } else {
            larp_modman::add(dir, &source, overwrite).map(drop)
        }
    }))
}

fn add_zip_package(dir: &Path, archive_path: &Path, overwrite: bool) -> std::io::Result<()> {
    use std::io::{self, Read};
    const MAX_ENTRIES: usize = 4096;
    const MAX_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;

    larp_modman::ensure_writable_dir(dir)?;
    let file = std::fs::File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid ZIP archive: {e}")))?;
    if archive.len() > MAX_ENTRIES {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive contains too many files"));
    }

    let mut raw_files: Vec<(usize, String)> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        if entry.is_symlink() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Symlinks inside mod archives are not allowed"));
        }
        let norm = entry.name().replace('\\', "/");
        if entry.is_dir() || norm.ends_with('/') {
            continue;
        }
        if norm.split('/').any(|p| p == "..") {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("Path traversal in archive: {norm}")));
        }
        raw_files.push((i, norm));
    }

    let has_mods_prefix = raw_files.iter().any(|(_, name)| {
        name.split_once('/')
            .is_some_and(|(first, rest)| {
                first.eq_ignore_ascii_case("mods")
                    && !rest.contains('/')
                    && larp_modman::mod_kind(Path::new(rest)).is_some()
            })
    });

    let single_wrapper: Option<String> = if !has_mods_prefix && !raw_files.is_empty() {
        raw_files[0]
            .1
            .split_once('/')
            .map(|(a, _)| a.to_owned())
            .filter(|wrap| {
                raw_files
                    .iter()
                    .all(|(_, n)| n.split_once('/').is_some_and(|(a, _)| a.eq_ignore_ascii_case(wrap)))
            })
    } else {
        None
    };

    let mut planned: Vec<(usize, PathBuf, String)> = Vec::new();
    let mut seen_rel = std::collections::HashSet::new();
    for (idx, norm) in raw_files {
        let stripped = if has_mods_prefix {
            let Some((first, rest)) = norm.split_once('/') else {
                continue;
            };
            if !first.eq_ignore_ascii_case("mods") || rest.is_empty() {
                continue;
            }
            rest
        } else if single_wrapper.is_some() {
            let Some((_, rest)) = norm.split_once('/') else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            rest
        } else {
            norm.as_str()
        };
        if stripped.rsplit('/').next().is_some_and(|f| f.starts_with("._")) {
            continue;
        }
        let clean_rel = larp_modman::validate_archive_rel_path(stripped)?;
        if !seen_rel.insert(clean_rel.to_string_lossy().to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Duplicate archive entry: {stripped}"),
            ));
        }
        planned.push((idx, clean_rel, stripped.to_owned()));
    }

    let top_mods: Vec<String> = planned
        .iter()
        .filter_map(|(_, rel, _)| {
            (rel.components().count() == 1 && larp_modman::mod_kind(rel).is_some())
                .then(|| rel.to_string_lossy().into_owned())
        })
        .collect();
    if top_mods.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ZIP archive does not contain any .dll or .asi mod file",
        ));
    }

    if !overwrite {
        let existing = larp_modman::list(dir)?;
        if let Some(conflict) = top_mods.iter().find(|cand| {
            existing
                .iter()
                .any(|m| m.managed_by.is_none() && m.name.eq_ignore_ascii_case(cand))
        }) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{conflict} is already installed"),
            ));
        }
    }

    let stage = tempfile::Builder::new().prefix(".zip-stage-").tempdir_in(dir)?;
    let mut total_written = 0u64;
    for (idx, rel, _) in &planned {
        let mut entry = archive
            .by_index(*idx)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let staged_file = stage.path().join(rel);
        if let Some(parent) = staged_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&staged_file)?;
        let copied = io::copy(&mut entry.by_ref().take(MAX_ENTRY_BYTES + 1), &mut out)?;
        if copied > MAX_ENTRY_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive entry exceeds size limit"));
        }
        total_written = total_written.saturating_add(copied);
        if total_written > MAX_TOTAL_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Archive unpacked size exceeds limit"));
        }
    }

    for mod_name in &top_mods {
        let _ = larp_modman::remove(dir, mod_name);
    }
    let mut companions = Vec::new();
    for (_, rel, norm_rel) in &planned {
        let dest = dir.join(rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if dest.is_file() {
            std::fs::remove_file(&dest)?;
        }
        std::fs::rename(stage.path().join(rel), &dest)?;
        if rel.components().count() > 1 || larp_modman::mod_kind(rel).is_none() {
            companions.push(norm_rel.clone());
        }
    }
    if top_mods.len() == 1 && !companions.is_empty() {
        let manifests = dir.join(larp_modman::MANIFESTS_DIR);
        std::fs::create_dir_all(&manifests)?;
        let manifest_path = manifests.join(format!("{}.txt", top_mods[0].to_ascii_lowercase()));
        std::fs::write(manifest_path, companions.join("\r\n") + "\r\n")?;
    }
    Ok(())
}

#[tauri::command]
pub fn mods_set_order(config: Config, name: String, position: usize) -> Reply<ModList> {
    reply(change(&config, |dir| {
        larp_modman::set_order(dir, &name, position)
    }))
}

#[tauri::command]
pub fn mods_open_folder(config: Config) -> Reply<()> {
    reply((|| {
        let dir = folder_to_open(&config)?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(dir)
            .spawn()
            .context("Opening the mods folder")?;
        Ok(())
    })())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn setup(root: &Path) -> (Config, PathBuf) {
        let mut config = Config::default();
        config.paths.larp_exe = root.join("DukkanGamesEngine.exe");
        fs::write(&config.paths.larp_exe, b"exe").unwrap();
        let source = root.join("One.dll");
        fs::write(&source, b"mod").unwrap();
        (config, source)
    }

    fn names(list: &ModList) -> Vec<(&str, Option<usize>, Option<&str>)> {
        list.mods
            .iter()
            .map(|row| (row.name.as_str(), row.position, row.managed_by))
            .collect()
    }

    #[test]
    fn commands_manage_user_mods_and_protect_arabic_boundary() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        let dir = root.path().join("mods");

        let empty = mods_list(config.clone()).unwrap();
        assert_eq!(empty.dir, dir);
        assert!(empty.mods.is_empty());
        assert!(!dir.exists(), "listing must not create the folder");

        mods_add(config.clone(), source.clone(), false).unwrap();
        assert!(mods_add(config.clone(), source.clone(), false).is_err());
        mods_add(config.clone(), source, true).unwrap();

        let second = root.path().join("two.asi");
        fs::write(&second, b"mod").unwrap();
        mods_add(config.clone(), second, false).unwrap();

        let moved = mods_set_order(config.clone(), "two.asi".into(), 1).unwrap();
        assert_eq!(
            names(&moved),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        let disabled = mods_disable(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&disabled),
            [
                ("One.dll", Some(1), None),
                ("two.asi", None, None),
            ]
        );

        let reenabled = mods_enable(config.clone(), "two.asi".into()).unwrap();
        assert_eq!(
            names(&reenabled),
            [
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );

        assert!(mods_set_all_off(config.clone(), true).unwrap().all_off);
        assert!(!mods_set_all_off(config.clone(), false).unwrap().all_off);

        // Seed Arabic localization files; they appear pinned read-only and refuse mutation.
        fs::create_dir_all(dir.join("arabic_data")).unwrap();
        fs::write(dir.join("arabic_data").join("ar_strings_packed.bin"), b"ar").unwrap();
        fs::write(dir.join("gta6_arabic_fr.dll"), b"arabic").unwrap();
        fs::write(dir.join("gta6_arabic_fr.ini"), b"[arabic]\n").unwrap();

        let listed = mods_list(config.clone()).unwrap();
        assert_eq!(
            names(&listed),
            [
                ("gta6_arabic_fr.dll", None, Some("arabic_localization")),
                ("two.asi", Some(1), None),
                ("One.dll", Some(2), None),
            ]
        );
        assert!(mods_disable(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_enable(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_remove(config.clone(), "gta6_arabic_fr.dll".into()).is_err());
        assert!(mods_set_order(config.clone(), "gta6_arabic_fr.dll".into(), 1).is_err());
        let spoof = root.path().join("gta6_arabic_fr.dll");
        fs::write(&spoof, b"spoof").unwrap();
        assert!(mods_add(config.clone(), spoof, true).is_err());
        assert_eq!(fs::read(dir.join("gta6_arabic_fr.dll")).unwrap(), b"arabic");

        let left = mods_remove(config.clone(), "One.dll".into()).unwrap();
        assert_eq!(
            names(&left),
            [
                ("gta6_arabic_fr.dll", None, Some("arabic_localization")),
                ("two.asi", Some(1), None),
            ]
        );
        assert!(dir.join("removed").join("One.dll").is_file());

        assert!(mods_remove(config, r"..\DukkanGamesEngine.exe".into()).is_err());
        assert!(root.path().join("DukkanGamesEngine.exe").is_file());
    }

    #[test]
    fn nothing_works_until_engine_exe_is_chosen() {
        let config = Config::default();
        assert!(mods_list(config.clone()).is_err());
        assert!(mods_set_all_off(config.clone(), true).is_err());
        assert!(folder_to_open(&config).is_err());
    }

    #[test]
    fn nothing_is_written_when_engine_sits_in_game_folder() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        fs::write(root.path().join(larp_modman::GAME_EXE), b"game").unwrap();

        assert!(mods_list(config.clone()).unwrap().game_folder.is_some());
        assert!(mods_add(config.clone(), source, false).is_err());
        assert!(mods_set_all_off(config.clone(), true).is_err());
        assert!(folder_to_open(&config).is_err());
        assert!(!root.path().join("mods").exists());
    }

    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        use std::io::Write;
        let file = fs::File::create(path).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in entries {
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn adds_pandamart_style_zip_stripping_mods_prefix_and_ignoring_root_docs() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let zip_path = root.path().join("PandaMart-v6.zip");
        write_test_zip(
            &zip_path,
            &[
                ("README.txt", b"docs"),
                ("LICENSE-GPL-3.0.txt", b"gpl"),
                ("source.zip", b"src"),
                ("mods/phonemod-v6.dll", b"dll-bytes"),
                ("mods/pandamart.ini", b"[pm]\nkey=value\n"),
                ("mods/catalog/buildings/a.png", b"png-data"),
            ],
        );

        let listed = mods_add(config.clone(), zip_path.clone(), false).unwrap();
        assert_eq!(listed.mods.len(), 1);
        assert_eq!(listed.mods[0].name, "phonemod-v6.dll");

        let mods_dir = root.path().join("mods");
        assert!(mods_dir.join("phonemod-v6.dll").is_file());
        assert!(mods_dir.join("pandamart.ini").is_file());
        assert!(mods_dir.join("catalog").join("buildings").join("a.png").is_file());
        assert!(!mods_dir.join("README.txt").exists());
        assert!(!mods_dir.join("source.zip").exists());

        // Overwrite protection rejects duplicate install cleanly.
        let err = mods_add(config.clone(), zip_path.clone(), false).unwrap_err();
        assert!(err.contains("already installed"), "{err}");

        // Disabling preserves companion assets; removing cleans them up safely.
        mods_disable(config.clone(), "phonemod-v6.dll".into()).unwrap();
        assert!(mods_dir.join("pandamart.ini").is_file());
        mods_enable(config.clone(), "phonemod-v6.dll".into()).unwrap();
        mods_remove(config, "phonemod-v6.dll".into()).unwrap();
        assert!(!mods_dir.join("phonemod-v6.dll").exists());
        assert!(!mods_dir.join("pandamart.ini").exists());
        assert!(!mods_dir.join("catalog").join("buildings").join("a.png").exists());
        assert!(mods_dir.join("removed").join("phonemod-v6.dll").is_file());
        assert!(mods_dir.join("removed").join("pandamart.ini").is_file());
        assert!(mods_dir.join("removed").join("a.png").is_file());
    }

    #[test]
    fn zip_slip_and_missing_binary_archives_are_rejected_atomically() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let bad_zip = root.path().join("evil.zip");
        write_test_zip(&bad_zip, &[("../outside.dll", b"evil")]);
        assert!(mods_add(config.clone(), bad_zip, false).is_err());
        assert!(!root.path().join("outside.dll").exists());

        let no_bin = root.path().join("docs-only.zip");
        write_test_zip(&no_bin, &[("README.txt", b"only-docs")]);
        assert!(mods_add(config.clone(), no_bin, false).is_err());

        let dup_zip = root.path().join("dup.zip");
        write_test_zip(&dup_zip, &[("mods/a.dll", b"one"), ("mods/A.dll", b"two")]);
        assert!(mods_add(config, dup_zip, false).is_err());
    }
}
