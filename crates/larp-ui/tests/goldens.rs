use larp_ui::backdrop;
use larp_ui::primitives::{FramePacket, OutputSpec};
use larp_ui::raster::render;
use larp_ui::shade::UiParams;
use larp_ui::text::{ATLAS_SIZE, TextSystem};
use larp_ui::views::{Scene, SceneState, build};
use sha2::{Digest, Sha256};

const GOLDENS_1080P: [(Scene, &str); 4] = [
    (
        Scene::LauncherHome,
        "7ae99854ba4f2b4a839f946ca1ac0de2275fce5b80b2ce5a8cb7b9f70ccd56d2",
    ),
    (
        Scene::LauncherGraphics,
        "74f7e717f70f940ebfec0a8cba0667f36f0dcb9647e7c0685f8ddc361ab2a98b",
    ),
    (
        Scene::IngameQuicksheetHud,
        "3058343e8c095cac161e56c65421f634af238d22a424721d85a49ef8637fe041",
    ),
    (
        Scene::IngameCompactHud,
        "dbe9a9d4b2f0af48e4d14565da1f2cf910073c6cb0f61995a513cf24b53a2c97",
    ),
];

fn rendered_hash(scene: Scene, width: u32, height: u32) -> String {
    let mut text = TextSystem::new();
    let mut packet = FramePacket::with_capacity();
    build(
        scene,
        &mut packet,
        &mut text,
        OutputSpec::new(width, height, 1),
        1,
        &SceneState::default(),
    )
    .unwrap();
    let bg = backdrop::for_scene(scene.is_launcher(), width, height, None);
    let image = render(
        &packet,
        &bg,
        text.atlas().pixels(),
        ATLAS_SIZE,
        UiParams::default(),
    );
    Sha256::digest(&image.rgba)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn procedural_1080p_scenes_match_their_goldens() {
    let mismatches: Vec<String> = GOLDENS_1080P
        .iter()
        .filter_map(|(scene, golden)| {
            let actual = rendered_hash(*scene, 1920, 1080);
            (actual != *golden).then(|| format!("{}: {actual}", scene.file_name()))
        })
        .collect();
    assert!(
        mismatches.is_empty(),
        "golden mismatch:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn rendering_twice_is_bit_identical() {
    assert_eq!(
        rendered_hash(Scene::IngameQuicksheetHud, 640, 360),
        rendered_hash(Scene::IngameQuicksheetHud, 640, 360)
    );
}
