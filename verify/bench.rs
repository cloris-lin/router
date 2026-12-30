
    #[test]
    fn scaleout_826_paired_replay() {
        use std::collections::VecDeque;
        for seed in 1..=2 {
            let data = std::fs::read(format!("/tmp/trace{seed}.bin")).unwrap();
            let mut tokens = data.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
            let prefixes: Vec<Vec<_>> = (0..40).map(|_| tokens.by_ref().take(4000).collect()).collect();
            let (policy, mut workers) = cache_fixture(2, CacheAwareConfig::default());
            let mut caches: Vec<_> = (0..4).map(|_| lru::LruCache::new(std::num::NonZeroUsize::new(4000).unwrap())).collect();
            let mut total = [0usize; 4];
            let mut prefill = 0usize;
            for window in 0..5 {
                if window == 2 {
                    for i in 2..4 {
                        let w = Arc::new(BasicWorker::new(format!("http://w{i}:8000"), WorkerType::Regular));
                        policy.add_worker(w.as_ref());
                        workers.push(w);
                    }
                }
                let mut active: VecDeque<usize> = VecDeque::new();
                let mut picks = [0usize; 4];
                let mut cost = 0usize;
                for i in 0..1200 {
                    if active.len() == 8 {
                        workers[active.pop_front().unwrap()].decrement_load();
                    }
                    let p = tokens.next().unwrap() as usize;
                    let mut ids = prefixes[p].clone();
                    ids.extend(tokens.by_ref().take(64));
                    assert_eq!(ids.len(), 4064);
                    let index = if window < 2 {
                        // Same initial placement and history in both revisions.
                        select_tokens(&policy, &workers[p%2..p%2+1], &ids);
                        p%2
                    } else {
                        select_tokens(&policy, &workers, &ids)
                    };
                    workers[index].increment_load();
                    active.push_back(index);
                    picks[index] += 1;
                    let cache = &mut caches[index];
                    // 40 distinct 250-block prefixes plus 4 unique suffix blocks per request.
                    let block = |b: usize| if b < 250 { p*250 + b } else { 10000+(window*1200+i)*4+b-250 };
                    let hit = (0..254).find(|&b| !cache.contains(&block(b))).unwrap_or(254);
                    for b in (0..254).rev() { cache.put(block(b), ()); }
                    cost += 4064 - 16*hit;
                }
                for i in active { workers[i].decrement_load(); }
                println!("WINDOW seed={seed} window={window} placements={picks:?} modeled_prefill={cost}");
                if window >= 2 {
                    for i in 0..4 { total[i] += picks[i]; }
                    prefill += cost;
                }
            }
            assert_eq!(total.iter().sum::<usize>(), 3600);
            assert!(tokens.next().is_none());
            println!("SCALE seed={seed} total={total:?} added={} modeled_prefill={prefill}",total[2]+total[3]);
        }
    }
