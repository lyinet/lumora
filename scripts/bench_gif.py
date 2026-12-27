"""Short, serial GIF benchmark. Run from the repository root with Python + Pillow."""

import io
import subprocess
import tempfile
from pathlib import Path
from time import perf_counter_ns

from PIL import Image, ImageDraw


def fixture(case):
    # Fewer than 256 colours: compare every decoded RGB pixel exactly.
    base = Image.new("RGB", (480, 270), "#f0f2f4")
    draw = ImageDraw.Draw(base)
    draw.rectangle((0, 0, 86, 269), "#26364a")
    for i in range(15):
        y = 10 + 17 * i
        draw.rectangle((10, y, 62, y + 6), "#95aacc")
        for j in range(8):
            x = 100 + 46 * j
            draw.rectangle((x, y, x + 18 + i * j % 22, y + 6), (30 + j * 18, 40 + i * 9, 160))
    for i in range(9):
        frame = base.copy()
        draw = ImageDraw.Draw(frame)
        if case == "cursor":
            x, y = 53 + 17 * i, 197 - 8 * i
            draw.polygon([(x, y), (x + 4, y + 16), (x + 8, y + 9), (x + 15, y + 8)], fill="black", outline="white")
        elif case == "dense":
            draw.rectangle((0, 0, 479, 269), outline=(230, i * 20, 80), width=4)
        yield frame


def sample(binary, frames, raw, delta, expected):
    codec_ns = 0
    args = [binary] + (["--delta"] if delta else [])
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        proc.stdin.write(raw)
        proc.stdin.flush()
        while True:
            line = proc.stdout.readline().split()
            if line[0] == b"done":
                rust_ns = int(line[1])
                assert (line[2] == b"true") == expected
                break
            i, x, y, w, h = map(int, line)
            frame = frames[i]
            start = perf_counter_ns()
            if (w, h) != frame.size:
                frame = frame.crop((x, y, x + w, y + h))
            buf = io.BytesIO()
            frame.save(buf, format="GIF", optimize=False)
            data = buf.getvalue()
            codec_ns += perf_counter_ns() - start
            proc.stdin.write(len(data).to_bytes(4, "little") + data)
            proc.stdin.flush()
        gif = proc.stdout.read()
    assert proc.returncode == 0
    with Image.open(io.BytesIO(gif)) as result:
        assert result.n_frames == len(frames) and result.info["loop"] == 0
        for i, frame in enumerate(frames):
            result.seek(i)
            assert result.info["duration"] == (70, 60, 70)[i % 3]
            assert result.size == frame.size and result.convert("RGB").tobytes() == frame.tobytes()
    return len(gif), rust_ns + codec_ns, rust_ns, codec_ns


def main():
    Path("target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir="target") as directory:
        binary = Path(directory) / "gif"
        subprocess.run(["rustc", "--edition=2021", "-O", "-Ccodegen-units=1", "scripts/bench_gif.rs", "-o", binary],
                       check=True)
        print("pair\tcase\tpath\tbytes\tns\trust_ns\tcodec_ns")
        for case in ("paused", "cursor", "dense"):
            frames = list(fixture(case))
            raw = b"".join(frame.convert("RGBA").tobytes("raw", "BGRA") for frame in frames)
            for pair in range(6):
                for delta in ((True, False) if pair % 2 == 0 else (False, True)):
                    result = sample(binary, frames, raw, delta, delta and case != "dense")
                    if pair:
                        print(pair, case, "auto" if delta else "full", *result, sep="\t")


if __name__ == "__main__":
    main()
