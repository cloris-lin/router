# Local merge checks for PR 826

The PR head was `fb186a169609db7edbb9973a5d0b363d86798dd0`. Both runs used the same merge base, `6e43dd58e1a12ebe499f684b245a9eaffb5614c4`. The versioned directories contain the Git tree identities, build logs, test output and HTTP traces.

| Main revision | Merged tree | Policy | HTTP router | CLI |
| --- | --- | --- | --- | --- |
| [50e12f79](50e12f79/identity.log) | `7d033fc03167341f209b9236305dc23af651965c` | 215 passed, 1 ignored | 179 passed | built |
| [fc177c90](fc177c90/identity.log) | `a0f9c80c0649432f38e4069fed3a29cae334d423` | 215 passed, 1 ignored | 179 passed | built |

The first local tree matched GitHub's test merge `6f3ff5359f52c754431310b6bc64964c3300b268`. The second used Git's three-way merge after the gRPC change in #545. Both builds used Linux x86-64, Rust 1.101.0, the unmodified lockfile, and offline sources from the Git revisions it pins. Rustfmt used Rust 1.95.0. The ignored policy test is a manual latency measurement. The smaller focus run overlaps the policy and HTTP groups. The latest revision also has [session](fc177c90/session.log), [gRPC and bounded-send](fc177c90/grpc.log) and [cache-aware compatibility](fc177c90/compat.log) results.

The [HTTP replay](fc177c90/http.log) used the real router with two mock workers. All 16 prompts succeeded, including nine that switched on the first retry. Equal matches split 4/4, 16/16 and 33/33. The [pin trace](fc177c90/pin.log) shows the turn, worker index and response status. With hard and soft pins, worker 0 returned 429, worker 1 handled the retry and worker 0 served the next turn. With a busy soft pin the other worker returned 429, and the retry could still use worker 0.

These are targeted CPU checks. The full repository suite was not completed. These results do not establish upstream CI status or GPU performance.

## Reproduction

Use a checkout of the parent revisions above with their merge base available. For example, to reproduce the second merge in a separate local worktree, run these commands from a Router clone with both commits fetched.

```sh
git worktree add --detach ../router-826-verify fc177c90a15ff82c53d176a9a2b9aeacbd32ad2f
cd ../router-826-verify
git merge --no-commit --no-ff fb186a169609db7edbb9973a5d0b363d86798dd0
git write-tree
cargo build --locked --features cpu,ready --bin vllm-router
cargo test --locked --features cpu,ready --lib policies:: -- --test-threads=2
cargo test --locked --features cpu,ready --lib routers::http::router:: -- --test-threads=2
cargo test --locked --features cpu,ready --lib session_affinity::tests:: -- --test-threads=2
cargo test --locked --features cpu,ready --lib -- backend::grpc::tests:: bounded_send_ --test-threads=2
cargo test --locked --features cpu,ready --test cache_aware_backward_compat_test -- --test-threads=2
```

The logged runs invoked the compiled library test binary with the filters above after `cargo test --lib --no-run`. For the loopback tests install aiohttp and set BINARY to the built vllm-router. Run the following commands from this evidence directory.

```sh
python3 ../pr-826-fb186a16/http/reproduce_http.py --ports 33489 33747 "$BINARY"
python3 merge_pin.py "$BINARY"
```
