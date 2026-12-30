#!/usr/bin/env python3
"""AX12/AX13 · Short MP4 recovery benchmark · 录屏恢复短基准 · 錄影復原短基準"""

import argparse
import csv
import io
import os
from pathlib import Path
import subprocess
import tempfile

# Keep the published AX12 comparison reproducible after the scanner changes.
REVISIONS = {12: ("90fb284", "fb17dbb"), 13: ("94a36a83ebeb", None)}
SOURCE = Path("crates/lumora-core/src/recording/draft.rs")
BENCH = Path("crates/lumora-core/benches/recording_recovery.rs")
CASES = 42


def build(root, rounds):
    # Compile just the scanner with the same positional file reader on both sides.
    flags = ["rustc", "--edition=2021", "-O", "-Ccodegen-units=1", "-Dwarnings"]
    for version, revision in zip(("base", "after"), REVISIONS[rounds]):
        source = (subprocess.check_output(["git", "show", f"{revision}:{SOURCE}"]).decode()
                  if revision else SOURCE.read_text())
        scanner = source[source.index("fn invalid()"):source.index("fn regular(")]
        lib = root / f"{version}-lib.rs"
        lib.write_text("pub mod recording { pub mod draft { use std::io::{self, Read, Seek, SeekFrom};\n"
                       + scanner + "}}\n")
        rlib = root / f"lib{version}.rlib"
        subprocess.run([*flags, "--crate-type=lib", "--crate-name=lumora_core", lib, "-o", rlib], check=True)
        subprocess.run([*flags, BENCH, "--extern", f"lumora_core={rlib}", "-o", root / version], check=True)


def measure(root, rounds):
    order, ends, counts = [], {}, {}
    with (root / "report.tsv").open("w", newline="") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        for run in ("forward-ab", "forward-ba", "reverse-ab", "reverse-ba"):
            versions = ("base", "after") if run.endswith("ab") else ("after", "base")
            for version in versions:
                cmd = [root / version, f"--recovery-{rounds}"]
                policy = rounds - 1 if version == "base" else rounds
                if policy < 13:
                    cmd.append(f"--expect-ax{policy}")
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
                    if index % rounds == 0:
                        seen.append(case)
                    assert case == seen[-1] and int(row["round"]) == index % rounds + 1
                    assert row["method"] == "window" and 0 < float(row["p50_us"]) <= float(row["p95_us"])
                    assert ends.setdefault(case, row["end"]) == row["end"]
                    pair = (row["reads"], row["bytes_read"])
                    assert counts.setdefault((version, case), pair) == pair
                    writer.writerow([1, run, version, *row.values()])
                assert len(set(seen)) == CASES and rows.line_num == 1 + rounds * CASES
                if not order:
                    order = seen
                assert seen == (order[::-1] if reverse else order)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ax13", action="store_true", help="AX13 vs AX12 · 对比 AX13 与 AX12 · 比較 AX13 與 AX12")
    rounds = 13 if parser.parse_args().ax13 else 12
    Path("target").mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix=f"recovery-ax{rounds}.", dir="target"))
    os.environ["TMPDIR"] = str(root.resolve())
    build(root, rounds)
    measure(root, rounds)
    print(root / "report.tsv")


if __name__ == "__main__":
    main()
