//! Broken numbers and texels, the masks, and the plain picture, on the card.
use super::super::testgpu::{Gpu, committed};
use super::super::textures::Textures;
use super::*;

const SIZE: [u32; 2] = [32, 16];
const PITCH: u32 = 256;

#[test]
fn numbers_that_are_none_become_harmless_ones() {
    let bad = Numbers { jitter: [f32::NAN, 0.25], vectors_scale: [0.0, f32::INFINITY], milliseconds: -1.0, before_exposure: f32::NAN };
    assert_eq!(bad.sound(), Numbers { jitter: [0.0, 0.25], vectors_scale: [1.0, 1.0], milliseconds: 16.667, before_exposure: 1.0 });
    let good = Numbers { jitter: [-0.5, 0.25], vectors_scale: [-1.0, 2.0], milliseconds: 0.0, before_exposure: 0.25 };
    assert_eq!(good.sound(), good);
}

#[test]
fn whose_mask_counts_goes_by_the_variable() {
    let of = |value| {
        let masks = Masks::of(value);
        (masks.wants(), masks.by_brightness())
    };
    assert_eq!(["", "auto", " OFF ", "title", "fallback"].map(of), [([true; 2], true), ([true; 2], true), ([false; 2], false), ([true, false], false), ([false; 2], true)]);
    assert!([None, Some(""), Some("1")].into_iter().all(unless_off) && !["0", " Off", "false", "no"].into_iter().any(|v| unless_off(Some(v))));
}

fn made(all: &Textures, object: usize, format: u32) -> Arc<Tex> {
    all.of(object, &[3, 0, 0, 0, SIZE[0], 0, SIZE[1], 1 | 1 << 16, format, 1, 0, 0, 5, 0]).unwrap()
}

fn fill<const N: usize>(gpu: &Gpu, tex: &ID3D12Resource, format: DXGI_FORMAT, texel: impl Fn(u32, u32) -> [u8; N]) {
    let mut rows = vec![0u8; (PITCH * SIZE[1]) as usize];
    for y in 0..SIZE[1] {
        for x in 0..SIZE[0] {
            let at = (y * PITCH) as usize + x as usize * N;
            rows[at..at + N].copy_from_slice(&texel(x, y));
        }
    }
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, rows.len() as u64, D3D12_RESOURCE_FLAG_NONE);
    gpu.write_buffer(&buffer, 0, &rows);
    gpu.copy_rows(tex, &buffer, format, SIZE, PITCH, true);
}

fn read(gpu: &Gpu, tex: &ID3D12Resource, format: DXGI_FORMAT) -> Vec<u8> {
    let buffer = committed(&gpu.device, D3D12_HEAP_TYPE_DEFAULT, (PITCH * SIZE[1]).into(), D3D12_RESOURCE_FLAG_NONE);
    gpu.copy_rows(tex, &buffer, format, SIZE, PITCH, false);
    gpu.read_buffer(&buffer, 0, (PITCH * SIZE[1]).into())
}

const ONE: u16 = 0x3c00;
const TWO: u16 = 0x4000;
const NONE: u16 = 0x7e00;
const ENDLESS: u16 = 0x7c00;

fn four(v: [u16; 4]) -> [u8; 8] {
    let mut bytes = [0; 8];
    bytes.chunks_exact_mut(2).zip(v).for_each(|(b, v)| b.copy_from_slice(&v.to_le_bytes()));
    bytes
}

