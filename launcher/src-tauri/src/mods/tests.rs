    use std::{fs, sync::MutexGuard};

    use super::pe::sample;
    use super::*;

    /// `CHANGES` refuses concurrent mutations, so tests that invoke `exclusive`
    /// (`mods_install`, `mods_remove`, `mods_undo_remove`) take turns.
    fn turn() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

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

    fn row<'a>(list: &'a ModList, name: &str) -> &'a ModRow {
        list.mods.iter().find(|row| row.name == name).unwrap()
    }

    fn seed_vise_host_preset(root: &Path) -> PathBuf {
        let comp = root
            .join("presets")
            .join("standard-mods")
            .join("companions")
            .join("vise-host");
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(comp.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(comp.join("vise_core.dll"), b"vc").unwrap();
        fs::write(comp.join("vise-bundle.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("profiles").join("natives.1.0.2.1.json"), b"{}").unwrap();
        fs::write(comp.join("vise.ini"), b"[vise]\nplugins_dir = .\n").unwrap();
        comp
    }

    #[test]
    fn commands_manage_user_mods_and_protect_arabic_boundary() {
        let _turn = turn();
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
        let _turn = turn();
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

    #[test]
    fn mods_dir_prefers_custom_config_path() {
        let root = tempfile::tempdir().unwrap();
        let (mut config, _) = setup(root.path());
        let custom = root.path().join("custom-mods");
        config.paths.mods_dir = custom.clone();
        assert_eq!(mods_dir(&config).unwrap(), custom);
    }

    #[test]
    fn zip_rejects_companion_collision_when_not_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("shared.ini"), b"existing").unwrap();

        let zip_path = root.path().join("pkg.zip");
        write_test_zip(
            &zip_path,
            &[("mods/newmod.dll", b"dll"), ("mods/shared.ini", b"new")],
        );
        let err = mods_add(config, zip_path, false).unwrap_err();
        assert!(err.contains("already installed"), "{err}");
        assert_eq!(fs::read(dir.join("shared.ini")).unwrap(), b"existing");
        assert!(!dir.join("newmod.dll").exists());
    }

    #[test]
    fn multi_dll_zip_emits_companion_manifest() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        let zip_path = root.path().join("multi.zip");
        write_test_zip(
            &zip_path,
            &[
                ("mods/first.dll", b"dll1"),
                ("mods/second.asi", b"asi2"),
                ("mods/cfg/settings.ini", b"cfg"),
            ],
        );
        let listed = mods_add(config, zip_path, false).unwrap();
        assert_eq!(listed.mods.len(), 2);
        let manifest = dir.join(larp_modman::MANIFESTS_DIR).join("first.dll.txt");
        assert!(manifest.is_file());
        let text = fs::read_to_string(&manifest).unwrap();
        assert!(text.contains("cfg/settings.ini"), "{text}");
    }

    #[test]
    fn enable_many_enables_host_and_plugin_and_ignores_already_enabled() {
        let root = tempfile::tempdir().unwrap();
        let (config, source) = setup(root.path());
        let plugin = root.path().join("plugin.asi");
        fs::write(&plugin, b"asi").unwrap();
        mods_add(config.clone(), source, false).unwrap();
        mods_add(config.clone(), plugin, false).unwrap();
        mods_disable(config.clone(), "One.dll".into()).unwrap();
        mods_disable(config.clone(), "plugin.asi".into()).unwrap();

        let enabled = mods_enable_many(
            config.clone(),
            vec!["One.dll".into(), "plugin.asi".into()],
        )
        .unwrap();
        assert!(enabled.mods.iter().all(|m| m.enabled));

        let idempotent = mods_enable_many(
            config,
            vec!["One.dll".into(), "plugin.asi".into()],
        )
        .unwrap();
        assert!(idempotent.mods.iter().all(|m| m.enabled));
    }

    #[test]
    fn vise_host_companions_follow_enable_disable_and_preserve_user_ini() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled_dir).unwrap();
        fs::write(disabled_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        seed_vise_host_preset(root.path());

        let enabled = mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert!(enabled.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("vise-bundle.json").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(mods_dir.join("vise.ini").is_file());

        // User edits to vise.ini survive disable + re-enable; runtime files and empty profiles dir are stashed.
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\ncustom = 1\n").unwrap();
        let disabled = mods_disable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert_eq!(disabled.mods.len(), 1);
        assert!(!disabled.mods[0].enabled);
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("vise-bundle.json").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        mods_enable_many(config.clone(), vec!["xinput1_4.dll".into()]).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("vise-bundle.json").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("custom = 1"));

        // disable_many disables dependent plugins and stashes host runtime files idempotently.
        fs::write(mods_dir.join("vise-menu.asi"), b"menu").unwrap();
        let after_many = mods_disable_many(
            config.clone(),
            vec!["vise-menu.asi".into(), "xinput1_4.dll".into()],
        )
        .unwrap();
        assert!(after_many.mods.iter().all(|m| !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise-bundle.json").exists());
        assert!(!mods_dir.join("profiles").exists());
        let idempotent = mods_disable_many(
            config.clone(),
            vec!["vise-menu.asi".into(), "xinput1_4.dll".into()],
        )
        .unwrap();
        assert!(idempotent.mods.iter().all(|m| !m.enabled));

        mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert!(mods_remove(config.clone(), "xinput1_4.dll".into()).is_err());
        assert!(mods_dir.join("ViceHook.dll").is_file());
        mods_disable(config, "xinput1_4.dll".into()).unwrap();
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("vise-bundle.json").exists());
        assert!(!mods_dir.join("profiles").exists());
    }

    #[test]
    fn restore_standard_mod_verifies_and_seeds_companions_preserving_user_ini() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let standard = root.path().join("presets").join("standard-mods");
        let comp = standard.join("companions").join("vise-host");
        fs::create_dir_all(comp.join("profiles")).unwrap();
        fs::write(standard.join("xinput1_4.dll"), b"proxy").unwrap();
        // Missing runtime companions must fail cleanly without leaving primary payload.
        let err = mods_restore_standard_mod(config.clone(), "xinput1_4.dll".into()).unwrap_err();
        assert!(err.contains("ViceHook.dll"), "{err}");
        assert!(!mods_dir.join(larp_modman::DISABLED_DIR).join("xinput1_4.dll").exists());

        seed_vise_host_preset(root.path());
        fs::write(comp.join("vise.ini"), b"[vise]\ndefault = 1\n").unwrap();

        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nuser = 1\n").unwrap();

        let restored = mods_restore_standard_mod(config, "xinput1_4.dll".into()).unwrap();
        assert!(restored.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        let stash = mods_dir
            .join(larp_modman::DISABLED_DIR)
            .join(COMPANIONS_STASH_DIR)
            .join("vise-host");
        assert!(stash.join("ViceHook.dll").is_file());
        assert!(stash.join("vise_core.dll").is_file());
        assert!(stash.join("vise-bundle.json").is_file());
        assert!(stash.join("profiles").join("1.0.2.1.json").is_file());
        assert!(stash.join("profiles").join("natives.1.0.2.1.json").is_file());
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("user = 1"));
    }

    #[test]
    fn enable_many_rolls_back_on_error() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        seed_vise_host_preset(root.path());

        let err = mods_enable_many(
            config.clone(),
            vec!["xinput1_4.dll".into(), "missing-mod.asi".into()],
        )
        .unwrap_err();
        assert!(err.contains("missing-mod.asi"), "{err}");

        let list = mods_list(config).unwrap();
        assert!(list.mods.iter().all(|m| !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("vise-bundle.json").exists());
        assert!(!mods_dir.join("profiles").exists());
    }

    #[test]
    fn set_all_off_stashes_and_restores_companions() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        let comp = seed_vise_host_preset(root.path());
        fs::write(comp.join("vise.ini"), b"[vise]\nkeep = 1\n").unwrap();
        fs::write(disabled.join("vise-menu.asi"), b"menu").unwrap();

        mods_enable_many(
            config.clone(),
            vec!["xinput1_4.dll".into(), "vise-menu.asi".into()],
        )
        .unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise-bundle.json").is_file());

        let off = mods_set_all_off(config.clone(), true).unwrap();
        assert!(off.all_off);
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());
        assert!(!mods_dir.join("vise-bundle.json").exists());
        assert!(!mods_dir.join("profiles").exists());
        assert!(mods_dir.join("vise.ini").is_file());

        let on = mods_set_all_off(config, false).unwrap();
        assert!(!on.all_off);
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("vise-bundle.json").is_file());
        assert!(mods_dir.join("profiles").join("1.0.2.1.json").is_file());
        assert!(mods_dir.join("profiles").join("natives.1.0.2.1.json").is_file());
    }

    #[test]
    fn zip_overwrite_replaces_existing_mod_atomically_via_backup() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let v1 = root.path().join("mod-v1.zip");
        write_test_zip(
            &v1,
            &[("mods/pkg.dll", b"v1"), ("mods/pkg.ini", b"v1-ini")],
        );
        mods_add(config.clone(), v1, false).unwrap();
        assert_eq!(fs::read(mods_dir.join("pkg.dll")).unwrap(), b"v1");

        let v2 = root.path().join("mod-v2.zip");
        write_test_zip(
            &v2,
            &[("mods/pkg.dll", b"v2"), ("mods/pkg.ini", b"v2-ini")],
        );
        mods_add(config, v2, true).unwrap();
        assert_eq!(fs::read(mods_dir.join("pkg.dll")).unwrap(), b"v2");
        assert_eq!(fs::read(mods_dir.join("pkg.ini")).unwrap(), b"v2-ini");
        let leftovers = fs::read_dir(&mods_dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().starts_with(".zip-backup-"));
        assert!(!leftovers);
    }

    #[test]
    fn remove_with_dependents_rolls_back_when_host_remove_fails() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"menu").unwrap();
        fs::write(mods_dir.join("gta6_arabic_fr.dll"), b"arabic").unwrap();

        let err = mods_remove_with_dependents(
            config.clone(),
            "gta6_arabic_fr.dll".into(),
            vec!["vise-menu.asi".into()],
        )
        .unwrap_err();
        assert!(!err.is_empty());

        let list = mods_list(config).unwrap();
        assert!(list.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
    }

    #[test]
    fn exclusive_mod_menus_disable_peers_across_enable_many_all_on_and_add() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        fs::write(disabled.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();

        let after_vise = mods_enable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_vise.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let after_mango = mods_enable(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));

        // enable_many keeps only the last exclusive menu in the list.
        let after_many = mods_enable_many(
            config.clone(),
            vec!["MangoMenu.asi".into(), "vise-menu.asi".into()],
        )
        .unwrap();
        assert!(after_many.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_many.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        // set_all_off(false) enforces mutual exclusion if both exist enabled on disk.
        fs::write(mods_dir.join("MangoMenu.asi"), b"mango").unwrap();
        let _ = fs::remove_file(disabled.join("MangoMenu.asi"));
        larp_modman::set_all_off(&mods_dir, true).unwrap();
        let after_all_on = mods_set_all_off(config.clone(), false).unwrap();
        let enabled_menus: Vec<&str> = after_all_on
            .mods
            .iter()
            .filter(|m| m.enabled && is_exclusive_mod_menu(&m.name))
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(enabled_menus.len(), 1);

        // mods_add of an exclusive menu disables the peer menu (both single file and .zip).
        let active_menu = enabled_menus[0].to_owned();
        let other_menu = if active_menu.eq_ignore_ascii_case("MangoMenu.asi") {
            "vise-menu.asi"
        } else {
            "MangoMenu.asi"
        };
        let add_src = root.path().join(other_menu);
        fs::write(&add_src, b"new-menu").unwrap();
        let after_add = mods_add(config.clone(), add_src, true).unwrap();
        assert!(after_add.mods.iter().any(|m| m.name == other_menu && m.enabled));
        assert!(after_add.mods.iter().any(|m| m.name == active_menu && !m.enabled));

        let zip_path = root.path().join("menu-zip.zip");
        write_test_zip(&zip_path, &[(&format!("mods/{active_menu}"), b"zip-menu")]);
        let after_zip = mods_add(config, zip_path, true).unwrap();
        assert!(after_zip.mods.iter().any(|m| m.name == active_menu && m.enabled));
        assert!(after_zip.mods.iter().any(|m| m.name == other_menu && !m.enabled));
    }

    #[test]
    fn vise_host_auto_enables_with_menus_and_auto_disables_when_no_asi_remains() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        seed_vise_host_preset(root.path());
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(disabled.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();
        fs::write(disabled.join("custom.asi"), b"custom").unwrap();

        // 1. Enabling vise-menu.asi auto-enables xinput1_4.dll and its companions.
        let after_vise = mods_enable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_vise.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());

        // 2. Switching to MangoMenu.asi keeps xinput1_4.dll + companions ON.
        let after_mango = mods_enable(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());

        // 3. Disabling MangoMenu.asi when no .asi remains auto-disables xinput1_4.dll + stashes companions.
        let after_disable = mods_disable(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_disable.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        assert!(after_disable.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(!mods_dir.join("vise_core.dll").exists());

        // 4. Adding an exclusive menu via mods_add auto-enables xinput1_4.dll, and if a custom .asi
        //    is also enabled, removing the menu keeps xinput1_4.dll ON until custom.asi is also disabled.
        let menu_src = root.path().join("vise-menu.asi");
        fs::write(&menu_src, b"vise-new").unwrap();
        let after_add = mods_add(config.clone(), menu_src, true).unwrap();
        assert!(after_add.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_add.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));

        mods_enable(config.clone(), "custom.asi".into()).unwrap();
        assert!(mods_remove(config.clone(), "vise-menu.asi".into()).is_err());
        let after_disable_menu = mods_disable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_disable_menu.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_disable_menu.mods.iter().any(|m| m.name == "custom.asi" && m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());

        let after_disable_custom = mods_disable(config.clone(), "custom.asi".into()).unwrap();
        assert!(after_disable_custom.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());

        // 5. set_all_off(false) when xinput1_4.dll was manually left enabled without any .asi auto-disables it.
        mods_enable(config.clone(), "xinput1_4.dll".into()).unwrap();
        assert!(mods_dir.join("ViceHook.dll").is_file());
        larp_modman::set_all_off(&mods_dir, true).unwrap();
        let after_all_on_idle = mods_set_all_off(config, false).unwrap();
        assert!(after_all_on_idle.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
    }

    #[test]
    fn standard_mods_cannot_be_removed_and_missing_host_auto_restores() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        let presets = root.path().join("presets").join("standard-mods");
        fs::create_dir_all(&presets).unwrap();
        fs::write(presets.join("xinput1_4.dll"), b"proxy").unwrap();
        seed_vise_host_preset(root.path());
        fs::write(disabled.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();

        for name in ["xinput1_4.dll", "vise-menu.asi", "MangoMenu.asi", "VISE-MENU.ASI"] {
            assert!(
                mods_remove(config.clone(), name.into()).is_err(),
                "expected {name} removal to be rejected"
            );
            assert!(
                mods_remove_with_dependents(config.clone(), name.into(), vec![]).is_err(),
                "expected {name} removal with dependents to be rejected"
            );
        }

        // Enabling a mod menu with xinput1_4.dll missing from mods/ silently restores & enables it.
        assert!(!mods_dir.join("xinput1_4.dll").exists());
        let enabled = mods_enable(config, "vise-menu.asi".into()).unwrap();
        assert!(enabled.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(enabled.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
    }

    #[test]
    fn staged_presets_match_standard_companions_and_dual_menu_defaults() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let presets = repo_root.join("presets").join("standard-mods");
        assert!(presets.is_dir(), "missing {}", presets.display());

        for payload in ["xinput1_4.dll", "vise-menu.asi", "MangoMenu.asi"] {
            let path = presets.join(payload);
            assert!(
                fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() > 0),
                "missing or empty staged payload {}",
                path.display()
            );
        }
        for removed in [
            "NativeFirstPerson.asi",
            "gtavi_minimap_speedometer.asi",
            "companions/native-first-person",
        ] {
            assert!(
                !presets.join(removed).exists(),
                "removed standard mod artifact must not be staged: {removed}"
            );
        }

        for spec in STANDARD_COMPANIONS {
            verify_companion_preset(&presets, spec)
                .unwrap_or_else(|e| panic!("companion preset check failed for {}: {e}", spec.mod_name));
        }

        let vise_ini = fs::read_to_string(
            presets
                .join("companions")
                .join("vise-host")
                .join("vise.ini"),
        )
        .unwrap();
        assert!(vise_ini.contains("plugins_dir = ."), "{vise_ini}");
        assert!(vise_ini.contains("enable_overlay = true"), "{vise_ini}");

        let vise_menu_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(
                presets
                    .join("companions")
                    .join("vise-menu")
                    .join("vise-menu-settings.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(vise_menu_json["version"], 1);
        assert_eq!(vise_menu_json["ui"]["language"], "en");
        assert_eq!(vise_menu_json["ui"]["toggle_vk"], 45);
        assert_eq!(vise_menu_json["ui"]["gamepad_combo"], 0);
        assert_eq!(vise_menu_json["ui"]["gamepad_enabled"], true);

        let mango_dir = presets
            .join("companions")
            .join("mango-menu")
            .join("MangoMenu");
        let mango_ini = fs::read_to_string(mango_dir.join("settings.ini")).unwrap();
        assert!(mango_ini.contains("menu_key=F4"), "{mango_ini}");
        assert!(mango_ini.contains("menu_pad=LB+RB+Down"), "{mango_ini}");
        assert!(mango_ini.contains("noclip_key=none"), "{mango_ini}");
        assert!(mango_ini.contains("update_check=0"), "{mango_ini}");
        assert!(mango_dir.join("locales").join("ar-SA.ini").is_file());

        let licenses_dir = repo_root.join("licenses").join("standard-mods");
        let mut license_names: Vec<String> = fs::read_dir(&licenses_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        license_names.sort();
        assert_eq!(
            license_names,
            vec!["MangoMenu-MIT.txt", "VISE-MIT.txt", "ViceHook-MIT.txt"]
        );
    }

    #[test]
    fn restore_and_switch_standard_mods_maintains_exclusivity_and_host_lifecycle() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let presets = root.path().join("presets").join("standard-mods");
        fs::create_dir_all(&presets).unwrap();
        for payload in ["xinput1_4.dll", "vise-menu.asi", "MangoMenu.asi"] {
            fs::write(presets.join(payload), payload.as_bytes()).unwrap();
        }
        seed_vise_host_preset(root.path());
        let vise_dir = presets.join("companions").join("vise-menu");
        fs::create_dir_all(vise_dir.join("locales")).unwrap();
        fs::write(vise_dir.join("locales").join("ar.json"), b"{}").unwrap();
        fs::write(
            vise_dir.join("vise-menu-settings.json"),
            r#"{"version":1,"ui":{"language":"en","toggle_vk":45,"gamepad_combo":0,"gamepad_enabled":true}}"#,
        )
        .unwrap();
        let mango_dir = presets
            .join("companions")
            .join("mango-menu")
            .join("MangoMenu");
        fs::create_dir_all(&mango_dir).unwrap();
        fs::write(
            mango_dir.join("settings.ini"),
            "menu_key=F4\nmenu_pad=LB+RB+Down\nlanguage=en-US\n",
        )
        .unwrap();

        let available = mods_standard_available(config.clone()).unwrap();
        assert_eq!(
            available,
            vec!["MangoMenu.asi", "vise-menu.asi", "xinput1_4.dll"]
        );

        for name in &available {
            let list = mods_restore_standard_mod(config.clone(), name.clone()).unwrap();
            assert!(
                list.mods.iter().any(|m| m.name == *name && !m.enabled),
                "{name} must restore disabled by default"
            );
        }

        // Enabling vise-menu auto-enables xinput1_4.dll and keeps MangoMenu disabled.
        let after_vise = mods_enable(config.clone(), "vise-menu.asi".into()).unwrap();
        assert!(after_vise.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "vise-menu.asi" && m.enabled));
        assert!(after_vise.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));

        let mods_dir = root.path().join("mods");
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join("vise.ini").is_file());
        assert!(mods_dir.join("locales").join("ar.json").is_file());
        let vise_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(mods_dir.join("vise-menu-settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(vise_json["ui"]["toggle_vk"], 45);
        assert_eq!(vise_json["ui"]["gamepad_combo"], 0);

        // Switching to MangoMenu disables vise-menu, keeps xinput1_4.dll ON, and preserves MangoMenu binds.
        let after_mango = mods_enable(config.clone(), "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));
        let mango_ini = fs::read_to_string(mods_dir.join("MangoMenu").join("settings.ini")).unwrap();
        assert!(mango_ini.contains("menu_key=F4"), "{mango_ini}");
        assert!(mango_ini.contains("menu_pad=LB+RB+Down"), "{mango_ini}");

        // Disabling MangoMenu auto-disables xinput1_4.dll and stashes runtime companions.
        let after_off = mods_disable(config, "MangoMenu.asi".into()).unwrap();
        assert!(after_off.mods.iter().any(|m| m.name == "xinput1_4.dll" && !m.enabled));
        assert!(after_off.mods.iter().any(|m| m.name == "MangoMenu.asi" && !m.enabled));
        assert!(!mods_dir.join("ViceHook.dll").exists());
    }

    #[test]
    fn switching_from_vise_menu_to_mango_menu_migrates_legacy_rb_left_pad_bind() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        let mango_dir = mods_dir.join("MangoMenu");
        fs::create_dir_all(&disabled).unwrap();
        fs::create_dir_all(&mango_dir).unwrap();
        seed_vise_host_preset(root.path());
        fs::write(mods_dir.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();
        fs::write(
            mango_dir.join("settings.ini"),
            "menu_key=F4\nmenu_pad=RB+Left\nlanguage=en-US\n",
        )
        .unwrap();

        let after_mango = mods_enable(config, "MangoMenu.asi".into()).unwrap();
        assert!(after_mango.mods.iter().any(|m| m.name == "MangoMenu.asi" && m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "vise-menu.asi" && !m.enabled));
        assert!(after_mango.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));

        let ini_text = fs::read_to_string(mango_dir.join("settings.ini")).unwrap();
        assert!(ini_text.contains("menu_pad=LB+RB+Down"), "{ini_text}");
        assert!(ini_text.contains("menu_key=F4"), "{ini_text}");
        assert!(!ini_text.contains("RB+Left"), "{ini_text}");
    }

    #[test]
    fn enabling_vise_host_repairs_stale_plugins_dir_only_when_plugins_folder_has_no_asi() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let mods_dir = root.path().join("mods");
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        seed_vise_host_preset(root.path());
        fs::write(disabled.join("xinput1_4.dll"), b"proxy").unwrap();
        fs::write(disabled.join("MangoMenu.asi"), b"mango").unwrap();
        fs::write(
            mods_dir.join("vise.ini"),
            "[vise]\r\ntick_hz = 60\r\nplugins_dir = plugins\r\n",
        )
        .unwrap();

        mods_enable(config.clone(), "MangoMenu.asi".into()).unwrap();
        let repaired = fs::read_to_string(mods_dir.join("vise.ini")).unwrap();
        assert_eq!(
            repaired,
            "[vise]\r\ntick_hz = 60\r\nplugins_dir = .\r\n"
        );

        // If user genuinely keeps an .asi under mods\plugins\, preserve plugins_dir = plugins.
        let plugins_dir = mods_dir.join("plugins");
        fs::create_dir_all(&plugins_dir).unwrap();
        fs::write(plugins_dir.join("custom.asi"), b"custom").unwrap();
        fs::write(
            mods_dir.join("vise.ini"),
            "[vise]\nplugins_dir = plugins\n",
        )
        .unwrap();
        mods_disable(config.clone(), "MangoMenu.asi".into()).unwrap();
        mods_enable(config, "MangoMenu.asi".into()).unwrap();
        let kept = fs::read_to_string(mods_dir.join("vise.ini")).unwrap();
        assert_eq!(kept, "[vise]\nplugins_dir = plugins\n");
    }

    #[test]
    fn upgrade_installed_companion_locales_upgrades_legacy_preserves_custom_and_settings() {
        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets = root.path().join("presets").join("standard-mods");
        let vise_src = presets
            .join("companions")
            .join("vise-menu")
            .join("locales")
            .join("ar.json");
        let mango_src = presets
            .join("companions")
            .join("mango-menu")
            .join("MangoMenu")
            .join("locales")
            .join("ar-SA.ini");
        fs::create_dir_all(vise_src.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_src.parent().unwrap()).unwrap();
        fs::write(&vise_src, b"new-vise-ar").unwrap();
        fs::write(&mango_src, b"new-mango-ar").unwrap();

        let vise_dst = mods_dir.join("locales").join("ar.json");
        let mango_dst = mods_dir.join("MangoMenu").join("locales").join("ar-SA.ini");
        let vise_settings = mods_dir.join("vise-menu-settings.json");
        let mango_settings = mods_dir.join("MangoMenu").join("settings.ini");
        fs::create_dir_all(vise_dst.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_dst.parent().unwrap()).unwrap();
        let disabled_dir = mods_dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled_dir).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(disabled_dir.join("MangoMenu.asi"), b"mango").unwrap();
        fs::write(&vise_settings, b"{\"user\":true}").unwrap();
        fs::write(&mango_settings, b"menu_key=F8\n").unwrap();

        // Missing locale files are copied when the mod is installed.
        let count = upgrade_installed_companion_locales(&mods_dir, &presets).unwrap();
        assert_eq!(count, 2);
        assert_eq!(fs::read(&vise_dst).unwrap(), b"new-vise-ar");
        assert_eq!(fs::read(&mango_dst).unwrap(), b"new-mango-ar");

        // Legacy shipped hashes (LF and CRLF) are upgraded automatically.
        let legacy_lf = b"legacy-lf-content";
        let legacy_crlf = b"legacy-crlf\r\ncontent";
        let legacy_lf_hash = sha256_hex(legacy_lf);
        let legacy_crlf_hash = sha256_hex(legacy_crlf);
        fs::write(&vise_dst, legacy_lf).unwrap();
        assert!(sync_managed_locale_file(&vise_src, &vise_dst, &[&legacy_lf_hash]).unwrap());
        assert_eq!(fs::read(&vise_dst).unwrap(), b"new-vise-ar");
        fs::write(&mango_dst, legacy_crlf).unwrap();
        assert!(sync_managed_locale_file(&mango_src, &mango_dst, &[&legacy_crlf_hash]).unwrap());
        assert_eq!(fs::read(&mango_dst).unwrap(), b"new-mango-ar");

        // Custom user-edited locale files are never overwritten.
        fs::write(&vise_dst, b"user-custom-vise").unwrap();
        fs::write(&mango_dst, b"user-custom-mango").unwrap();
        let count = upgrade_installed_companion_locales(&mods_dir, &presets).unwrap();
        assert_eq!(count, 0);
        assert_eq!(fs::read(&vise_dst).unwrap(), b"user-custom-vise");
        assert_eq!(fs::read(&mango_dst).unwrap(), b"user-custom-mango");

        // User settings files remain completely untouched.
        assert_eq!(fs::read(&vise_settings).unwrap(), b"{\"user\":true}");
        assert_eq!(fs::read(&mango_settings).unwrap(), b"menu_key=F8\n");
    }

    #[test]
    fn legacy_locale_hashes_include_v080_and_v081_lf_and_crlf_and_auto_upgrade() {
        let expected_vise = [
            "14a1c7e0659794abec328391925000141f562f9a49118432b238d932f42a45aa",
            "9117f64bee6337e9fa1b14ed1b2c63c0f8792bf8465ead618d45f8c5a884ba8e",
            "4b67bdde6fdaed1f2ab16a48a893926ca8e0b3d3c69d4c9a34437f3b6f95417c",
            "c1fdda501437d69f2a892874edf262a1c72b1c52d7ce55cea63f14cdaed9f481",
            "e0a4d1314d64cda4de031ea536140a789a79c380841a118908767907fd7ce9c3",
            "76db4c15908dbe8404f48c50cecb77c975bf447906a1895b36ec16f0a6e538b8",
            "194b524e7f59f40c0e731ca66daa2cfa2643dca296d974fec5379d988119b04e",
            "6b013c627ab5914a22cf65b65e30b6b9cbd4aa79b50bfd7ab49c8a212ef8544e",
            "3dd103b9a1f0dcb35a99bbf7380727216a4a7c5de4f9f1b44d6e50aefbcf5c95",
            "a6bab1d0f9de1cb2559c9e1f5508c97372822334d5eb949d429b8a8f4c4d763a",
            "21817f7914f6c7f71ceb05705c440f5434cd8d87c7d73af96a255b144d205969",
            "586a79041afc4af0c874f3686741de62980342f4c6b9feb95d3b03d0c5b52b1b",
        ];
        assert_eq!(LEGACY_VISE_AR_SHA256.len(), expected_vise.len());
        for h in expected_vise {
            assert!(
                LEGACY_VISE_AR_SHA256.contains(&h),
                "missing LEGACY_VISE_AR_SHA256 entry {h}"
            );
        }

        let expected_mango = [
            "9c877df8755c396854efbe4f18ba8ba3b9eb0b96bb1c2231c33716c4dc96011e",
            "f4b89154a022648367cb6d02a7ac9083b604cc596bd29375413afabcc95309c5",
            "b7b8db309b5400cae485a1187e32a7cac870bca83f3e7f9fb46b02b6b62c31fb",
            "6f5ed853f8dbf0253c2b5b79d4144ab95902ae3d577b40d36be6c63ce2078aaa",
            "602aa4a3f5cbdbbae5881b410ccf885d2b88cfbd7db8966fc4af4f90538031eb",
            "c476884042ba2cf83442c34bd969a963c3d5a038e3e30cdcb9fc4899157114a2",
            "f4d0b3e9509024f9aab3429a72d56d9c16b647fa63077e53c92c6c927465c415",
            "5d85389ecdfa8534128b02e7b406901a4a4ff0f952af34a3d4169eeb0a14fa92",
            "0e99baf5e42f25fbd010696a99bc430b73877653f65f02021879a6715764697a",
            "f4cc74cb9a76cbdc517a18880fa34417c67be0340fd85a7656903c401d3b3b19",
        ];
        assert_eq!(LEGACY_MANGO_AR_SHA256.len(), expected_mango.len());
        for h in expected_mango {
            assert!(
                LEGACY_MANGO_AR_SHA256.contains(&h),
                "missing LEGACY_MANGO_AR_SHA256 entry {h}"
            );
        }

        fn mock_legacy_hash(bytes: &[u8]) -> String {
            match bytes {
                b"vise-v080-lf" => {
                    "14a1c7e0659794abec328391925000141f562f9a49118432b238d932f42a45aa".to_owned()
                }
                b"vise-v080-crlf" => {
                    "9117f64bee6337e9fa1b14ed1b2c63c0f8792bf8465ead618d45f8c5a884ba8e".to_owned()
                }
                b"vise-v081-lf" => {
                    "4b67bdde6fdaed1f2ab16a48a893926ca8e0b3d3c69d4c9a34437f3b6f95417c".to_owned()
                }
                b"vise-v081-crlf" => {
                    "c1fdda501437d69f2a892874edf262a1c72b1c52d7ce55cea63f14cdaed9f481".to_owned()
                }
                b"vise-v082-pre-lf" => {
                    "e0a4d1314d64cda4de031ea536140a789a79c380841a118908767907fd7ce9c3".to_owned()
                }
                b"vise-v082-pre-crlf" => {
                    "76db4c15908dbe8404f48c50cecb77c975bf447906a1895b36ec16f0a6e538b8".to_owned()
                }
                b"mango-v080-lf" => {
                    "9c877df8755c396854efbe4f18ba8ba3b9eb0b96bb1c2231c33716c4dc96011e".to_owned()
                }
                b"mango-v080-crlf" => {
                    "f4b89154a022648367cb6d02a7ac9083b604cc596bd29375413afabcc95309c5".to_owned()
                }
                b"mango-v081-lf" => {
                    "b7b8db309b5400cae485a1187e32a7cac870bca83f3e7f9fb46b02b6b62c31fb".to_owned()
                }
                b"mango-v081-crlf" => {
                    "6f5ed853f8dbf0253c2b5b79d4144ab95902ae3d577b40d36be6c63ce2078aaa".to_owned()
                }
                b"mango-v082-pre-lf" => {
                    "602aa4a3f5cbdbbae5881b410ccf885d2b88cfbd7db8966fc4af4f90538031eb".to_owned()
                }
                b"mango-v082-pre-crlf" => {
                    "c476884042ba2cf83442c34bd969a963c3d5a038e3e30cdcb9fc4899157114a2".to_owned()
                }
                other => sha256_hex(other),
            }
        }

        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets = root.path().join("presets").join("standard-mods");
        let vise_src = presets
            .join("companions")
            .join("vise-menu")
            .join("locales")
            .join("ar.json");
        let mango_src = presets
            .join("companions")
            .join("mango-menu")
            .join("MangoMenu")
            .join("locales")
            .join("ar-SA.ini");
        fs::create_dir_all(vise_src.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_src.parent().unwrap()).unwrap();
        fs::write(&vise_src, b"v082-vise-ar").unwrap();
        fs::write(&mango_src, b"v082-mango-ar").unwrap();

        let vise_dst = mods_dir.join("locales").join("ar.json");
        let mango_dst = mods_dir.join("MangoMenu").join("locales").join("ar-SA.ini");
        let vise_settings = mods_dir.join("vise-menu-settings.json");
        let mango_settings = mods_dir.join("MangoMenu").join("settings.ini");
        fs::create_dir_all(vise_dst.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_dst.parent().unwrap()).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vise").unwrap();
        fs::write(mods_dir.join("MangoMenu.asi"), b"mango").unwrap();
        fs::write(&vise_settings, b"{\"ui\":{\"language\":\"ar\",\"toggle_vk\":45}}").unwrap();
        fs::write(&mango_settings, b"menu_key=F4\nmenu_pad=LB+RB+Down\nlanguage = ar-SA\n")
            .unwrap();

        let pairs: [(&[u8], &[u8]); 6] = [
            (b"vise-v080-lf", b"mango-v080-lf"),
            (b"vise-v080-crlf", b"mango-v080-crlf"),
            (b"vise-v081-lf", b"mango-v081-lf"),
            (b"vise-v081-crlf", b"mango-v081-crlf"),
            (b"vise-v082-pre-lf", b"mango-v082-pre-lf"),
            (b"vise-v082-pre-crlf", b"mango-v082-pre-crlf"),
        ];
        for (vise_legacy, mango_legacy) in pairs {
            fs::write(&vise_dst, vise_legacy).unwrap();
            fs::write(&mango_dst, mango_legacy).unwrap();
            let count =
                upgrade_installed_companion_locales_with(&mods_dir, &presets, mock_legacy_hash)
                    .unwrap();
            assert_eq!(count, 2);
            assert_eq!(fs::read(&vise_dst).unwrap(), b"v082-vise-ar");
            assert_eq!(fs::read(&mango_dst).unwrap(), b"v082-mango-ar");
        }

        // User-customized locale files and settings stay untouched.
        fs::write(&vise_dst, b"user-custom-vise-ar").unwrap();
        fs::write(&mango_dst, b"user-custom-mango-ar").unwrap();
        let count =
            upgrade_installed_companion_locales_with(&mods_dir, &presets, mock_legacy_hash)
                .unwrap();
        assert_eq!(count, 0);
        assert_eq!(fs::read(&vise_dst).unwrap(), b"user-custom-vise-ar");
        assert_eq!(fs::read(&mango_dst).unwrap(), b"user-custom-mango-ar");
        assert_eq!(
            fs::read(&vise_settings).unwrap(),
            b"{\"ui\":{\"language\":\"ar\",\"toggle_vk\":45}}"
        );
        assert_eq!(
            fs::read(&mango_settings).unwrap(),
            b"menu_key=F4\nmenu_pad=LB+RB+Down\nlanguage = ar-SA\n"
        );
    }

    #[test]
    fn protected_standard_and_hidden_dlls_cannot_be_removed_disabled_or_overwritten() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        let mut config = Config::default();
        config.paths.mods_dir = mods_dir.clone();

        for name in ["ViceHook.dll", "vise_core.dll", "XINPUT1_4.DLL", "vise-menu.asi", "mangomenu.asi"] {
            let src = root.path().join(name);
            fs::write(&src, b"fake").unwrap();
            if is_hidden_support_mod(name) {
                assert!(mods_add(config.clone(), src, true).is_err(), "mods_add should reject hidden engine DLL {name}");
            }
            assert!(mods_remove(config.clone(), name.to_owned()).is_err(), "mods_remove should reject {name}");
            assert!(
                mods_remove_with_dependents(config.clone(), "custom.dll".to_owned(), vec![name.to_owned()]).is_err(),
                "mods_remove_with_dependents should reject dependent {name}"
            );
        }
        for hidden in ["ViceHook.dll", "VISE_CORE.DLL"] {
            assert!(mods_disable(config.clone(), hidden.to_owned()).is_err(), "mods_disable should reject {hidden}");
            assert!(mods_disable_many(config.clone(), vec![hidden.to_owned()]).is_err());
            assert!(mods_set_order(config.clone(), hidden.to_owned(), 1).is_err());
        }

        // ZIP package targeting managed locale or hidden DLL must be rejected.
        let presets = root.path().join("presets");
        fs::create_dir_all(&presets).unwrap();
        for bad_entry in ["ViceHook.dll", "locales/ar.json", "MangoMenu/locales/ar-SA.ini"] {
            let zpath = root.path().join("bad.zip");
            {
                let f = fs::File::create(&zpath).unwrap();
                let mut zw = zip::ZipWriter::new(f);
                let opts = zip::write::SimpleFileOptions::default();
                zw.start_file("custom.dll", opts).unwrap();
                use std::io::Write;
                zw.write_all(b"ok").unwrap();
                zw.start_file(bad_entry, opts).unwrap();
                zw.write_all(b"evil").unwrap();
                zw.finish().unwrap();
            }
            assert!(
                add_zip_package(&mods_dir, &presets, &zpath, true).is_err(),
                "add_zip_package should reject {bad_entry}"
            );
        }
    }

    #[test]
    fn mods_set_order_maps_visible_positions_across_hidden_support_dlls() {
        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        let mut config = Config::default();
        config.paths.mods_dir = mods_dir.clone();

        fs::write(mods_dir.join("xinput1_4.dll"), b"h").unwrap();
        fs::write(mods_dir.join("ViceHook.dll"), b"vh").unwrap();
        fs::write(mods_dir.join("vise_core.dll"), b"vc").unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vm").unwrap();
        fs::write(mods_dir.join("z_custom.dll"), b"zc").unwrap();

        let listed = mods_set_order(config.clone(), "z_custom.dll".to_owned(), 1).unwrap();
        let pos_custom = listed.mods.iter().find(|m| m.name == "z_custom.dll").unwrap().position.unwrap();
        let pos_vise = listed.mods.iter().find(|m| m.name == "vise-menu.asi").unwrap().position.unwrap();
        assert!(pos_custom < pos_vise, "z_custom ({pos_custom}) should load before vise-menu ({pos_vise})");

        let listed2 = mods_set_order(config, "z_custom.dll".to_owned(), 2).unwrap();
        let pos_custom2 = listed2.mods.iter().find(|m| m.name == "z_custom.dll").unwrap().position.unwrap();
        let pos_vise2 = listed2.mods.iter().find(|m| m.name == "vise-menu.asi").unwrap().position.unwrap();
        assert!(pos_custom2 > pos_vise2, "z_custom ({pos_custom2}) should load after vise-menu ({pos_vise2})");
    }

    #[test]
    fn upgrade_installed_companion_locales_handles_bom_and_readonly() {
        fn mock_hash(bytes: &[u8]) -> String {
            match bytes {
                b"legacy-vise" => {
                    "14a1c7e0659794abec328391925000141f562f9a49118432b238d932f42a45aa".to_owned()
                }
                b"legacy-mango" => {
                    "9c877df8755c396854efbe4f18ba8ba3b9eb0b96bb1c2231c33716c4dc96011e".to_owned()
                }
                other => sha256_hex(other),
            }
        }

        let root = tempfile::tempdir().unwrap();
        let mods_dir = root.path().join("mods");
        let presets = root.path().join("presets").join("standard-mods");
        let vise_src = presets.join("companions/vise-menu/locales/ar.json");
        let mango_src = presets.join("companions/mango-menu/MangoMenu/locales/ar-SA.ini");
        fs::create_dir_all(vise_src.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_src.parent().unwrap()).unwrap();
        fs::write(&vise_src, b"new-vise").unwrap();
        fs::write(&mango_src, b"new-mango").unwrap();

        let vise_dst = mods_dir.join("locales/ar.json");
        let mango_dst = mods_dir.join("MangoMenu/locales/ar-SA.ini");
        fs::create_dir_all(vise_dst.parent().unwrap()).unwrap();
        fs::create_dir_all(mango_dst.parent().unwrap()).unwrap();
        fs::write(mods_dir.join("vise-menu.asi"), b"vm").unwrap();
        fs::write(mods_dir.join("MangoMenu.asi"), b"mm").unwrap();

        // BOM-prefixed legacy file + read-only legacy file both upgrade cleanly.
        let mut bom_legacy = vec![0xEF, 0xBB, 0xBF];
        bom_legacy.extend_from_slice(b"legacy-vise");
        fs::write(&vise_dst, &bom_legacy).unwrap();
        fs::write(&mango_dst, b"legacy-mango").unwrap();
        let mut perms = fs::metadata(&mango_dst).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&mango_dst, perms).unwrap();

        let upgraded =
            upgrade_installed_companion_locales_with(&mods_dir, &presets, mock_hash).unwrap();
        assert_eq!(upgraded, 2);
        assert_eq!(fs::read(&vise_dst).unwrap(), b"new-vise");
        assert_eq!(fs::read(&mango_dst).unwrap(), b"new-mango");
    }

    fn seed_full_standard_presets(presets: &Path) {
        for rel in REQUIRED_STANDARD_PRESET_FILES {
            let p = presets.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            let content = match *rel {
                "companions/vise-host/vise.ini" => "[vise]\nplugins_dir = .\n".as_bytes(),
                "companions/vise-menu/vise-menu-settings.json" => {
                    r#"{"version":1,"ui":{"language":"en","toggle_vk":45,"gamepad_combo":0,"gamepad_enabled":true}}"#
                        .as_bytes()
                }
                "companions/mango-menu/MangoMenu/settings.ini" => {
                    "menu_key=F4\nmenu_pad=LB+RB+Down\nlanguage=en-US\n".as_bytes()
                }
                other => other.as_bytes(),
            };
            fs::write(&p, content).unwrap();
        }
    }

    fn build_standard_presets_zip_bytes(extra_entries: &[(&str, &[u8])], omit: Option<&str>) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for rel in REQUIRED_STANDARD_PRESET_FILES {
                if omit.is_some_and(|skip| skip == *rel) {
                    continue;
                }
                writer.start_file(*rel, opts).unwrap();
                writer.write_all(rel.as_bytes()).unwrap();
            }
            for (name, bytes) in extra_entries {
                writer.start_file(*name, opts).unwrap();
                writer.write_all(bytes).unwrap();
            }
            writer.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn spawn_mock_http_server(
        routes: Vec<(String, u16, Vec<u8>)>,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_hits = routes.len();
        let handle = std::thread::spawn(move || {
            for _ in 0..expected_hits {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_line = String::new();
                {
                    let mut reader = BufReader::new(&stream);
                    let _ = reader.read_line(&mut req_line);
                    let mut header = String::new();
                    while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                        header.clear();
                    }
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = routes
                    .iter()
                    .find(|(p, _, _)| p == path)
                    .map(|(_, s, b)| (*s, b.as_slice()))
                    .unwrap_or((404, b"not found"));
                let reason = if status == 200 { "OK" } else { "Not Found" };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[test]
    fn standard_presets_complete_detects_missing_empty_and_complete() {
        let root = tempfile::tempdir().unwrap();
        let presets = root.path().join("presets").join("standard-mods");
        assert!(!standard_presets_complete(&presets));

        seed_full_standard_presets(&presets);
        assert!(standard_presets_complete(&presets));

        // Missing single required file -> false
        let target = presets.join("companions/vise-host/ViceHook.dll");
        fs::remove_file(&target).unwrap();
        assert!(!standard_presets_complete(&presets));

        // 0-byte truncated file -> false
        fs::write(&target, b"").unwrap();
        assert!(!standard_presets_complete(&presets));

        fs::write(&target, b"restored").unwrap();
        assert!(standard_presets_complete(&presets));
    }

    #[test]
    fn ensure_standard_mods_in_dir_seeds_repairs_deleted_and_preserves_user_edits() {
        let root = tempfile::tempdir().unwrap();
        let presets = root.path().join("presets").join("standard-mods");
        seed_full_standard_presets(&presets);
        let mods_dir = root.path().join("mods");

        // Fresh/deleted mods folder -> auto-seeds all 3 standard mods into mods/disabled/ (never force-enabled).
        let first = ensure_standard_mods_in_dir(&mods_dir, &presets).unwrap();
        assert_eq!(first.seeded_mods, 3);
        let disabled = mods_dir.join(larp_modman::DISABLED_DIR);
        assert!(disabled.join("xinput1_4.dll").is_file());
        assert!(disabled.join("vise-menu.asi").is_file());
        assert!(disabled.join("MangoMenu.asi").is_file());
        assert!(!mods_dir.join("xinput1_4.dll").exists());
        assert!(!mods_dir.join("ViceHook.dll").exists());
        assert!(
            disabled
                .join(COMPANIONS_STASH_DIR)
                .join("vise-host")
                .join("ViceHook.dll")
                .is_file()
        );
        assert!(mods_dir.join("MangoMenu").join("banner.png").is_file());
        assert!(mods_dir.join("locales").join("ar.json").is_file());

        // Customize user settings, custom locale, and a custom third-party mod.
        fs::write(mods_dir.join("vise.ini"), b"[vise]\nplugins_dir = .\nuser_custom = 1\n").unwrap();
        fs::write(mods_dir.join("vise-menu-settings.json"), b"{\"custom\":42}").unwrap();
        fs::write(
            mods_dir.join("MangoMenu").join("settings.ini"),
            b"menu_key=F9\nmenu_pad=LB+RB+Down\nlanguage=en-US\n",
        )
        .unwrap();
        fs::write(mods_dir.join("locales").join("ar.json"), b"{\"user_locale\":true}").unwrap();
        fs::write(mods_dir.join("my_custom.dll"), b"custom-mod").unwrap();

        // Simulate user manually deleting built-in mod binaries + companion asset + truncating one to 0 bytes.
        fs::remove_file(disabled.join("MangoMenu.asi")).unwrap();
        fs::write(disabled.join("vise-menu.asi"), b"").unwrap();
        fs::remove_file(mods_dir.join("MangoMenu").join("banner.png")).unwrap();

        let repaired = ensure_standard_mods_in_dir(&mods_dir, &presets).unwrap();
        assert_eq!(repaired.seeded_mods, 1);
        assert_eq!(repaired.repaired_files, 1);
        assert!(disabled.join("MangoMenu.asi").is_file());
        assert!(fs::metadata(disabled.join("vise-menu.asi")).unwrap().len() > 0);
        assert!(mods_dir.join("MangoMenu").join("banner.png").is_file());

        // User edits and custom mods remain 100% untouched (while locale key stays synced).
        assert!(fs::read_to_string(mods_dir.join("vise.ini")).unwrap().contains("user_custom = 1"));
        let vise_json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(mods_dir.join("vise-menu-settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(vise_json["custom"], 42);
        assert_eq!(vise_json["ui"]["language"], "en");
        assert!(
            fs::read_to_string(mods_dir.join("MangoMenu").join("settings.ini"))
                .unwrap()
                .contains("menu_key=F9")
        );
        assert_eq!(fs::read(mods_dir.join("locales").join("ar.json")).unwrap(), b"{\"user_locale\":true}");
        assert_eq!(fs::read(mods_dir.join("my_custom.dll")).unwrap(), b"custom-mod");

        // Respects all-off.txt: never deploys active runtime DLLs into root mods/ while all-off is active.
        larp_modman::set_all_off(&mods_dir, true).unwrap();
        fs::rename(disabled.join("MangoMenu.asi"), mods_dir.join("MangoMenu.asi")).unwrap();
        fs::remove_file(disabled.join("xinput1_4.dll")).unwrap();
        ensure_standard_mods_in_dir(&mods_dir, &presets).unwrap();
        assert!(disabled.join("xinput1_4.dll").is_file());
        assert!(!mods_dir.join("xinput1_4.dll").exists());
        assert!(!mods_dir.join("ViceHook.dll").exists());

        // Refuses writing inside the game folder.
        let game_root = tempfile::tempdir().unwrap();
        fs::write(game_root.path().join(larp_modman::GAME_EXE), b"game").unwrap();
        let game_mods = game_root.path().join("mods");
        assert!(ensure_standard_mods_in_dir(&game_mods, &presets).is_err());
        assert!(!game_mods.exists());
    }

    #[test]
    fn ensure_standard_mods_in_dir_auto_recovers_deleted_host_when_menu_enabled() {
        let root = tempfile::tempdir().unwrap();
        let presets = root.path().join("presets").join("standard-mods");
        seed_full_standard_presets(&presets);
        let mods_dir = root.path().join("mods");
        fs::create_dir_all(&mods_dir).unwrap();
        fs::write(mods_dir.join("MangoMenu.asi"), b"mango").unwrap();

        ensure_standard_mods_in_dir(&mods_dir, &presets).unwrap();
        assert!(mods_dir.join("MangoMenu.asi").is_file());
        assert!(mods_dir.join("xinput1_4.dll").is_file());
        assert!(mods_dir.join("ViceHook.dll").is_file());
        assert!(mods_dir.join("vise_core.dll").is_file());
        assert!(mods_dir.join(larp_modman::DISABLED_DIR).join("vise-menu.asi").is_file());
    }

    #[test]
    fn download_and_extract_standard_presets_verifies_sha256_fallback_and_rejects_tampering() {
        let valid_zip = build_standard_presets_zip_bytes(&[], None);
        let valid_sha = sha256_hex(&valid_zip);

        // 1. Primary URL 404 -> fallback URL 200 -> verifies SHA-256 -> extracts atomically.
        let (base_url, server) = spawn_mock_http_server(vec![
            ("/primary.zip".to_owned(), 404, b"missing".to_vec()),
            ("/fallback.zip".to_owned(), 200, valid_zip.clone()),
        ]);
        let root = tempfile::tempdir().unwrap();
        let primary = format!("{base_url}/primary.zip");
        let fallback = format!("{base_url}/fallback.zip");
        download_and_extract_standard_presets_with(
            None,
            root.path(),
            &[primary.as_str(), fallback.as_str()],
            &valid_sha,
            false,
            true,
        )
        .unwrap();
        server.join().unwrap();

        let presets = root.path().join("presets").join("standard-mods");
        assert!(standard_presets_complete(&presets));

        // 2. Tampered SHA-256 -> rejected atomically without touching existing presets.
        let (bad_sha_url, server2) =
            spawn_mock_http_server(vec![("/pack.zip".to_owned(), 200, valid_zip)]);
        let url2 = format!("{bad_sha_url}/pack.zip");
        let err = download_and_extract_standard_presets_with(
            None,
            root.path(),
            &[url2.as_str()],
            "0000000000000000000000000000000000000000000000000000000000000000",
            false,
            true,
        )
        .unwrap_err();
        server2.join().unwrap();
        assert!(err.to_string().contains("SHA-256"), "{err:#}");
        assert!(standard_presets_complete(&presets));

        // 3. Zip-Slip traversal -> rejected atomically even if hash matches.
        let evil_zip = build_standard_presets_zip_bytes(&[("../escaped.dll", b"evil")], None);
        let evil_sha = sha256_hex(&evil_zip);
        let root_evil = tempfile::tempdir().unwrap();
        let (evil_url, server3) =
            spawn_mock_http_server(vec![("/evil.zip".to_owned(), 200, evil_zip)]);
        let url3 = format!("{evil_url}/evil.zip");
        let err3 = download_and_extract_standard_presets_with(
            None,
            root_evil.path(),
            &[url3.as_str()],
            &evil_sha,
            false,
            true,
        )
        .unwrap_err();
        server3.join().unwrap();
        assert!(err3.to_string().contains("Invalid path component"), "{err3:#}");
        assert!(!root_evil.path().join("presets").join("escaped.dll").exists());

        // 4. Incomplete archive (missing ViceHook.dll) -> rejected atomically without wiping existing presets.
        let partial_zip =
            build_standard_presets_zip_bytes(&[], Some("companions/vise-host/ViceHook.dll"));
        let partial_sha = sha256_hex(&partial_zip);
        let (partial_url, server4) =
            spawn_mock_http_server(vec![("/partial.zip".to_owned(), 200, partial_zip)]);
        let url4 = format!("{partial_url}/partial.zip");
        let err4 = download_and_extract_standard_presets_with(
            None,
            root.path(),
            &[url4.as_str()],
            &partial_sha,
            false,
            true,
        )
        .unwrap_err();
        server4.join().unwrap();
        assert!(err4.to_string().contains("missing required"), "{err4:#}");
        assert!(standard_presets_complete(&presets));

        // 5. Game folder protection -> refused immediately.
        let game_dir = tempfile::tempdir().unwrap();
        fs::write(game_dir.path().join(larp_modman::GAME_EXE), b"game").unwrap();
        let err5 = download_and_extract_standard_presets_with(
            None,
            game_dir.path(),
            &[],
            &valid_sha,
            false,
            true,
        )
        .unwrap_err();
        assert!(err5.to_string().contains("game folder"), "{err5:#}");
    }

    #[test]
    fn a_second_change_waits_for_no_one_and_is_refused() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let inner = exclusive(&config, |_| {
            Ok(mods_remove(config.clone(), "One.dll".into()).unwrap_err())
        });
        assert!(inner.unwrap().0.contains("still running"));
    }

    #[test]
    fn an_asi_file_is_shown_with_the_mod_that_loads_it() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        for name in ["ViceHook.dll", "Route.asi", "Plain.dll"] {
            fs::write(dir.join(name), sample::dll(&[])).unwrap();
        }
        let list = mods_list(config.clone()).unwrap();
        assert_eq!(
            row(&list, "Route.asi").host.as_deref(),
            Some("ViceHook.dll")
        );
        assert_eq!(row(&list, "Plain.dll").host, None);
        assert!(row(&list, "ViceHook.dll").is_host);

        // Without its host enabled, DukkanGames Port loads the file itself.
        larp_modman::disable(&dir, "ViceHook.dll").unwrap();
        let list = mods_list(config).unwrap();
        assert_eq!(row(&list, "Route.asi").host, None);
    }

    #[test]
    fn provided_dlls_resolves_hidden_runtime_dlls_without_false_missing_dlls() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        // Seed VISE host + hidden runtime DLLs + built-in menus importing ViceHook.dll & vise_core.dll.
        fs::write(dir.join("xinput1_4.dll"), sample::dll(&[])).unwrap();
        fs::write(dir.join("ViceHook.dll"), sample::dll(&[])).unwrap();
        fs::write(dir.join("vise_core.dll"), sample::dll(&[])).unwrap();
        fs::write(
            dir.join("vise-menu.asi"),
            sample::dll(&["KERNEL32.dll", "ViceHook.dll", "vise_core.dll"]),
        )
        .unwrap();
        fs::write(
            dir.join("MangoMenu.asi"),
            sample::dll(&["KERNEL32.dll", "ViceHook.dll"]),
        )
        .unwrap();

        let list = mods_list(config).unwrap();
        for name in ["vise-menu.asi", "MangoMenu.asi"] {
            let entry = row(&list, name);
            assert_eq!(
                entry.problem, None,
                "{name} must not report false missingDlls when ViceHook.dll/vise_core.dll sit in mods\\"
            );
            assert_eq!(entry.host.as_deref(), Some("ViceHook.dll"));
        }
    }

    #[test]
    fn problems_are_found_without_loading_anything() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(dir.join("disabled")).unwrap();
        let write = |name: &str, data: Vec<u8>| fs::write(dir.join(name), data).unwrap();
        write("Good.dll", sample::dll(&["KERNEL32.dll"]));
        write(
            "Needs.dll",
            sample::dll(&["KERNEL32.dll", "no_such_dll_dk.dll"]),
        );
        write("Friend.dll", sample::dll(&["Good.dll"]));
        write("Old.dll", sample::file(0x014C, 0x2000, &[]));
        write("Text.asi", b"text".to_vec());
        write("Twice.dll", sample::dll(&[]));
        write("disabled/Twice.dll", sample::dll(&[]));

        let list = mods_list(config).unwrap();
        let code = |name: &str| row(&list, name).problem.as_ref().map(|found| found.code);
        assert_eq!(code("Good.dll"), None);
        assert_eq!(code("Friend.dll"), None);
        assert_eq!(code("Old.dll"), Some("not64Bit"));
        assert_eq!(code("Text.asi"), Some("broken"));
        assert_eq!(code("Twice.dll"), Some("duplicate"));
        assert_eq!(
            row(&list, "Needs.dll").problem,
            Some(Problem {
                code: "missingDlls",
                names: vec!["no_such_dll_dk.dll".into()],
            })
        );
    }

    #[test]
    fn mods_install_and_undo_remove_manage_asi_host_companions_and_protect_builtins() {
        let _turn = turn();
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        let disabled = dir.join(larp_modman::DISABLED_DIR);
        fs::create_dir_all(&disabled).unwrap();
        let presets = root.path().join("presets").join("standard-mods");
        fs::create_dir_all(&presets).unwrap();
        fs::write(presets.join("xinput1_4.dll"), sample::dll(&[])).unwrap();
        seed_vise_host_preset(root.path());
        fs::write(disabled.join("xinput1_4.dll"), sample::dll(&[])).unwrap();

        // Install a user .asi + .ini + folder -> auto-enables xinput1_4.dll + companions.
        let src_dir = root.path().join("src");
        fs::create_dir_all(src_dir.join("Route/data")).unwrap();
        let asi = src_dir.join("Route.asi");
        let ini = src_dir.join("Route.ini");
        fs::write(&asi, sample::dll(&[])).unwrap();
        fs::write(&ini, b"cfg=1").unwrap();
        fs::write(src_dir.join("Route/data/a.txt"), b"data").unwrap();

        let report = mods_install(
            config.clone(),
            vec![asi.clone(), ini, src_dir.join("Route")],
            false,
        )
        .unwrap();
        assert_eq!(report.installed, ["Route.asi"]);
        assert!(report.conflicts.is_empty());
        assert!(report.list.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(dir.join("ViceHook.dll").is_file());
        assert!(dir.join("Route.ini").is_file());
        assert!(dir.join("Route/data/a.txt").is_file());

        // Re-installing without overwrite prompts conflict.
        let conflict = mods_install(config.clone(), vec![asi.clone()], false).unwrap();
        assert_eq!(conflict.conflicts, ["Route.asi"]);
        assert!(conflict.installed.is_empty());

        // Overwrite succeeds.
        let replaced = mods_install(config.clone(), vec![asi], true).unwrap();
        assert_eq!(replaced.installed, ["Route.asi"]);

        // Removing moves Route.asi + Route.ini + Route/ into mods/removed/ and auto-disables xinput1_4.dll.
        let after_rm = mods_remove(config.clone(), "Route.asi".into()).unwrap();
        assert!(!after_rm.mods.iter().any(|m| m.name == "Route.asi"));
        assert!(!dir.join("Route.ini").exists());
        assert!(!dir.join("Route").exists());
        assert!(dir.join("removed/Route.asi").is_file());
        assert!(dir.join("removed/Route.ini").is_file());
        assert!(dir.join("removed/Route/data/a.txt").is_file());
        assert!(!dir.join("ViceHook.dll").exists());

        // Undoing removal restores Route.asi + Route.ini + Route/ and re-enables xinput1_4.dll.
        let restored = mods_undo_remove(config.clone(), "Route.asi".into()).unwrap();
        assert!(restored.mods.iter().any(|m| m.name == "Route.asi" && m.enabled));
        assert!(restored.mods.iter().any(|m| m.name == "xinput1_4.dll" && m.enabled));
        assert!(dir.join("Route.ini").is_file());
        assert!(dir.join("Route/data/a.txt").is_file());
        assert!(dir.join("ViceHook.dll").is_file());

        // Protected Standard Mods and Arabic files cannot be installed/overwritten or undone.
        let bad_src = src_dir.join("vise-menu.asi");
        fs::write(&bad_src, sample::dll(&[])).unwrap();
        assert!(mods_install(config.clone(), vec![bad_src], true).is_err());
        assert!(mods_undo_remove(config, "xinput1_4.dll".into()).is_err());
    }

    /// `src/mods.ts` reads these exact camelCase JSON field names.
    #[test]
    fn the_page_gets_the_names_it_reads() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = setup(root.path());
        let dir = root.path().join("mods");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("One.asi"), b"text").unwrap();
        let json = serde_json::to_value(mods_list(config).unwrap()).unwrap();
        let keys = |value: &serde_json::Value| {
            let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys.join(" ")
        };
        assert_eq!(keys(&json), "allOff dir envOff gameFolder mods");
        let row_val = &json["mods"][0];
        assert_eq!(
            keys(row_val),
            "enabled host isHost kind managedBy name path position problem size"
        );
        assert_eq!(keys(&row_val["problem"]), "code names");
    }
