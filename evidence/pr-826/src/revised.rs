// Router policy excerpt. See README.md for source revision and harness adaptations.
const MIN_REBALANCE_TOKENS: usize = 1024;

/// Prefix matching prepared before PD admission; selection samples fresh load.
pub struct PreparedCacheSelection {
    tree: Arc<Tree>,
    candidates: HashMap<String, (Vec<Arc<str>>, f64)>,
    prefix_hash: Option<u64>,
    // Hash and match rate of the next deepest prefix on another worker.
    shorter_match: Option<(u64, f64)>,
}

impl PreparedCacheSelection {
    /// A new worker wins only its share of prefixes. Once it has the same
    /// match, prefer it over the old holder even when their loads differ
    /// slightly. The normal imbalance guard still takes precedence.
    fn rebalance(
        &self,
        workers: &[Arc<dyn Worker>],
        healthy: &[usize],
        holder: usize,
    ) -> Option<usize> {
        let prefix = self.prefix_hash?;
        let url = |i: usize| workers[healthy[i]].url();
        let winner = |hash: u64| {
            (0..healthy.len()).max_by_key(|&i| {
                let mut score = DefaultHasher::new();
                (hash, url(i)).hash(&mut score);
                score.finish()
            })
        };
        let home = winner(prefix)?;
        if home == holder {
            return None;
        }
        let (keys, rate) = self.candidates.get(url(holder))?;
        if self.candidates.get(url(home))?.1 == *rate {
            return Some(home);
        }

        // Character counts are approximate routing history, not KV capacity.
        // Only pay a cold prefill if the difference exceeds a whole key.
        let key_size = keys.first()?.len(); // Token keys are ASCII.
        let credit = |i| self.tree.tenant_char_count.get(url(i)).map_or(0, |n| *n);
        let history = credit(holder);
        if workers[healthy[home]].load() > workers[healthy[holder]].load()
            || history.saturating_sub(credit(home)) <= key_size
        {
            return None;
        }

        // A cold move can grow the winner's history by up to a prompt.
        // Discount that key when checking if another worker could have
        // handed the shorter prefix to this holder. Avoid a second cold
        // move just because the longer match hashes to a different worker.
        if let Some((hash, shorter_rate)) = self.shorter_match {
            if winner(hash) == Some(holder)
                && (0..healthy.len()).any(|i| {
                    self.candidates
                        .get(url(i))
                        .is_some_and(|entry| entry.1 == shorter_rate)
                        && credit(i) > history.saturating_sub(key_size)
                })
            {
                return None;
            }
        }
        Some(home)
    }

    /// Insert the keys already prepared for one rank. The candidate map is
    /// keyed by `Worker::url()`, which keeps DP ranks apart. Token lookup
    /// used `Worker::base_url()` when those keys were built.
    fn record_selected(&self, worker_url: &str) {
        if let Some((keys, _)) = self.candidates.get(worker_url) {
            for key in keys {
                self.tree.insert(key, worker_url);
            }
        }
    }
}

/// Cache-aware routing policy
///
/// Routes requests based on cache affinity when load is balanced,
/// switches to shortest-queue routing when load is imbalanced.
/// Maintains separate trees per model for multi-model support.
#[derive(Debug)]
pub struct CacheAwarePolicy {
    config: CacheAwareConfig,
    trees: Arc<DashMap<String, Arc<Tree>>>, // model_id -> Arc<Tree>
    eviction_handle: Option<thread::JoinHandle<()>>,
}

impl CacheAwarePolicy {
    // Local constructor suppresses the background eviction thread.
    fn with_config(config: CacheAwareConfig) -> Self {
        Self {
            config,
            trees: Arc::new(DashMap::new()),
            eviction_handle: None,
        }
    }

    pub fn select_worker_with_inputs(
        &self,
        workers: &[Arc<dyn Worker>],
        tokens: KvRequestTokens<'_>,
        model_id: Option<&str>,
        lora_name: Option<&str>,
        cache_salt: Option<&str>,
        stage: &'static str,
    ) -> Option<usize> {
        let prepared = self.prepare_selection(workers, tokens, model_id, lora_name, cache_salt);
        self.select_prepared(workers, prepared.as_ref(), stage, false)
    }

