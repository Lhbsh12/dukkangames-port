//! Regression coverage for sun-shadow tile classification contracts (`eae3498e6553afa8` and
//! `b8f3f7979d6bbc50`), now translated natively without HLSL replacements.

use std::path::Path;

#[test]
fn shadow_tile_classifiers_are_registered_for_native_translation() {
    let by_hash_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/emit/by_hash");
    let stripped = std::fs::read_to_string(by_hash_dir.join("stripped_gone.rs")).unwrap();
    let idle_lds = std::fs::read_to_string(by_hash_dir.join("idle_lds_reads.rs")).unwrap();
    let norm = |s: &str| s.replace('_', "").to_ascii_lowercase();
    let stripped_n = norm(&stripped);
    let idle_n = norm(&idle_lds);
    assert!(
        stripped_n.contains("eae3498e6553afa8"),
        "eae3498e6553afa8 missing from stripped_gone.rs"
    );
    assert!(
        idle_n.contains("eae3498e6553afa8"),
        "eae3498e6553afa8 missing from idle_lds_reads.rs"
    );
    assert!(
        stripped_n.contains("b8f3f7979d6bbc50"),
        "b8f3f7979d6bbc50 missing from stripped_gone.rs"
    );
}

/// Under padded tile-row pitches (e.g. dynamic resolution inside a wider tile buffer),
/// thread 0 of a 1024-tile workgroup can fall in the right-margin padding (`live0 == false`)
/// while hundreds of later threads wrap onto live rows. Verify group liveness covers every
/// partially-live group and stays false on completely dead trailing groups.
#[test]
fn padded_pitch_groups_with_dead_thread0_have_live_tiles() {
    fn tile_live(gid: u32, width: u32, edge_x: f32, edge_y: f32, count: u32) -> bool {
        let x = gid % width;
        let y = gid / width;
        edge_x > ((x << 4) as f32) && edge_y > ((y << 4) as f32) && gid < count
    }

    fn group_stats(group: u32, width: u32, edge_x: f32, edge_y: f32, count: u32) -> (bool, usize) {
        let base = group << 10;
        let live0 = tile_live(base, width, edge_x, edge_y, count);
        let live_tiles = (0..1024u32)
            .filter(|&t| tile_live(base + t, width, edge_x, edge_y, count))
            .count();
        (live0, live_tiles)
    }

    let (width_4k, edge_x_2224, edge_y_1248, count_4k) = (240u32, 2224.0f32, 1248.0f32, 240 * 78);
    let mut rescued_4k = Vec::new();
    for g in 0..((count_4k + 1023) / 1024) {
        let (live0, live_tiles) = group_stats(g, width_4k, edge_x_2224, edge_y_1248, count_4k);
        if !live0 && live_tiles > 0 {
            rescued_4k.push((g, live_tiles));
        }
    }
    let (g3_live0, g3_live) = group_stats(3, width_4k, edge_x_2224, edge_y_1248, count_4k);
    assert!(!g3_live0 && g3_live >= 550, "group 3: live0={g3_live0} live={g3_live}");
    let (g6_live0, g6_live) = group_stats(6, width_4k, edge_x_2224, edge_y_1248, count_4k);
    assert!(!g6_live0 && g6_live >= 550, "group 6: live0={g6_live0} live={g6_live}");
    assert!(rescued_4k.len() >= 6, "expected multiple rescued groups, got {rescued_4k:?}");
    let (dead_live0, dead_live) = group_stats(20, width_4k, edge_x_2224, edge_y_1248, count_4k);
    assert!(!dead_live0 && dead_live == 0);

    let (width_160, edge_x_1920, edge_y_1080, count_160) = (160u32, 1920.0f32, 1080.0f32, 160 * 68);
    let mut rescued_160 = Vec::new();
    for g in 0..((count_160 + 1023) / 1024) {
        let (live0, live_tiles) = group_stats(g, width_160, edge_x_1920, edge_y_1080, count_160);
        if !live0 && live_tiles > 0 {
            rescued_160.push((g, live_tiles));
        }
    }
    let (g2_live0, g2_live) = group_stats(2, width_160, edge_x_1920, edge_y_1080, count_160);
    assert!(!g2_live0 && g2_live >= 700, "group 2: live0={g2_live0} live={g2_live}");
    assert!(!rescued_160.is_empty(), "expected rescued groups for width=160 edge_x=1920");
    let (dead2_live0, dead2_live) = group_stats(12, width_160, edge_x_1920, edge_y_1080, count_160);
    assert!(!dead2_live0 && dead2_live == 0);
}
