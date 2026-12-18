use super::*;

#[test]
fn only_explicit_dump_modes_enable_the_probe() {
    for value in [None, Some(""), Some("0"), Some("3")] {
        assert!(mode(value).is_none());
    }
    assert!(matches!(mode(Some("1")), Some(Mode::Snapshot)));
    assert!(matches!(mode(Some("2")), Some(Mode::Trace)));
}

#[test]
fn a_closed_screen_or_provider_change_resets_the_thirty_frame_wait() {
    let mut stable = Stability::default();
    let cat = Category {
        provider: 1,
        index: 3,
        live_preview: false,
    };
    let switched = Category {
        provider: 2,
        index: 3,
        live_preview: false,
    };
    for _ in 0..STABLE_FRAMES - 1 {
        assert_eq!(stable.observe(Some(cat)), None);
    }
    assert_eq!(stable.observe(None), None);
    for _ in 0..STABLE_FRAMES - 1 {
        assert_eq!(stable.observe(Some(cat)), None);
    }
    assert_eq!(stable.observe(Some(cat)), Some(cat));
    assert_eq!(stable.observe(Some(switched)), None);
}

#[test]
fn list_reads_are_bounded_by_count_capacity_and_dump_limits() {
    let oversized = List {
        capacity: u32::MAX,
        count: u32::MAX,
        items: 1,
    };
    assert_eq!(oversized.limit(MAX_GROUPS), 64);
    assert_eq!(oversized.limit(MAX_ITEMS), 256);
    assert_eq!(
        List {
            capacity: 3,
            ..oversized
        }
        .limit(MAX_ITEMS),
        3
    );
    assert_eq!(
        List {
            count: 2,
            ..oversized
        }
        .limit(MAX_ITEMS),
        2
    );
    assert_eq!(
        List {
            items: 0,
            ..oversized
        }
        .limit(MAX_ITEMS),
        0
    );
    assert_eq!(MAX_DUMPS, 10);
}

#[test]
fn guarded_reads_reject_bad_addresses_and_copy_readable_bytes() {
    assert_eq!(read_at::<8>(0, 1), None);
    assert_eq!(read_at::<8>(usize::MAX - 3, 9), None);
    assert_eq!(read_at::<8>(1, 0), None);
    let sample = [1u8, 2, 3, 4, 5, 6, 7, 8];
    assert_eq!(read_at::<8>(sample.as_ptr() as usize, 0), Some(sample));
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}

