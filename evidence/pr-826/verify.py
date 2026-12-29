"""Audit the 16 request CSVs without building or running the Rust router."""
import csv
import random
from collections import OrderedDict
from pathlib import Path

ROOT = Path(__file__).resolve().parent
HEADER = "window,request,prefix,worker,hit_blocks,prefill_tokens".split(",")
MODES = ("base", "candidate", "fixed", "revised")


def require(condition, context):
    if not condition:
        raise ValueError(context)


def prefix_ids(seed):
    # Consume the same token draws as the generator, keeping only prefix IDs.
    rng = random.Random(seed)
    weights = [1 / i for i in range(1, 41)]
    for _ in range(40 * 4000):
        rng.randrange(1000, 50000)
    for _ in range(5):
        yield from rng.choices(range(40), weights, k=1200)
        for _ in range(1200 * 64):
            rng.randrange(1000, 50000)


def replay(mode, opening, seed, expected, log):
    path = ROOT / "records" / f"{mode}-{opening}-{seed}.csv"
    common = 64 if opening == "shared" else 0
    # Disjoint IDs for common blocks, branch-specific blocks and unique suffixes.
    branches = [tuple(i if i < common else 250 * (p + 1) + i
                      for i in range(250)) for p in range(40)]
    caches = [OrderedDict() for _ in range(4)]
    totals = []
    log.append(f"mode: {mode} seed {seed}")
    with path.open(encoding="utf-8", newline="") as stream:
        rows = csv.reader(stream, strict=True)
        require(next(rows, None) == HEADER, f"{path.name} header")
        for window in range(5):
            counts, costs = [0] * 4, [0] * 4
            for request in range(1200):
                index = window * 1200 + request
                where = f"{path.name} line {index + 2}"
                row = next(rows, None)
                require(row is not None and len(row) == 6, where)
                w, r, p, worker, hits, cost = map(int, row)
                require((w, r, p) == (window, request, expected[index]), where)
                require(0 <= worker < 4 and (w >= 2 or worker == p % 2), where)
                cache = caches[worker]
                # Probe before inserting. Refresh in reverse to evict tails first.
                blocks = branches[p]
                hit = next((i for i, b in enumerate(blocks) if b not in cache), 250)
                require((hits, cost) == (hit, 4064 - 16 * hit), where)
                for i in range(4):
                    cache[-4 * index - i - 1] = None
                for block in reversed(blocks):
                    cache[block] = None
                    cache.move_to_end(block)
                while len(cache) > 4000:
                    cache.popitem(last=False)
                counts[worker] += 1
                costs[worker] += cost
            if mode == "revised" and window >= 2:
                require(min(counts[2:]) > 0, f"{path.name} window {window}")
            totals.append(sum(costs))
            log.append(f"window {window}: worker counts {counts}, prefill {sum(costs)}")
        require(next(rows, None) is None, f"{path.name} extra rows")
    print(f"{mode:9} {opening:8} {seed}    {totals[2]:7} {totals[3]:7} "
          f"{totals[4]:7} {sum(totals[2:]):9}")
    return totals


def main():
    ids = {seed: list(prefix_ids(seed)) for seed in (1, 2)}
    print("mode      opening  seed   win2    win3    win4  post-sum")
    results = {}
    for opening, file in (("distinct", "paired.log"), ("shared", "shared.log")):
        log = []
        for mode in MODES:
            for seed in ids:
                results[mode, opening, seed] = replay(mode, opening, seed, ids[seed], log)
        require(log == (ROOT / file).read_text(encoding="utf-8").splitlines(), file)
    for mode, distinct, shared in (("base", [545952, 507904], [519232, 458112]),
                                   ("revised", [102240, 87424], [425920, 511552])):
        require([results[mode, "distinct", s][4] for s in ids] == distinct, mode)
        require([sum(results[mode, "shared", s][2:]) for s in ids] == shared, mode)
    print("PASS. All 96,000 requests, 80 windows and reported prefill totals match.")


if __name__ == "__main__":
    main()
