# Router #826 · simulation records and regression logs

[PR #826](https://github.com/vllm-project/router/pull/826) · [Base](https://github.com/vllm-project/router/commit/6e43dd58e1a12ebe499f684b245a9eaffb5614c4) · [Previous](https://github.com/vllm-project/router/commit/7d38c3e329169187fe0ff24864521eb22a5e00fc) · [Reviewed head](https://github.com/vllm-project/router/commit/94901546a50226ad84e69aed2681333ce6b31a89)

This directory contains a standalone CPU replay, the original output logs and a new, instrumented rerun. The original simulation retained per-turn drift traces and window summaries. The [request CSVs](records/) were generated later by logging each simulated request with the same inputs and policy code. All 80 window summaries and 12 drift traces match the original logs. A second replay matched all 16 CSVs byte for byte. These records describe synthetic inputs only.

| PR evidence | Files |
| --- | --- |
| Selected workers, match rates, match depth changes | [Original per-turn traces](drift.log) · [Fixture](src/drift.rs) |
| Worker counts and prefill by window | [Distinct openings](paired.log) · [Shared opening](shared.log) · [Original run](verification.log) |
| Prefill per request, including warm-up | [All 16 CSVs](records/) · [Head, shared seed 2](records/revised-shared-2.csv) · [Base, shared seed 2](records/base-shared-2.csv) |
| Reproduction checks | [Generator and runner](reproduce.py) · [Replay output](replay.log) · [Independent LRU calculation](verify.py) · [Totals](audit.log) |
| Full Router CPU regression runs | [Base with scale-out tests](tests/base.log) · [Previous with drift tests](tests/previous.log) · [Head cache-aware](tests/cache-aware.log) · [Head policies](tests/policies.log) · [Lint](tests/lint.log) |

## Verify locally

From this directory, use CPython 3.12.16 and Rust 1.101.0 on Linux x86-64 to match the original run. The first two commands require no build. The third builds the four policy variants using Cargo.lock, verifies the input digests and checks the generated output against the published files. Add `--offline` if dependencies are cached. The fixture uses Router's DefaultHasher, so reruns with different toolchains or platforms can select different workers.

```bash
sha256sum -c SHA256SUMS
python3 verify.py
python3 reproduce.py
```

To export another run to a new directory, use `python3 reproduce.py --export ../new-records`. No Router checkout, HTTP servers, model, GPU or additional Python packages are needed. The four tests run by this harness are separate from the full Router test logs. For the latter see the PR's test plan. Those runs used local paths for locked Git dependencies and Rust 1.95.0 for formatting and Clippy. Machine-specific workspace paths in the test logs are replaced with `<workspace>`.

### Reading one request

Each file is named `<mode>-<opening>-<seed>.csv`. All IDs are zero-based. Each row gives the window (0–4), request number within that window (0–1199), prefix ID (0–39), selected worker (0–3), simulated LRU prefix hits in 16-token blocks and modeled prefill tokens. For each row, `prefill_tokens = 4064 - 16 * hit_blocks`. The tree match rates in drift.log are a separate metric. To check the shared-opening totals, sum prefill_tokens for windows 2, 3 and 4. To check the distinct-opening results, use window 4 alone. The Python verifier independently regenerates the prefix order, replays each worker's LRU and checks both the per-request costs and the per-window totals.

## Revisions

- `base` is the original policy at 6e43dd58e1a12ebe499f684b245a9eaffb5614c4.
- `candidate` is former PR head 7d38c3e329169187fe0ff24864521eb22a5e00fc. It hashes all complete chunks of 1,024 matched tokens.
- `fixed` is an experimental policy that always hashes the first 1,024 matched tokens. It addresses drift but concentrates requests with the same opening. The name refers to fixed key length.
- `revised` is the PR policy at 94901546a50226ad84e69aed2681333ce6b31a89. It considers the next-deepest match before moving to a lower-match worker. It discounts a prompt key from the current holder’s history when assessing a prior move. The Git blob ID of the full policy is 21916ee50cf677f7722d7a5101b859d7c0d45f9a.

## Identical and growing prompts

See [the review](https://github.com/vllm-project/router/pull/826#discussion_r5080580242) and drift.log. Independent inputs reproduce the reviewer's worker sequences and selected match rates. The exact hashes differ from the posted values. Each replay starts fresh with w0 holding 12,288 copies of token 11 (4,200 in the narrow control) and a separate 1,536-token run of token 21. Worker w1 holds 4,096 copies of token 12. Worker w2 is empty. All three have zero current load. Requests repeat token 21.

| Lengths | Base workers | PR workers | First 1,024 workers | Revised workers |
| --- | --- | --- | --- | --- |
| 2,048 four times | 0000 | 1222 | 1111 | 1111 |
| 1,536 → 2,560 → 3,072 → 3,072 | 0000 | 1122 | 1111 | 1111 |
| Same growth with a 4,200-token background on w0 | 0000 | 1122 | 1111 | 1111 |

Here unmatched counts reflect routing-tree history, independent of the LRU model below. The revised and fixed-length variants prevent a second cold move in these traces. Neither test proves permanent worker affinity under load changes, worker changes or eviction.

## Scaling from two to four workers

Five windows each contain 1,200 serial requests. Each request samples one of 40 shared 4,000-token prefixes with weight proportional to 1/rank and appends 64 random tokens. Windows 0 and 1 force prefix ID modulo 2 as the initial worker. Windows 2 through 4 expose all four workers to the policy. All histories persist across windows.

Each simulated worker has 4,000 LRU blocks of 16 tokens. The model refreshes earlier blocks last. The four suffix blocks are unique per request. In paired.log all 250 prefix blocks differ across prefix IDs. In shared.log all 40 prefixes copy the first prefix's opening 1,024 tokens. The simulation stores the 64 common blocks only once per worker and distinguishes the remaining 186 blocks by prefix ID. The first divergent blocks are checked for uniqueness. The minimum modeled prefill per window is 76,800 tokens.

Each cell below contains the three post-expansion windows in order.

| Opening | Seed | Base prefill | PR prefill | First 1,024 prefill | Revised prefill |
| --- | --- | --- | --- | --- | --- |
| Distinct | 1 | 473,792 / 537,280 / 545,952 | 259,552 / 138,048 / 102,240 | 212,832 / 84,800 / 76,800 | 259,552 / 138,048 / 102,240 |
| Distinct | 2 | 504,576 / 502,784 / 507,904 | 224,960 / 90,368 / 87,424 | 240,288 / 84,800 / 86,400 | 224,960 / 90,368 / 87,424 |
| Shared | 1 | 174,336 / 162,528 / 182,368 | 164,992 / 89,696 / 76,800 | 468,288 / 423,136 / 432,448 | 256,192 / 92,928 / 76,800 |
| Shared | 2 | 160,672 / 163,424 / 134,016 | 171,104 / 82,752 / 76,800 | 300,416 / 315,200 / 283,136 | 258,720 / 148,128 / 104,704 |

With distinct openings both new workers receive traffic in all three post-expansion windows for all three hash policies. With a shared opening, the fixed-length key groups all 40 branches under one hash winner. In these runs that worker was already present. Neither new worker received traffic, and the original workers saw more prefill than on the base. Other worker URLs can select a different winner. The revised policy sends traffic to both new workers with either opening pattern. The first window includes cold prefill costs. For shared seed 2, third-window prefill fell from 134,016 on the base to 104,704 on the revision, yet prefill over all three windows rose from 458,112 to 511,552. For shared seed 1, the three-window total dropped from 519,232 to 425,920. The two seeds do not establish a universal performance improvement. The serial replay excludes concurrent load, HTTP, engine KV events, GPU execution and latency.

## Sources

The source excerpts come from [Router](https://github.com/vllm-project/router/tree/6e43dd58e1a12ebe499f684b245a9eaffb5614c4), under the included Apache 2.0 license.

- src/base.rs and src/head.rs contain the policy methods from src/policies/cache_aware.rs at the revisions above. src/fixed.rs changes the hash input length. src/revised.rs includes selection and preparation from the revised policy. The harness omits unrelated methods and disables background eviction.
- src/tree.rs contains the upstream radix tree. src/cache_routing.rs extracts token encoding from src/protocols/spec.rs.
- src/common.rs adapts worker and input types, includes configuration and tie selection, and stubs out metrics. src/checks.rs contains the three PR tests. src/main.rs models requests and LRU behavior. src/drift.rs sets up the skewed-history cases.
