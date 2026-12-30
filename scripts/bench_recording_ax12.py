#!/usr/bin/env python3
"""AX12 · Short MP4 recovery benchmark · 录屏恢复短基准 · 錄影復原短基準"""

import csv
import io
import os
from pathlib import Path
import subprocess
import tempfile

BASE = "90fb284"
SOURCE = Path("crates/lumora-core/src/recording/draft.rs")
BENCH = Path("crates/lumora-core/benches/recording_recovery.rs")
ROUNDS = 12
CASES = 42


def build(root):
    # Compile just the scanner with the same positional file reader on both sides.
    flags = ["rustc", "--edition=2021", "-O", "-Ccodegen-units=1", "-Dwarnings"]
    for version in ("base", "after"):
        source = (subprocess.check_output(["git", "show", f"{BASE}:{SOURCE}"]).decode()
                  if version == "base" else SOURCE.read_text())
        scanner = source[source.index("fn invalid()"):source.index("fn regular(")]
        lib = root / f"{version}-lib.rs"
        lib.write_text("pub mod recording { pub mod draft { use std::io::{self, Read, Seek, SeekFrom};\n"
                       + scanner + "}}\n")
        rlib = root / f"lib{version}.rlib"
        subprocess.run([*flags, "--crate-type=lib", "--crate-name=lumora_core", lib, "-o", rlib], check=True)
        subprocess.run([*flags, BENCH, "--extern", f"lumora_core={rlib}", "-o", root / version], check=True)


def measure(root):
    order, ends, counts = [], {}, {}
    with (root / "report.tsv").open("w", newline="") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        for run in ("forward-ab", "forward-ba", "reverse-ab", "reverse-ba"):
            versions = ("base", "after") if run.endswith("ab") else ("after", "base")
            for version in versions:
                cmd = [root / version, "--recovery-12"]
                if version == "base":
                    cmd.append("--expect-ax11")
                reverse = run.startswith("reverse")
                if reverse:
                    cmd.append("--reverse")
                data = subprocess.check_output(cmd).decode()
                rows = csv.DictReader(io.StringIO(data), delimiter="\t")
                if not order:
                    writer.writerow(["build", "run", "version", *rows.fieldnames])
                seen = []
                for index, row in enumerate(rows):
                    case = row["case"]
                    if index % ROUNDS == 0:
                        seen.append(case)
                    assert case == seen[-1] and int(row["round"]) == index % ROUNDS + 1
                    assert row["method"] == "window" and 0 < float(row["p50_us"]) <= float(row["p95_us"])
                    assert ends.setdefault(case, row["end"]) == row["end"]
                    pair = (row["reads"], row["bytes_read"])
                    assert counts.setdefault((version, case), pair) == pair
                    writer.writerow([1, run, version, *row.values()])
                assert len(set(seen)) == CASES and rows.line_num == 1 + ROUNDS * CASES
                if not order:
                    order = seen
                assert seen == (order[::-1] if reverse else order)


def main():
    Path("target").mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="recovery-ax12.", dir="target"))
    os.environ["TMPDIR"] = str(root.resolve())
    build(root)
    measure(root)
    print(root / "report.tsv")


if __name__ == "__main__":
    main()
