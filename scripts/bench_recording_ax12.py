#!/usr/bin/env python3
"""AX12/AX13/AX14 · Short MP4 recovery benchmark · 录屏恢复短基准 · 錄影復原短基準"""

import argparse
import csv
import io
import os
from pathlib import Path
import subprocess
import tempfile

# Keep the published comparisons reproducible after the scanner changes.
REVISIONS = {12: ("90fb284", "fb17dbb"), 13: ("94a36a83ebeb", "3c67f8ce6245"), 14: ("3c67f8ce6245", None)}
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


def measure(root, rounds, report="report.tsv"):
    order, ends, counts = [], {}, {}
    with (root / report).open("w", newline="") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        for run in ("forward-ab", "forward-ba", "reverse-ab", "reverse-ba"):
            versions = ("base", "after") if run.endswith("ab") else ("after", "base")
            for version in versions:
                cmd = [root / version, f"--recovery-{rounds}"]
                policy = rounds - 1 if version == "base" else rounds
                if policy < 14:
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
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--ax13", dest="rounds", action="store_const", const=13,
                       help="AX13 vs AX12 · 对比 AX13 与 AX12 · 比較 AX13 與 AX12")
    group.add_argument("--ax14", dest="rounds", action="store_const", const=14,
                       help="AX14 vs AX13, twice · 对比 AX14 与 AX13 两次 · 比較 AX14 與 AX13 兩次")
    rounds = parser.parse_args().rounds or 12
    Path("target").mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix=f"recovery-ax{rounds}.", dir="target"))
    os.environ["TMPDIR"] = str(root.resolve())
    build(root, rounds)
    measure(root, rounds)
    print(root / "report.tsv")
    if rounds == 14:
        measure(root, rounds, "recheck.tsv")
        print(root / "recheck.tsv")


if __name__ == "__main__":
    main()