    pub(crate) fn prepare_selection(
        &self,
        workers: &[Arc<dyn Worker>],
        tokens: KvRequestTokens<'_>,
        model_id: Option<&str>,
        lora_name: Option<&str>,
        cache_salt: Option<&str>,
    ) -> Option<PreparedCacheSelection> {
        let healthy = get_healthy_worker_indices(workers);
        let first = workers.get(*healthy.first()?)?;
        // PD workers may have no model label. Request model/adapter names must
        // still isolate their cache history even when every label is unknown.
        let model = normalize_model_key(model_id.unwrap_or_else(|| first.model_id())).to_owned();
        // Keep cache identities in the keys so all scopes share the model's
        // per-worker eviction budget instead of allocating a tree per salt.
        let scope_prefix = if lora_name.is_some() || cache_salt.is_some() {
            use sha2::{Digest, Sha256};
            let identity = serde_json::to_vec(&(lora_name, cache_salt)).ok()?;
            format!("\0ca:s:{:x}:", Sha256::digest(identity))
        } else {
            String::new()
        };
        let tree = self
            .trees
            .entry(model)
            .or_insert_with(|| Arc::new(Tree::new()))
            .clone();
        // Token arrays and DP ranks commonly share prompts. Encode each
        // distinct prompt once rather than allocating eight bytes per token
        // for every candidate.
        let mut encoded: HashMap<&[u32], Arc<str>> = HashMap::new();
        let mut candidates = HashMap::new();
        let (mut longest_match, mut runner_up) = (0, 0);
        for index in healthy {
            let worker = &workers[index];
            let prompts = tokens.prompts_for(worker.as_ref());
            if prompts.is_empty() || prompts.iter().any(|ids| ids.is_empty()) {
                continue;
            }
            let keys: Vec<_> = prompts
                .iter()
                .map(|ids| {
                    encoded
                        .entry(ids)
                        .or_insert_with(|| {
                            Arc::from(cache_routing::token_ids_with_prefix(ids, &scope_prefix))
                        })
                        .clone()
                })
                .collect();
            let mut matched = 0usize;
            let mut input = 0usize;
            for key in &keys {
                let hit = tree.prefix_match_tenant_char_count(key, worker.url());
                // The ASCII identity prefix isolates caches but earns no
                // token credit, including partial matches between digests.
                let (hit_tokens, input_tokens) = cache_routing::token_prefix_counts(
                    &key[scope_prefix.len()..],
                    hit.saturating_sub(scope_prefix.len()),
                );
                matched += hit_tokens;
                input += input_tokens;
            }
            if keys.len() == 1 {
                runner_up = runner_up.max(longest_match.min(matched));
                longest_match = longest_match.max(matched);
            }
            let rate = if input == 0 {
                0.0
            } else {
                matched as f64 / input as f64
            };
            candidates.insert(worker.url().to_owned(), (keys, rate));
        }
        // Keep enough of the match to distinguish prompts that share a
        // system message. Hash only complete chunks, outside the pool lock.
        let mut prefix_hash = None;
        let mut shorter_match = None;
        if longest_match >= MIN_REBALANCE_TOKENS
            && candidates.len() > 1
            && encoded.len() == 1
            && candidates.values().all(|(keys, _)| keys.len() == 1)
        {
            let ids = encoded.keys().next()?;
            let hash = |chunks: usize| {
                let mut hasher = DefaultHasher::new();
                scope_prefix.hash(&mut hasher);
                ids.get(..chunks * MIN_REBALANCE_TOKENS)?.hash(&mut hasher);
                Some(hasher.finish())
            };
            let longest = longest_match / MIN_REBALANCE_TOKENS;
            let shorter = runner_up / MIN_REBALANCE_TOKENS;
            prefix_hash = hash(longest);
            if shorter > 0 && shorter < longest {
                shorter_match = Some((hash(shorter)?, runner_up as f64 / ids.len() as f64));
            }
        }
        Some(PreparedCacheSelection {
            tree,
            candidates,
            prefix_hash,
            shorter_match,
        })
    }