#[test]
fn snapshot_contains_category_group_and_row_layouts_and_native_block_relative_address() {
    let base = 0x140000000usize;
    let dump = Dump {
        base,
        image_size: 0xa000000,
        dir: PathBuf::new(),
        mode: Mode::Snapshot,
        stable: Stability::default(),
        seen: Vec::new(),
    };
    let mut component = [0u8; PROVIDER_LEN + 0x80];
    let mut tab = [0u8; 0x48];
    let mut group = [0u8; 0x20];
    let mut row = [0u8; ROW_BYTES];
    let cat_ptrs = [tab.as_ptr() as usize];
    let item_ptrs = [row.as_ptr() as usize];
    let p = component.as_ptr() as usize + 0x80;
    let category = Category {
        provider: p,
        index: 3,
        live_preview: false,
    };
    put(
        &mut component,
        0,
        &(base + offsets::COMPONENT_VT).to_le_bytes(),
    );
    let provider = &mut component[0x80..];
    put(provider, 0, &(base + offsets::PROVIDER_VT0).to_le_bytes());
    put(provider, 8, &(base + offsets::PROVIDER_VT8).to_le_bytes());
    put(provider, offsets::BACKGROUND_VISIBLE, &[1]);
    put(provider, CATEGORY_INDEX, &category.index.to_le_bytes());
    put(provider, CATEGORY_LIST, &1u32.to_le_bytes());
    put(provider, CATEGORY_LIST + 4, &1u32.to_le_bytes());
    put(
        provider,
        CATEGORY_LIST + 8,
        &(cat_ptrs.as_ptr() as usize).to_le_bytes(),
    );
    put(provider, ROWS_PROVIDER + 0x218, &1u32.to_le_bytes());
    put(provider, ROWS_PROVIDER + 0x21c, &1u32.to_le_bytes());
    put(
        provider,
        ROWS_PROVIDER + 0x220,
        &(group.as_ptr() as usize).to_le_bytes(),
    );
    put(
        provider,
        ROWS_PROVIDER + 0x22c,
        &super::super::catalog::DISPLAY_TAB.to_le_bytes(),
    );
    put(&mut tab, 0, &(base + 0x61c5eb0).to_le_bytes());
    put(
        &mut tab,
        0x30,
        &super::super::catalog::DISPLAY_TAB.to_le_bytes(),
    );
    put(&mut group, 0, &1u32.to_le_bytes());
    put(&mut group, 4, &1u32.to_le_bytes());
    put(&mut group, 8, &(item_ptrs.as_ptr() as usize).to_le_bytes());
    put(&mut group, 0x10, &0x1234u32.to_le_bytes());
    put(&mut row, 0x1c, &0x9876u32.to_le_bytes());
    put(&mut row, 0x20, &0x8765u32.to_le_bytes());
    put(&mut row, 0x38, &[0, 1, 0]);
    put(&mut row, 0x50, &(p + SETTINGS_BLOCK + 0x2d8).to_le_bytes());
    let json = dump.snapshot(category).expect("readable provider layout");
    assert!(json.starts_with("{\"build_sha256_prefix\":\"e95020b2\","));
    assert!(json.contains("\"current_category_index\":3,\"focused_item_index\":0"));
    assert!(json.contains("\"tab\":\"0x8cb118f1\",\"groups_count\":1"));
    assert!(json.contains("\"vt\":\"0x61c5eb0\",\"raw_0x30_0x48\":\"f118b18c"));
    assert!(json.contains("\"groups\":[{\"name\":\"0x1234\",\"items\":["));
    assert!(
        json.contains(
            "\"name\":\"0x9876\",\"desc\":\"0x8765\",\"state38\":0,\"enabled\":1,\"b3a\":0"
        )
    );
    assert!(json.contains("\"data_block_off\":\"0x2d8\",\"raw_0x00_0x98\":"));
    assert!(json.contains("\"larp_row\":null,\"vt\":["));
    assert!(json.ends_with("}]}]}\n"));
    assert!(json.contains("\"live_preview\":false,\"bg_visible\":1,\"info_panel_visible\":0"));
    let preview = Category { live_preview: true, ..category };
    assert!(dump.snapshot(preview).is_none(), "stock writes must settle first");
    put(&mut component, 0x80 + offsets::BACKGROUND_VISIBLE, &[0]);
    std::hint::black_box(&component);
    assert!(dump.snapshot(preview).unwrap().contains(
        "\"live_preview\":true,\"bg_visible\":0,\"info_panel_visible\":0"
    ));
}

#[test]
fn an_injected_row_is_named_by_its_catalog_cell() {
    let dump = Dump {
        base: 0x140000000,
        image_size: 0xa000000,
        dir: PathBuf::new(),
        mode: Mode::Snapshot,
        stable: Stability::default(),
        seen: Vec::new(),
    };
    let id = larp_ingame_ui::SettingId::Vignette;
    let cell = super::super::catalog::cell_address(super::super::catalog::row_index(id));
    let mut row = [0u8; ROW_BYTES];
    put(&mut row, 0x50, &(cell as usize).to_le_bytes());
    let mut out = String::new();
    dump.write_row(&mut out, 0, Some(row.as_ptr() as usize), Some(&row));
    assert!(out.contains("\"larp_row\":\"Vignette\",\"vt\":[null,null,null,null]"), "{out}");
}
