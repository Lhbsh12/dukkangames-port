use larp_pack::{Card, identity, recipe};

#[test]
fn no_rays_is_distinct_from_dxr_capable_pack_identity() {
    let card = Card {
        nvidia: true,
        amd: false,
        lanes: 32,
        half: true,
        blackwell: false,
        rdna2: false,
        rx_9000: false,
        wine: false,
        no_rays: false,
    };
    let no_rays = Card { no_rays: true, ..card };
    assert_eq!(no_rays.to_string(), "nvidia-32+half+without-rays");
    assert_eq!("nvidia-32+half+without-rays".parse::<Card>().unwrap(), no_rays);
    assert_ne!(identity(card), identity(no_rays));
    assert_ne!(recipe(card).lines().next(), recipe(no_rays).lines().next());
}