    pub(crate) fn select_prepared(
        &self,
        workers: &[Arc<dyn Worker>],
        prepared: Option<&PreparedCacheSelection>,
        stage: &'static str,
        probe: bool,
    ) -> Option<usize> {
        let healthy = get_healthy_worker_indices(workers);
        healthy.first()?;
        let (min_load, max_load) = self.load_range(workers, &healthy);
        let imbalanced = self.is_imbalanced(min_load, max_load);
        if imbalanced && !probe {
            RouterMetrics::record_load_balancing_event();
            RouterMetrics::set_load_range(max_load, min_load);
        }
        let matches: Option<Vec<_>> = healthy
            .iter()
            .map(|&i| prepared?.candidates.get(workers[i].url()))
            .collect();
        let Some((prepared, matches)) = prepared.zip(matches) else {
            if !probe {
                RouterMetrics::record_prefix_routing_decision(
                    "cache_aware",
                    stage,
                    "missing_tokens",
                );
            }
            let index = Self::least_loaded(workers, &healthy)?;
            Self::record_selection(workers, index);
            return Some(index);
        };
        let best_rate = matches
            .iter()
            .map(|(_, rate)| *rate)
            .fold(0.0_f64, f64::max);
        let use_prefix = !imbalanced && best_rate > self.config.cache_threshold as f64;
        let position = Self::pick_least_loaded(
            (0..healthy.len())
                .filter(|&i| !use_prefix || matches[i].1 == best_rate)
                .map(|i| (i, workers[healthy[i]].load())),
        )?;
        let position = if use_prefix && stage == "regular" && !probe {
            prepared
                .rebalance(workers, &healthy, position)
                .unwrap_or(position)
        } else {
            position
        };
        let index = healthy[position];
        for key in &matches[position].0 {
            prepared.tree.insert(key, workers[index].url());
        }
        if !probe {
            RouterMetrics::record_prefix_routing_decision(
                "cache_aware",
                stage,
                if imbalanced {
                    "load_imbalance"
                } else if matches[position].1 > self.config.cache_threshold as f64 {
                    "prefix_hit"
                } else {
                    "prefix_miss"
                },
            );
        }
        debug!(
            stage,
            selected = workers[index].url(),
            match_rate = matches[position].1,
            batch_prompts = matches[position].0.len(),
            "Cache prefix decision"
        );
        Self::record_selection(workers, index);
        Some(index)
    }

    fn load_range(&self, workers: &[Arc<dyn Worker>], healthy: &[usize]) -> (usize, usize) {
        // Use the same eligible workers for load statistics and selection.
        let (min, max) = healthy
            .iter()
            .fold((usize::MAX, 0usize), |(min, max), &idx| {
                let load = workers[idx].load();
                (min.min(load), max.max(load))
            });
        (if min == usize::MAX { 0 } else { min }, max)
    }

    fn is_imbalanced(&self, min: usize, max: usize) -> bool {
        max.saturating_sub(min) > self.config.balance_abs_threshold
            && (max as f32) > (min as f32 * self.config.balance_rel_threshold)
    }

    fn least_loaded(workers: &[Arc<dyn Worker>], healthy: &[usize]) -> Option<usize> {
        Self::pick_least_loaded(healthy.iter().map(|&idx| (idx, workers[idx].load())))
    }

    fn pick_least_loaded(candidates: impl Iterator<Item = (usize, usize)>) -> Option<usize> {
        let mut min_load = usize::MAX;
        let mut tied = Vec::new();
        for (id, load) in candidates {
            if load < min_load {
                min_load = load;
                tied.clear();
            }
            if load == min_load {
                tied.push(id);
            }
        }
        pick_tied(&tied)
    }

    fn record_selection(workers: &[Arc<dyn Worker>], idx: usize) {
        workers[idx].increment_processed();
        workers[idx].record_processed_policy_decision("cache_aware");
    }

    fn init_workers(&self, workers: &[Arc<dyn Worker>]) {
        // Group workers by model
        debug!(
            "Initializing workers for cache-aware policy: {}",
            workers
                .iter()
                .map(|w| w.url())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let mut model_workers: HashMap<String, Vec<&Arc<dyn Worker>>> = HashMap::new();
        for worker in workers {
            let tree_key = normalize_model_key(worker.model_id());
            model_workers
                .entry(tree_key.to_string())
                .or_default()
                .push(worker);
        }

        // Initialize tree for each model
        for (tree_key, model_workers) in model_workers {
            info!(
                "Creating tree for model key: '{}' with {} workers",
                tree_key,
                model_workers.len()
            );
            let tree = self
                .trees
                .entry(tree_key)
                .or_insert_with(|| Arc::new(Tree::new()))
                .clone();
            for worker in model_workers {
                tree.insert("", worker.url());
            }
        }
    }

    pub fn add_worker(&self, worker: &dyn Worker) {
        let tree_key = normalize_model_key(worker.model_id());
        let tree = self
            .trees
            .entry(tree_key.to_string())
            .or_insert_with(|| Arc::new(Tree::new()));
        tree.insert("", worker.url());
    }
}
