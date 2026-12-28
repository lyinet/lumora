//! Exercise the same encoder on hosts without Core Graphics.
#[path = "../src/image/fast_png.rs"]
mod fast_png;

use std::io::Cursor;

#[test]
fn odd_rows_preserve_rgb_order_srgb_and_retina_density() {
    for (scale, ppm) in [(0.5, 2835), (1.0, 2835), (1.5, 4252), (2.0, 5669), (4.0, 11339)] {
        for (w, h) in [(1, 1), (1, 7), (7, 1), (33, 65)] {
            let pixels: Vec<_> = (0..w * h).flat_map(|i| [i as u8, 13, (i * 19) as u8, 255]).collect();
            let expected: Vec<_> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
            let bytes = fast_png::encode(w, h, pixels, scale).unwrap();
            let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
            let info = decoder.info();
            assert_eq!((info.width, info.height), (w as u32, h as u32));
            assert_eq!(info.srgb, Some(png::SrgbRenderingIntent::Perceptual));
            let dims = info.pixel_dims.unwrap();
            assert_eq!((dims.xppu, dims.yppu, dims.unit), (ppm, ppm, png::Unit::Meter));
            let mut actual = vec![0; expected.len()];
            let frame = decoder.next_frame(&mut actual).unwrap();
            assert_eq!((frame.color_type, frame.bit_depth), (png::ColorType::Rgb, png::BitDepth::Eight));
            assert_eq!(actual, expected);
        }
    }
}

#[test]
fn repeated_rows_and_last_pixel_changes_survive_block_boundaries() {
    for w in [1, 2, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
        let mut pixels = Vec::new();
        for last in [0, 0, 0, 1, 2, 2, 3, 0, 0] {
            for x in 0..w {
                pixels.extend_from_slice(&[x as u8, 255 - x as u8, if x + 1 == w { last } else { 99 }, 255]);
            }
        }
        let expected: Vec<_> = pixels.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let bytes = fast_png::encode(w, 9, pixels, 2.0).unwrap();
        let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut actual = vec![0; expected.len()];
        decoder.next_frame(&mut actual).unwrap();
        assert_eq!(actual, expected, "width {w}");
    }
}

#[test]
fn alpha_only_changes_in_repeated_rows_always_decline() {
    // Two whole blocks and one trailing pixel. Exercise every alpha byte
    // before, inside and after a run of otherwise identical rows.
    let (w, h) = (33, 5);
    for index in 0..w * h {
        for alpha in [0, 127, 254] {
            let mut pixels = [0, 0, 0, 255].repeat(w * h);
            pixels[index * 4 + 3] = alpha;
            assert!(fast_png::encode(w, h, pixels, 1.0).is_none(), "index {index}, alpha {alpha}");
        }
    }
    let transparent = [0, 0, 0, 254].repeat(w * h);
    assert!(fast_png::encode(w, h, transparent, 1.0).is_none());
}

#[test]
fn alpha_at_any_position_requests_image_io() {
    for index in [0, 4, 8] {
        for alpha in [0, 1, 128, 254] {
            let mut pixels = vec![255; 36];
            pixels[index * 4..index * 4 + 4].copy_from_slice(&[0, 0, 0, alpha]);
            assert!(fast_png::encode(3, 3, pixels, 2.0).is_none());
        }
    }
}

#[test]
fn invalid_dimensions_scales_and_lengths_decline_before_packing() {
    assert!(fast_png::eligible(4096, 2160, 2.0));
    for (w, h) in [(0, 1), (1, 0), (4096, 2161), (usize::MAX, 1), (usize::MAX, 2)] {
        assert!(!fast_png::eligible(w, h, 1.0));
        assert!(fast_png::encode(w, h, vec![], 1.0).is_none());
    }
    for scale in [f64::NAN, f64::INFINITY, 4.1] {
        assert!(!fast_png::eligible(1, 1, scale));
    }
    for len in [0, 3, 5, 8] {
        assert!(fast_png::encode(1, 1, vec![255; len], 1.0).is_none());
    }
}
