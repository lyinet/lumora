//! Stream composited sRGB rows. No second full-length bitmap.
use lumora_core::history::{collage, long_image::Composition, watermark};
use png::{BitDepth, ColorType, Encoder, Filter, SrgbRenderingIntent};
use std::fs::File;
use std::io::{self, BufWriter, Write};

pub fn write_long_png(image: &Composition, file: &mut File) -> io::Result<()> {
    write_png(file, image.dimensions(), ColorType::Rgb, |stream| image.write_rgb(stream))
}

pub fn write_collage_png(image: &collage::Composition, file: &mut File) -> io::Result<()> {
    write_png(file, image.dimensions(), ColorType::Rgb, |stream| image.write_rgb(stream))
}

pub fn write_watermark_png(image: &watermark::Composition, file: &mut File) -> io::Result<()> {
    write_png(file, image.dimensions(), ColorType::Rgba, |stream| image.write_rgba(stream))
}

fn write_png(
    file: &mut File,
    (width, height): (u32, u32),
    color: ColorType,
    rows: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let mut output = BufWriter::new(file);
    let mut encoder = Encoder::new(&mut output, width, height);
    encoder.set_color(color);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_source_srgb(SrgbRenderingIntent::Perceptual);
    encoder.set_filter(Filter::Up);
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    rows(&mut stream)?;
    stream.finish()?;
    writer.finish()?;
    output.flush()
}
