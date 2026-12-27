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
