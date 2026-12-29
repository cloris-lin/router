// Candidate regression tests extracted from the router test module.
#[test]
fn no_worker_available_after_preparing_a_prefix() {
    let (policy, workers) = cache_fixture(2, CacheAwareConfig::default());
    let prepared = policy
        .prepare_selection(
            &workers,
            KvRequestTokens::Shared(Some(&[42; 1024])),
            Some("model"),
            None,
            None,
        )
        .unwrap();
    for worker in &workers {
        worker.set_healthy(false);
    }
    assert_eq!(
        policy.select_prepared(&workers, Some(&prepared), "regular", false),
        None
    );
}

#[test]
fn scale_out_reuses_long_prefixes_across_windows() {
    let (policy, mut workers) = cache_fixture(2, CacheAwareConfig::default());
    let prompt = |prefix, suffix| {
        let mut ids = vec![prefix; 1024];
        ids.push(suffix);
        ids
    };
    for prefix in 0..40 {
        select_tokens(
            &policy,
            std::slice::from_ref(&workers[prefix % 2]),
            &prompt(prefix as u32, 0),
        );
    }
    for index in 2..4 {
        let worker = Arc::new(BasicWorker::new(
            format!("http://w{index}:8000"),
            WorkerType::Regular,
        ));
        policy.add_worker(worker.as_ref());
        workers.push(worker);
    }
    let window = |suffix| {
        (0..40)
            .map(|prefix| select_tokens(&policy, &workers, &prompt(prefix, suffix)))
            .collect::<Vec<_>>()
    };
    let owners = window(1);
    for index in 0..4 {
        assert!(
            owners.contains(&index),
            "no prefixes assigned to worker {index}"
        );
    }

    // Both copies have a match, and the old workers are slightly less
    // loaded. Neither should steal the moved prefixes back.
    workers[2].increment_load();
    workers[3].increment_load();
    assert_eq!(window(2), owners);
    assert_eq!(window(3), owners);

    // A large load gap still overrides a previously moved prefix.
    let moved = owners.iter().position(|&owner| owner == 2).unwrap();
    for _ in 0..policy.config.balance_abs_threshold {
        workers[2].increment_load();
    }
    assert_ne!(
        select_tokens(&policy, &workers, &prompt(moved as u32, 4)),
        2
    );
}

#[test]
fn only_common_single_long_matches_can_move() {
    let (policy, workers) = cache_fixture(2, CacheAwareConfig::default());
    for id in 0..16 {
        select_tokens(&policy, &workers[..1], &[id; 1024]);
    }
    let select = |tokens: KvRequestTokens<'_>, stage| {
        policy.select_worker_with_inputs(&workers, tokens, Some("model"), None, None, stage)
    };
    for id in 0..16 {
        // Two short matches cannot be combined into one movable prefix.
        let batch: WorkerTokenInputs = workers
            .iter()
            .map(|w| (w.base_url().to_owned(), Arc::from(vec![vec![id; 512]; 2])))
            .collect();
        assert_eq!(
            select(KvRequestTokens::PerWorker(&batch), "regular"),
            Some(0)
        );

        let different: WorkerTokenInputs = workers
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    w.base_url().to_owned(),
                    Arc::from(vec![vec![id + i as u32; 1024]]),
                )
            })
            .collect();
        assert_eq!(
            select(KvRequestTokens::PerWorker(&different), "regular"),
            Some(0)
        );

        let mut ids = [id; 1024];
        assert_eq!(
            select(KvRequestTokens::Shared(Some(&ids)), "prefill"),
            Some(0)
        );
        ids[1023] = 999;
        assert_eq!(select_tokens(&policy, &workers, &ids), 0);
    }
    // A busier candidate cannot take over a cold prefix.
    workers[1].increment_load();
    for id in 0..16 {
        assert_eq!(select_tokens(&policy, &workers, &[id; 1024]), 0);
    }
}
