
    // Fork-only comparison. Inject inside cache_aware::tests on both revisions.
    #[test]
    #[ignore = "manual CPU benchmark"]
    fn bench_rebalance_hot_path() {
        use std::hint::black_box;
        use std::sync::Barrier;

        #[derive(Clone, Copy, Debug)]
        enum Path {
            Prepare,
            Route,
            Rebalance,
        }

        fn sample(path: Path, n: usize, matched: usize, lanes: usize, count: usize) -> f64 {
            let (policy, _) = cache_fixture(2, CacheAwareConfig {
                cache_threshold: 0.4,
                ..Default::default()
            });
            let start_gate = Barrier::new(lanes);
            let mut contexts = Vec::new();
            for lane in 0..lanes {
                // Separate model trees and worker counters, one shared policy.
                // The busier second worker keeps the winner fixed under either hash.
                let (_, workers) = cache_fixture(2, CacheAwareConfig::default());
                workers[1].increment_load();
                let model = format!("bench-{lane}");
                let ids = vec![42u32; n];
                policy.record_prompt(
                    &workers[0],
                    KvRequestTokens::Shared(Some(&ids[..matched])),
                    Some(&model),
                    None,
                    None,
                );
                let prepared = policy.prepare_selection(
                    &workers, KvRequestTokens::Shared(Some(&ids)), Some(&model), None, None,
                ).unwrap();
                assert!(prepared.rebalance_keys.is_some());
                assert_eq!(prepared.candidates[workers[0].url()].1, matched as f64 / n as f64);
                contexts.push((workers, model, ids, prepared));
            }
            let policy = &policy;
            let gate = &start_gate;
            let spans = std::thread::scope(|scope| {
                let threads: Vec<_> = contexts.iter_mut().map(|(workers, model, ids, prepared)| {
                    scope.spawn(move || {
                        let model = model.as_str();
                        gate.wait();
                        let start = Instant::now();
                        match path {
                            Path::Rebalance => {
                                // Exercise the real hint lookup and election with no
                                // token encoding, tree insertion, or metric recording.
                                for _ in 0..count {
                                    let _ = black_box(prepared.rebalance(
                                        workers, &[0, 1], &[0, 1], 0, &policy.recent_moves,
                                    ));
                                }
                            }
                            _ => {
                                for i in 0..count {
                                    // Keep the suffix unseen, even after selection
                                    // commits the previous prompt to the tree.
                                    if matched < n {
                                        ids[matched] = 1000 + i as u32;
                                    }
                                    let p = policy.prepare_selection(
                                        workers,
                                        KvRequestTokens::Shared(Some(black_box(ids.as_slice()))),
                                        Some(model), None, None,
                                    ).unwrap();
                                    if matches!(path, Path::Route) {
                                        black_box(policy.select_prepared(
                                            workers, Some(&p), "regular", false,
                                        ).unwrap());
                                    } else {
                                        black_box(p);
                                    }
                                }
                            }
                        }
                        (start, Instant::now())
                    })
                }).collect();
                threads.into_iter().map(|thread| thread.join().unwrap()).collect::<Vec<_>>()
            });
            for (workers, model, ids, _) in &mut contexts {
                if matched < n {
                    ids[matched] = 1000 + count as u32;
                }
                let after = policy.prepare_selection(
                    workers, KvRequestTokens::Shared(Some(ids)), Some(model), None, None,
                ).unwrap();
                assert_eq!(after.candidates[workers[0].url()].1, matched as f64 / n as f64);
            }
            let first = spans.iter().map(|s| s.0).min().unwrap();
            let last = spans.iter().map(|s| s.1).max().unwrap();
            (last - first).as_secs_f64() * 1e9 / (lanes * count) as f64
        }

        // Report reciprocal aggregate throughput for concurrent runs, not latency.
        for (path, n, matched, lanes, count) in [
            (Path::Prepare, 8192, 6144, 1, 128),
            (Path::Prepare, 32768, 32768, 1, 32),
            (Path::Route, 1024, 1024, 1, 512),
            (Path::Route, 8192, 6144, 1, 128),
            (Path::Route, 32768, 32768, 1, 32),
            (Path::Route, 8192, 6144, 4, 64),
            (Path::Rebalance, 8192, 6144, 1, 40_000),
            (Path::Rebalance, 8192, 6144, 4, 40_000),
        ] {
            sample(path, n, matched, lanes, count);
            let mut samples = [0.0; 5];
            for t in &mut samples {
                *t = sample(path, n, matched, lanes, count);
            }
            samples.sort_by(f64::total_cmp);
            println!(
                "BENCH path={path:?} n={n} matched={matched} models={lanes} ops={} ns_per_op={:.1} range={:.1}..{:.1}",
                lanes * count, samples[2], samples[0], samples[4]
            );
        }
    }
