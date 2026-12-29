"""Replay three drift cases plus 80 scale-out windows across four builds."""
import argparse
import difflib
import hashlib
import os
from pathlib import Path
import random
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
CHECKSUMS = {
    1: "c23f1c16d24053e7b0e6056703e4747a1c006fa7b4ae69e1276a1d3254ec801f",
    2: "d82d432aa87bf3e73ae303a94b191e7bc5f24e6c383b720f7c7707c6b0453d98",
}


def workload(seed):
    rnd = random.Random(seed)
    data = bytearray()
    weights = [1 / (i + 1) for i in range(40)]

    def tokens(n):
        return [rnd.randrange(1000, 50000) for _ in range(n)]

    for _ in range(40):
        data.extend(struct.pack("<4000I", *tokens(4000)))
    for _ in range(5):
        for prefix in rnd.choices(range(40), weights, k=1200):
            data.extend(struct.pack("<65I", prefix, *tokens(64)))
    if hashlib.sha256(data).hexdigest() != CHECKSUMS[seed]:
        raise RuntimeError(f"Workload {seed} differs. Try CPython 3.12.")
    return bytes(data)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true", help="Use cached Cargo dependencies.")
    parser.add_argument("--export", type=Path, help="Write fresh records into a new directory.")
    args = parser.parse_args()
    if args.export:
        args.export.mkdir(parents=True, exist_ok=False)
    inputs = {seed: workload(seed) for seed in CHECKSUMS}
    rows, traces, shared = [], [], []
    options = ["--locked", "--release", "--quiet"]
    if args.offline:
        options.append("--offline")
    subprocess.run(
        ["cargo", "test", *options, "--features", "revised"], cwd=ROOT, check=True
    )
    for mode in ("base", "candidate", "fixed", "revised"):
        flags = [] if mode == "base" else ["--features", mode]
        command = ["cargo", "run", *options, *flags]
        trace = subprocess.run(
            [*command, "--", "drift"], cwd=ROOT, stdout=subprocess.PIPE, check=True
        )
        traces.append(f"mode: {mode}")
        traces.extend(trace.stdout.decode("utf-8").splitlines())
        for seed, data in inputs.items():
            for opening, output in (("distinct", rows), ("shared", shared)):
                name = f"{mode}-{opening}-{seed}.csv"
                with tempfile.TemporaryDirectory() as tmp:
                    path = Path(tmp) / name
                    suffix = ["--", "shared"] if opening == "shared" else []
                    run = subprocess.run(
                        command + suffix, cwd=ROOT, input=data, stdout=subprocess.PIPE,
                        env={**os.environ, "ROUTER_RECORDS": str(path)}, check=True,
                    )
                    current = path.read_bytes()
                    if args.export:
                        (args.export / name).write_bytes(current)
                    elif current != (ROOT / "records" / name).read_bytes():
                        raise RuntimeError(f"Raw records differ in {name}")
                    output.append(f"mode: {mode} seed {seed}")
                    output.extend(run.stdout.decode("utf-8").splitlines())
    for name, lines in [("drift.log", traces), ("paired.log", rows), ("shared.log", shared)]:
        actual = "\n".join(lines) + "\n"
        print(actual, end="")
        expected = (ROOT / name).read_text(encoding="utf-8")
        if actual != expected:
            print(
                "".join(difflib.unified_diff(
                    expected.splitlines(True), actual.splitlines(True), name, "replay"
                )),
                file=sys.stderr,
            )
            return 1
    print("PASS. Both input digests, twelve drift traces and all 80 windows match.")
    if not args.export:
        print('PASS. All 16 CSV files match byte for byte.')
    return 0


if __name__ == "__main__":
    sys.exit(main())
