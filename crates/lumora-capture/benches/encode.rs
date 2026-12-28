//! cargo bench --locked -j 1 -p lumora-capture --bench encode
//! Append `-- --fast` for portable fast PNG only, including near-identical rows.
//! Synthetic inputs only. Measure encoding, including pixel conversion,
//! separately from fixture generation, validation and file I/O.

use std::hint::black_box;
use std::io::Cursor;
use std::time::Instant;

#[path = "../src/image/fast_png.rs"]
mod fast_png;

const W: usize = 960;
const H: usize = 540;
const SCALE: f64 = 2.0;

fn fixture(detail: bool) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(W * H * 4);
    let mut seed = 73u32;
    for y in 0..H {
        for x in 0..W {
            let rgb = if detail {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (seed >> 27) as u8;
                [(x * 220 / W) as u8 + n, (y * 220 / H) as u8 + n, 185 + n]
            } else if x < 184 {
                [33, 46, 66]
            } else if y < 54 || y % 54 == 0 {
                [208, 222, 239]
            } else if x > 212 && x < 540 + (y / 54) * 27 && x % 11 < 7 && (21..32).contains(&(y % 54)) {
                [24, 49, 85]
            } else {
                [247, 249, 252]
            };
            pixels.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
        }
    }
    pixels
}

fn measure(name: &str, encode: impl Fn() -> Vec<u8>, check: impl Fn(&[u8])) {
    let bench = std::env::args().any(|a| a == "--bench");
    let samples = if bench { 9 } else { 1 };
    let mut times = Vec::with_capacity(samples);
    let first = encode();
    check(&first);
    for _ in 0..samples {
        let start = Instant::now();
        let bytes = black_box(encode());
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(bytes.len(), first.len());
        check(&bytes);
    }
    times.sort_by(f64::total_cmp);
    println!("{name}\t{samples}\t{:.6}\t{:.6}\t{}", times[samples / 2], times[samples - 1], first.len());
}

fn check_png(bytes: &[u8], input: &[u8]) {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height), (W as u32, H as u32));
    let dims = info.pixel_dims.unwrap();
    assert_eq!((dims.unit, dims.xppu, dims.yppu), (png::Unit::Meter, 5669, 5669));
    assert!(info.srgb.is_some());
    let mut rgb = vec![0; W * H * 3];
    let frame = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(frame.color_type, png::ColorType::Rgb);
    assert!(rgb.chunks_exact(3).zip(input.chunks_exact(4)).all(|(p, q)| p == [q[2], q[1], q[0]]));
}

// Same raster copy, DPI and colour tags. The portable control uses png's
// default adaptive filter and compression. It is not Apple's ImageIO.
fn balanced(input: &[u8]) -> Vec<u8> {
    let mut rgb = input.to_vec();
    for i in 0..W * H {
        let [b, g, r, _] = rgb[i * 4..i * 4 + 4].try_into().unwrap();
        rgb[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
    }
    rgb.truncate(W * H * 3);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, W as u32, H as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Balanced);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    encoder.set_pixel_dims(Some(png::PixelDimensions { xppu: 5669, yppu: 5669, unit: png::Unit::Meter }));
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rgb).unwrap();
    writer.finish().unwrap();
    out
}

// Same in-memory ImageIO path as 5399b50, including the final CFData copy.
#[cfg(target_os = "macos")]
fn image_io_png(img: &objc2_core_graphics::CGImage) -> Vec<u8> {
    use objc2_core_foundation::{CFDictionary, CFMutableData, CFNumber, CFString, CFType};
    use objc2_image_io::{kCGImagePropertyDPIHeight, kCGImagePropertyDPIWidth, CGImageDestination};

    let data = CFMutableData::new(None, 0).unwrap();
    let png = CFString::from_static_str("public.png");
    let dpi = CFNumber::new_f64(72.0 * SCALE);
    // SAFETY: valid ImageIO destination, static CFString keys and CFNumber DPI.
    unsafe {
        let dest = CGImageDestination::with_data(&data, &png, 1, None).unwrap();
        let keys = [kCGImagePropertyDPIWidth, kCGImagePropertyDPIHeight];
        let props = CFDictionary::<CFString, CFType>::from_slices(&keys, &[&dpi, &dpi]);
        dest.add_image(img, Some(props.as_opaque()));
        assert!(dest.finalize());
    }
    data.to_vec()
}

#[cfg(target_os = "macos")]
fn native(scene: &str, input: &[u8]) {
    use lumora_capture::image;
    use objc2::rc::autoreleasepool;

    let img = image::from_bgra(W, H, input).unwrap();
    let decode = |bytes: &[u8]| {
        let decoded = image::decode_image(bytes).unwrap();
        assert_eq!(image::pixel_size(&decoded), (W, H));
        image::try_bgra_pixels(&decoded).unwrap().2
    };
    measure(
        &format!("{scene}_png_imageio"),
        || autoreleasepool(|_| image_io_png(black_box(&img))),
        |bytes| assert!(decode(bytes) == input),
    );
    measure(
        &format!("{scene}_png_native"),
        || autoreleasepool(|_| image::png_bytes(black_box(&img), SCALE).unwrap()),
        |bytes| assert!(decode(bytes) == input),
    );
    measure(
        &format!("{scene}_jpeg_native_q90"),
        || autoreleasepool(|_| image::jpeg_bytes(black_box(&img), SCALE, 90).unwrap()),
        |bytes| {
            assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
            let error: u64 = decode(bytes).iter().zip(input).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
            assert!(error < (W * H * 3 * 12) as u64);
        },
    );
}

fn fast(scene: &str, input: &[u8]) {
    measure(
        &format!("{scene}_png_fast"),
        || fast_png::encode(W, H, black_box(input).to_vec(), SCALE).unwrap(),
        |bytes| check_png(bytes, input),
    );
}

fn main() {
    let fast_only = std::env::args().any(|arg| arg == "--fast");
    println!("metric\tsamples\tp50_ms\tp95_ms\tbytes");
    for (scene, detail) in [("ui", false), ("detail", true)] {
        let pixels = fixture(detail);
        if !fast_only {
            measure(
                &format!("{scene}_png_balanced"),
                || balanced(black_box(&pixels)),
                |bytes| check_png(bytes, &pixels),
            );
        }
        fast(scene, &pixels);
        #[cfg(target_os = "macos")]
        if !fast_only {
            native(scene, &pixels);
        }
    }
    if fast_only {
        // Force a full comparison on otherwise identical adjacent rows.
        let mut pixels = fixture(false);
        for (y, row) in pixels.chunks_exact_mut(W * 4).enumerate() {
            row[W * 4 - 2] = y as u8;
        }
        fast("near", &pixels);
    }
}
