# Controlled prefill replay for vLLM Router PR 826

The workloads compare the previous PR head `94901546` with the tested branch candidate. The policy file SHA-256 values and the CSV checksums appear in `validation.log`.

## Results

| Horizon after scale-out | Prior head | Branch | Difference | Lower / equal / higher cases |
| --- | ---: | ---: | ---: | ---: |
| First 3 windows | 11,823,808 | 11,238,336 | −4.95% | 14 / 18 / 0 |
| All 8 windows | 25,659,904 | 24,362,464 | −5.06% | 14 / 18 / 0 |

Totals count modeled prefill tokens across 32 cases per version. The first three windows are part of the eight-window result. Both versions had identical prefill and worker counts for all 64 warm-up windows. For distinct openings, all 16 case totals were unchanged at both horizons. For shared openings, 14 improved and two were unchanged. Across the 256 individual post-expansion windows, 65 improved, 176 tied and 15 increased. The largest one-window increase was 8,928 tokens. The replay measures cache behavior. It cannot establish GPU latency, throughput, wall-clock expiration effects or production scheduling performance.

## Reproduction

Use two clean source worktrees and run the following command from the bundle. Validation used Linux x86-64 with Rust 1.101.0 and Python 3.12.16. Cargo uses the included lockfile.

```sh
bash rerun.sh /path/to/94901546 /path/to/tested-branch
```

The script creates a fresh temporary workspace, extracts the selection methods from the two source trees, builds a release harness for each and compares the regenerated CSVs byte-for-byte with the supplied files. It removes the temporary workspace on exit. The supplied tree implementation is checked against both worktrees. The harness uses the router token encoding and lightweight adapters for metrics and worker state. Ties use seeded Rust StdRng in place of thread-local entropy. Background tree eviction is disabled. All cases finish within the movement TTL.

## Workload

Each run uses two workers for two warm-up windows, then four workers for eight measured windows. Each window has 1,200 requests drawn from 40 recurring 4,000-token prefixes with probability proportional to inverse rank. Each request appends a fresh 64-token suffix. Each modeled worker has a separate LRU of 4,000 blocks with 16 tokens per block. Block recency updates start at the end of each prompt, so its final blocks are evicted first.

Five paired choices form the 32 cases.

- One or eight outstanding requests. At the limit, the oldest request completes before the next dispatch. Each window ends with zero outstanding requests.
- Forced or dynamic warm-up. Forced placement selects worker p modulo 2 for prefix ID p. Dynamic placement lets the policy choose.
- Loopback URL strings using ports 36095 through 36098 or fixture strings from `http://w0:8000` to `http://w3:8000`. These inputs affect hashing. The replay sends no HTTP traffic.
- Distinct openings or a shared first 1,024 tokens, all set to token 42.
- Workload seeds 1 and 2.

## Output

`long-windows.csv` contains 640 rows. Windows 0 and 1 are warm-up. Windows 2 through 9 follow expansion. `long-totals.csv` contains 128 overlapping cumulative rows for the two horizons. The `head` and `branch` labels identify the two builds. A negative `delta_vs_head` means less prefill. The four worker columns count requests. A switch means that a prefix went to a different worker than on its preceding request, including across windows. A miss costs more than the unavoidable 64 tokens. The multi-owner count is the number of prefix IDs routed to multiple workers in a window. The cumulative count sums those counts across windows.
