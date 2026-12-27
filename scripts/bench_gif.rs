//! Sequential driver for bench_gif.py. Use exactly the production block writer
//! on both sides. The control always requests full frames from the same codec.
#[path = "../crates/lumora-capture/src/gif_delta.rs"]
mod gif_delta;

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let screen = gif_delta::Rect::screen(480, 270).unwrap();
    let delays = [7, 6, 7, 7, 6, 7, 7, 6, 7];
    let stride = screen.width * screen.height * 4;
    let mut raw = vec![0; stride * delays.len()];
    input.read_exact(&mut raw)?;
    let mut outside = Duration::ZERO;
    let mut compress = |i: usize, r: gif_delta::Rect| {
        // Python times only crop + GIF compression. Exclude pipe transfers.
        let start = Instant::now();
        writeln!(output, "{i} {} {} {} {}", r.x, r.y, r.width, r.height).unwrap();
        output.flush().unwrap();
        let mut size = [0; 4];
        input.read_exact(&mut size).unwrap();
        let mut bytes = vec![0; u32::from_le_bytes(size) as usize];
        input.read_exact(&mut bytes).unwrap();
        outside += start.elapsed();
        Some(bytes)
    };
    let delta = std::env::args().any(|s| s == "--delta");
    let start = Instant::now();
    let mut gif = Vec::new();
    let used = delta
        && gif_delta::encode(
            &delays,
            Ok::<_, ()>,
            |&i| Some((screen.width, screen.height, raw[i * stride..(i + 1) * stride].to_vec())),
            |&i, r| compress(i, r),
            |_, block| {
                gif.extend_from_slice(block);
                Ok(())
            },
        )
        .unwrap();
    if !used {
        gif.clear();
        for (i, &delay) in delays.iter().enumerate() {
            assert!(gif_delta::append(&mut gif, i == 0, Some(screen), delay as u16, |r| compress(i, r)));
        }
        gif.push(0x3b);
    }
    let ns = (start.elapsed() - outside).as_nanos();
    writeln!(output, "done {ns} {used}")?;
    output.write_all(&gif)
}
