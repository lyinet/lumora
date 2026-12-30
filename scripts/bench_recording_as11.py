#!/usr/bin/env python3
"""AS11–AS15 · Short recording replay · 录屏丢帧短回放 · 錄影掉格短重播"""

import argparse
import csv
import io
import itertools
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile

CAPTURE = Path("crates/lumora-capture")
RETRY = Path("src/recorder/video_retry.rs")
BENCH = Path("benches/recording_backpressure.rs")
BASES = {11: "2dc0a66", 12: "c40a6bc", 13: "f12bfa3", 14: "HEAD", 15: "c1ce24ee3df5"}
MODELS = ("recording_backpressure", "handle")
POLICIES = ("fixed", "latest")
CASES = ("ready", "pair", "fast", "blocked_pair")


def handle_driver(source):
    # AS10's pointer-sized sample model. Only the latest id and
    # readiness are observed, even when replacement briefly retains two handles.
    start = source.index("struct Frame {")
    end = source.index("\n}", start) + 2
    source = source[:start] + "type Frame = Rc<std::cell::Cell<(u32, Duration)>>;" + source[end:]
    for old, new in [
        ("let marker = Rc::new(());", "let marker = Frame::default();"),
        ("let frame = Frame { id, ready: now + stall, _handle: marker.clone() };",
         "marker.set((id, now + stall)); let frame = marker.clone();"),
        ("frame.id", "frame.get().0"),
        ("frame.ready", "frame.get().1"),
    ]:
        assert old in source, old
        source = source.replace(old, new)
    return source


def build(dest, rounds, absolute_paths=False):
    driver = (CAPTURE / BENCH).read_text()
    for version in "AB":
        root = dest / version
        (root / RETRY).parent.mkdir(parents=True)
        (root / BENCH).parent.mkdir()
        if version == "A" or rounds == 15:
            code = subprocess.check_output(["git", "show", f"{BASES[rounds]}:{CAPTURE / RETRY}"])
        else:
            code = (CAPTURE / RETRY).read_bytes()
        (root / RETRY).write_bytes(code)
        if rounds == 15 and version == "B":
            # Reproduce the isolated candidate even after a rollback.
            subprocess.run(["git", "apply", "-p3", f"--directory={os.path.relpath(root)}",
                            "docs/performance-recording-frames-15.patch"], check=True)
        for model, source in zip(MODELS, (driver, handle_driver(driver))):
            # Keep the temporary path out of both builds' source locations.
            path = BENCH.with_name(model + ".rs")
            (root / path).write_text(source)
            if absolute_paths:
                path = (root / path).resolve()
            subprocess.run(["rustc", "--edition=2021", "-O", "-C", "codegen-units=1",
                            "-C", "target-cpu=native", "-D", "warnings", path, "-o", model], cwd=root, check=True)


def replay(dest, rounds, run, model, first, order, version, reference):
    cmd = [dest / version / model, f"--frames-{rounds}"]
    if first == "latest":
        cmd.append("--reverse")
    data = subprocess.check_output(cmd)
    (dest / f"{run}-{model}-{first}-{order}-{version}.tsv").write_bytes(data)
    if (run, model, first, order, version) == (1, MODELS[0], "fixed", "AB", "B"):
        (dest / f"frames-{rounds}.tsv").write_bytes(data)
    rows = list(csv.DictReader(io.StringIO(data.decode()), delimiter="\t"))
    assert len(rows) == rounds * 16
    samples = {}
    for i, row in enumerate(rows):
        key = row["policy"], row["case"], row["fps"]
        assert int(row["round"]) == i // 16 + 1
        assert (key[0] == first) == ((i // 16 + i) % 2 == 0)
        assert key[0] in POLICIES and key[1:] == (CASES[i // 2 % 4], ("30", "60")[i // 8 % 2])
        assert (row["clips"], row["frames"]) == ("128", "255")
        assert int(row["written"]) + int(row["dropped"]) == 128 * 255
        counts = {k: v for k, v in row.items() if k not in ("round", "elapsed_us")}
        assert counts == reference.setdefault(key, counts)
        samples.setdefault(key, []).append(int(row["elapsed_us"]))
    return samples


def measure(dest, rounds):
    reference, totals = {}, {}
    with (dest / f"frames-{rounds}-ab.tsv").open("w") as out:
        writer = csv.writer(out, delimiter="\t", lineterminator="\n")
        writer.writerow("run model first order policy case fps base_us after_us".split())
        for run, model, first, order in itertools.product(range(1, 4), MODELS, POLICIES, ("AB", "BA")):
            pair = {}
            for version in order:
                pair[version] = replay(dest, rounds, run, model, first, order, version, reference)
            for key in pair["A"]:
                times = [pair[v][key] for v in "AB"]
                writer.writerow([run, model, first, order, *key, *[",".join(map(str, x)) for x in times]])
                totals.setdefault((model, *key), []).extend(zip(*times))
    print("model policy case fps A_us B_us 1-B/A B<A n")
    for key, pairs in sorted(totals.items()):
        a, b = map(median, zip(*pairs))
        print(*key, a, b, f"{1 - b / a:+.2%}", sum(y < x for x, y in pairs), len(pairs))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    passes = parser.add_mutually_exclusive_group()
    parser.set_defaults(rounds=11)
    passes.add_argument("--as12", dest="rounds", action="store_const", const=12,
                        help="12 rounds vs c40a6bc · 对照 c40a6bc 跑十二轮 · 對照 c40a6bc 跑十二輪")
    passes.add_argument("--as13", dest="rounds", action="store_const", const=13,
                        help="13 rounds vs f12bfa3 · 对照 f12bfa3 跑十三轮 · 對照 f12bfa3 跑十三輪")
    passes.add_argument("--as14", dest="rounds", action="store_const", const=14,
                        help="14 rounds vs HEAD · 对照 HEAD 跑十四轮 · 對照 HEAD 跑十四輪")
    passes.add_argument("--as15", dest="rounds", action="store_const", const=15,
                        help="15 rounds with isolated patch · 隔离补丁跑十五轮 · 隔離補丁跑十五輪")
    parser.add_argument("--absolute-paths", action="store_true",
                        help="Path control · 绝对路径对照 · 絕對路徑對照")
    args = parser.parse_args()
    os.chdir(Path(__file__).resolve().parents[1])
    cpus = os.sched_getaffinity(0)
    cpu = 1 if 1 in cpus else min(cpus)
    os.sched_setaffinity(0, {cpu})
    Path("target").mkdir(exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix=f"frame-drop-as{args.rounds}-run.", dir="target"))
    os.environ["TMPDIR"] = str(directory.resolve())
    print(directory, "CPU", cpu, flush=True)
    build(directory, args.rounds, args.absolute_paths)
    measure(directory, args.rounds)
