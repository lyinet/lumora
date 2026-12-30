#!/usr/bin/env python3
"""AW12 / AW13 · Short encoder replay · 编码背压短回放 · 編碼背壓短重播"""

import argparse
import csv
import io
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile

from bench_recording_as11 import BENCH, CAPTURE, RETRY, handle_driver

BASES = {12: "beda1bf", 13: "b3b0222bd8e6"}
ROUNDS = 12
CASES = ("steady", "alternating", "jitter", "blocked", "blocked_lag", "overdue",
         "direct", "resume", "drain", "cutoff", "burst", "recovery", "unclaimed",
         "cancel", "pair", "blocked_pair", "reset", "reuse", "coalesce")
POLICIES = ("shifted", "latest")
LAYOUTS = ("bench", "handle")


def build(dest, base=BASES[12]):
    driver = (CAPTURE / BENCH).read_text()
    for version in "AB":
        root = dest / version
        (root / RETRY).parent.mkdir(parents=True)
        (root / BENCH).parent.mkdir()
        source = (subprocess.check_output(["git", "show", f"{base}:{CAPTURE / RETRY}"])
                  if version == "A" else (CAPTURE / RETRY).read_bytes())
        (root / RETRY).write_bytes(source)
        for layout, code in zip(LAYOUTS, (driver, handle_driver(driver))):
            path = BENCH.with_name(layout + ".rs")
            (root / path).write_text(code)
            subprocess.run(["rustc", "--edition=2021", "-O", "-Ccodegen-units=1", "-Dwarnings",
                            path, "-o", layout], cwd=root, check=True)


def replay(binary, reverse, log, counts):
    cmd = [binary, "--encoding-12"]
    if reverse:
        cmd.append("--reverse")
    data = subprocess.check_output(cmd)
    log.write_bytes(data)
    rows = list(csv.DictReader(io.StringIO(data.decode()), delimiter="\t"))
    assert len(rows) == ROUNDS * len(CASES) * len(POLICIES)
    cases = CASES[::-1] if reverse else CASES
    policies = POLICIES[::-1] if reverse else POLICIES
    samples = {}
    for index, row in enumerate(rows):
        group, p = divmod(index, len(policies))
        case, r = divmod(group, ROUNDS)
        key = row["case"], row["policy"]
        assert key == (cases[case], policies[p]) and int(row["round"]) == r + 1
        values = tuple(int(row[k]) for k in ("fps", "clips", "frames", "written", "probes", "held_us"))
        assert values[:3] == (60, 128, 128)
        assert counts.setdefault(key, values) == values, (binary, key, values)
        samples.setdefault(key, []).append(int(row["elapsed_us"]))
    return samples


def measure(dest, version_number=12):
    counts, pairs = {}, {}
    for layout in LAYOUTS:
        for version in "AB":
            replay(dest / version / layout, False, dest / f"{layout}-{version}.warm", counts)
    with (dest / f"encoding-{version_number}.tsv").open("w") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        writer.writerow("run layout direction order case policy fps clips frames written probes held_us".split()
                        + [f"{v}_{i}_us" for v in ("base", "after") for i in range(1, ROUNDS + 1)])
        for run in (1, 2):
            for layout in LAYOUTS:
                for direction in ("forward", "reverse"):
                    for order in (("AB", "BA") if run == 1 else ("BA", "AB")):
                        ab = {}
                        for v in order:
                            log = dest / f"{run}-{layout}-{direction}-{order}-{v}.tsv"
                            ab[v] = replay(dest / v / layout, direction == "reverse", log, counts)
                        for key in ab["A"]:
                            a, b = (ab[v][key] for v in "AB")
                            writer.writerow([run, layout, direction, order, *key, *counts[key], *a, *b])
                            pairs.setdefault((layout, *key), []).append((a, b))
    for case in CASES:
        cells = []
        for layout in LAYOUTS:
            times = pairs[layout, case, "latest"]
            a, b = [median(t for pair in times for t in pair[i]) for i in (0, 1)]
            wins = sum(median(y) < median(x) for x, y in times)
            cells.append(f"{a:g} → {b:g} ({1 - b/a:+.2%}, {wins}/{len(times)})")
        print(f"| `{case}` | {cells[0]} | {cells[1]} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--aw13", action="store_true",
                        help="AW13 baseline · 第十三轮基线 · 第十三輪基準")
    version_number = 13 if parser.parse_args().aw13 else 12
    os.chdir(Path(__file__).resolve().parents[1])
    cpus = os.sched_getaffinity(0)
    cpu = 1 if 1 in cpus else min(cpus)
    os.sched_setaffinity(0, {cpu})
    Path("target").mkdir(exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"encoding-aw{version_number}.", dir="target"))
    os.environ["TMPDIR"] = str(directory.resolve())
    print(directory, "CPU", cpu, flush=True)
    build(directory, BASES[version_number])
    measure(directory, version_number)
