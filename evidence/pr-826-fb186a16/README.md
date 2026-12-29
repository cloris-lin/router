# vLLM Router PR 826 verification

Baseline PR head `94901546a50226ad84e69aed2681333ce6b31a89` and candidate `fb186a169609db7edbb9973a5d0b363d86798dd0`. `branch.patch` applies to the prior PR head. `full.patch` applies to merge base `6e43dd58e1a12ebe499f684b245a9eaffb5614c4`. Use either patch once. Each includes four files. The test and evidence files in this archive are separate from the PR.

## Test coverage

Run `cargo test --features cpu,ready --lib policies:: -- --test-threads=2` and `cargo test --features cpu,ready --lib routers::http::router:: -- --test-threads=2`. On Linux CPU the policy run passed 213 and ignored one manual latency measurement. The HTTP router run passed all 173. The 39 focused tests overlap those two runs. The baseline log is an expected failure of the four regressions. The final policy tests include both earlier drift tests. See logs for formatting, Clippy and test details. Rust 1.101.0 was used with local Cargo dependency overrides at the locked revisions. Clippy and rustfmt used Rust 1.95.0.

## Replays

- Use `bash matrix/rerun.sh /path/to/94901546 /path/to/fb186a16` for the deterministic 32-case replay. See matrix/README.md for limits and exact totals.
- Use `bash serial/replay.sh /path/to/94901546 /path/to/fb186a16` for the original PR workload with the first 1,024 tokens from prefix zero as the shared opening. Compare logs/old_sample.log with the archived previous PR logs. In three windows, seed 1 went from 425,920 to 296,608 and seed 2 from 511,552 to 306,848. The two distinct cases were unchanged. The script also prints the two policy-only regression outcomes.
- In http/ run `python3 paired.py measured repeat exactrepeat` to audit all post-scale-out events. The columns are prefill, misses, re-visits after eviction, within-window switches, requests to new workers, total requests and elapsed seconds including warm-up. The first two batches used the same policy as the candidate before adapting retry handling to upstream's new API. The last batch used the final binary. No request in these scale-out runs needed retries. Timing and random tie breaks vary.
- For fresh HTTP runs install aiohttp and build each binary with `cargo build --features cpu,ready --bin vllm-router`. Run `python3 reproduce_http.py --ports 33489 33747 OLD_BINARY NEW_BINARY` and `python3 trace_scale.py BINARY SEED UNIQUE_OUTPUT_STEM PORT_BASE`. Use seeds 1 and 2 with port bases 36095 and 36341. Use a fresh output stem per run. Workers simulate a 4,000-block LRU. The HTTP router is real. GPU throughput and latency are unmeasured.
- logs/ablation.csv compares intermediate implementations. For fixed warm-up, 8 concurrent requests, HTTP addresses, distinct openings and seed 1, lowering the allowed load difference from 8 (new) to 1 (lowgap) increased switches from 50 to 1,125. The final version recovers 50, as shown in matrix/long-totals.csv.