#[test]
fn a_broken_texel_takes_those_around_it_and_a_broken_movement_is_none() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (color, vectors) = (made(&all, 0x100, 10), made(&all, 0x200, 34));
    // One broken among ones with a single bright one beside it, one below nought, and a whole broken corner.
    let texel = |x, y| match (x, y) {
        (10, 8) => four([NONE, ONE, ONE, ONE]),
        (11, 8) => four([TWO, TWO, TWO, ONE]),
        (20, 8) => four([0xbc00, ONE, ONE, ONE]),
        (24.., 0..8) => four([ENDLESS; 4]),
        _ => four([ONE; 4]),
    };
    fill(&gpu, &color.resource, DXGI_FORMAT_R16G16B16A16_FLOAT, texel);
    fill(&gpu, &vectors.resource, DXGI_FORMAT_R16G16_FLOAT, |x, _| if x == 3 { [0, 0x7e, 0, 0xbc] } else { [0, 0xbc, 0, 0x3c] });
    for fills in [true, false] {
        let mut copies = [None, None];
        gpu.run(|l| copies = clean_with(&gpu.device, l, [(&color, SIZE), (&vectors, SIZE)], fills));
        let [Some(clean), Some(moved)] = copies else { panic!("no copies") };
        let (clean, moved) = (read(&gpu, &clean, DXGI_FORMAT_R16G16B16A16_FLOAT), read(&gpu, &moved, DXGI_FORMAT_R16G16_FLOAT));
        let at = |x: u32, y: u32| -> [u16; 3] { std::array::from_fn(|i| u16::from_le_bytes([clean[(y * PITCH + 8 * x) as usize + 2 * i], clean[(y * PITCH + 8 * x) as usize + 2 * i + 1]])) };
        assert_eq!(at(10, 8), if fills { [ONE; 3] } else { [0, ONE, ONE] });
        assert_eq!((at(11, 8), at(20, 8), at(5, 5)), ([TWO; 3], [0, ONE, ONE], [ONE; 3]));
        // (Too far inside for the ones around it.)
        assert_eq!((at(31, 0), at(24, 4)), ([0; 3], if fills { [ONE; 3] } else { [0; 3] }));
        assert_eq!((&moved[12..16], &moved[16..20]), (&[0, 0, 0, 0xbc][..], &[0, 0xbc, 0, 0x3c][..]));
    }
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}

#[test]
fn two_masks_become_one_and_a_plain_picture_is_as_large_as_it_is_wanted() {
    let Some(gpu) = Gpu::get() else { return };
    let all = Textures::new(&gpu.device).unwrap();
    let (light, through) = (made(&all, 0x100, 61), made(&all, 0x200, 61));
    fill(&gpu, &light.resource, DXGI_FORMAT_R8_UNORM, |x, _| [if x < 4 { 200 } else { 100 }]);
    fill(&gpu, &through.resource, DXGI_FORMAT_R8_UNORM, |_, y| [if y < 4 { 200 } else { 0 }]);
    let mut both = None;
    gpu.run(|l| both = mask(&gpu.device, l, Some(&light), &through, SIZE));
    let bytes = read(&gpu, &both.unwrap(), DXGI_FORMAT_R8_UNORM);
    let at = |x: u32, y: u32| bytes[(y * PITCH + x) as usize];
    assert_eq!([at(0, 8), at(8, 0), at(8, 8)], [255, 255, 0]);
    // The corner of 16x8, twice as large.
    let color = made(&all, 0x300, 10);
    fill(&gpu, &color.resource, DXGI_FORMAT_R16G16B16A16_FLOAT, |x, y| if x < 8 && y < 8 { four([ONE; 4]) } else { four([TWO, NONE, TWO, ONE]) });
    let out = texture(&gpu.device, SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT).unwrap();
    gpu.run(|l| {
        turn(l, &out, Is::Home, Is::Written);
        assert!(large(&gpu.device, l, &color, (&out, DXGI_FORMAT_R16G16B16A16_FLOAT), [16, 8], SIZE));
        turn(l, &out, Is::Written, Is::Home);
    });
    let bytes = read(&gpu, &out, DXGI_FORMAT_R16G16B16A16_FLOAT);
    let at = |x: u32, y: u32| -> [u16; 2] { std::array::from_fn(|i| u16::from_le_bytes([bytes[(y * PITCH + 8 * x) as usize + 2 * i], bytes[(y * PITCH + 8 * x) as usize + 2 * i + 1]])) };
    assert_eq!([at(0, 0), at(12, 15), at(31, 15)], [[ONE; 2], [ONE; 2], [TWO, 0]]);
    assert!(gpu.complaints().is_empty(), "{:?}", gpu.complaints());
}
