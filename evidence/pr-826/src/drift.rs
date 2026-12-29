// The reviewer specified turn lengths, observed rates and skewed history.
// This independent fixture uses a deterministic token stream. Worker names
// are inherited from cache_fixture, e.g. http://w0:8000.
fn drift() {
    let head = cfg!(all(feature = "candidate", not(feature = "fixed")));
    let base = !cfg!(feature = "candidate");
    for (name, turns) in [
        ("identical", [2048, 2048, 2048, 2048]),
        ("growing", [1536, 2560, 3072, 3072]),
        ("narrow", [1536, 2560, 3072, 3072]),
    ] {
        let (policy, workers) = cache_fixture(3, CacheAwareConfig::default());
        let background = if name == "narrow" { 4200 } else { 12288 };
        select_tokens(&policy, &workers[..1], &vec![11; background]);
        select_tokens(&policy, &workers[..1], &[21; 1536]);
        select_tokens(&policy, &workers[1..2], &[12; 4096]);

        let mut sequence = Vec::new();
        let mut total = 0;
        for n in turns {
            let ids = vec![21; n];
            let p = policy
                .prepare_selection(
                    &workers,
                    KvRequestTokens::Shared(Some(&ids)),
                    Some("model"),
                    None,
                    None,
                )
                .unwrap();
            let best = p.candidates.values().map(|(_, r)| *r).fold(0., f64::max);
            #[cfg(feature = "candidate")]
            let key = p.prefix_hash;
            #[cfg(not(feature = "candidate"))]
            let key: Option<u64> = None;
            let w = policy
                .select_prepared(&workers, Some(&p), "regular", false)
                .unwrap();
            let rate = p.candidates[workers[w].url()].1;
            let unmatched = n - (rate * n as f64).round() as usize;
            sequence.push(w);
            total += unmatched;
            println!(
                "{name:9} len={n} selected=w{w} rate={rate:.6} best={best:.6} unmatched={unmatched} key={key:?}"
            );
        }
        println!("{name:9} workers={sequence:?} total_unmatched={total}");
        let (expected, count) = match (base, head, name) {
            (true, _, "identical") => ([0, 0, 0, 0], 512),
            (true, _, _) => ([0, 0, 0, 0], 1536),
            (_, true, "identical") => ([1, 2, 2, 2], 4096),
            (_, true, _) => ([1, 1, 2, 2], 5632),
            (_, false, "identical") => ([1, 1, 1, 1], 2048),
            (_, false, _) => ([1, 1, 1, 1], 3072),
        };
        assert_eq!(sequence, expected);
        assert_eq!(total, count);
    }
}
