use dashmap::DashMap;
use rand::Rng;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use tracing::{debug, info};
use tree::Tree;

// Local stand-ins model only availability and load. Metric callbacks are no-ops.
struct RouterMetrics;
impl RouterMetrics {
    fn record_load_balancing_event() {}
    fn set_load_range(_: usize, _: usize) {}
    fn record_prefix_routing_decision(_: &str, _: &str, _: &str) {}
}
trait Worker {
    fn is_available(&self) -> bool;
    fn url(&self) -> &str;
    fn base_url(&self) -> &str {
        self.url()
    }
    fn model_id(&self) -> &str {
        "unknown"
    }
    fn load(&self) -> usize;
    fn increment_load(&self);
    fn set_healthy(&self, value: bool);
    fn increment_processed(&self) {}
    fn record_processed_policy_decision(&self, _: &str) {}
}
enum WorkerType {
    Regular,
}
struct BasicWorker {
    id: String,
    load: Cell<usize>,
    healthy: Cell<bool>,
}
impl BasicWorker {
    fn new(id: String, _: WorkerType) -> Self {
        Self {
            id,
            load: Cell::new(0),
            healthy: Cell::new(true),
        }
    }
}
impl Worker for BasicWorker {
    fn url(&self) -> &str {
        &self.id
    }
    fn load(&self) -> usize {
        self.load.get()
    }
    fn increment_load(&self) {
        self.load.set(self.load.get() + 1)
    }
    fn is_available(&self) -> bool {
        self.healthy.get()
    }
    fn set_healthy(&self, b: bool) {
        self.healthy.set(b)
    }
}
type WorkerTokenInputs = HashMap<String, Arc<[Vec<u32>]>>;
// Adapted from router's src/policies/kv_aware.rs. Image inputs are unused.
#[derive(Clone, Copy)]
pub enum KvRequestTokens<'a> {
    Shared(Option<&'a [u32]>),
    PerWorker(&'a WorkerTokenInputs),
}
/// Prompts for one worker, borrowing the request's token storage.
pub(crate) enum WorkerPrompts<'a> {
    Single(&'a [u32]),
    Batch(&'a [Vec<u32>]),
}

impl<'a> WorkerPrompts<'a> {
    fn len(&self) -> usize {
        match self {
            Self::Single(_) => 1,
            Self::Batch(prompts) => prompts.len(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn iter(&self) -> impl ExactSizeIterator<Item = &'a [u32]> + '_ {
        (0..self.len()).map(|i| match self {
            Self::Single(tokens) => *tokens,
            Self::Batch(prompts) => prompts[i].as_slice(),
        })
    }

    fn single(&self) -> Option<&'a [u32]> {
        match self {
            Self::Single(tokens) => Some(tokens),
            Self::Batch([tokens]) => Some(tokens),
            Self::Batch(_) => None,
        }
    }

    // Equal text prompts already share a lookup. Price one copy and keep
    // the original batch length for prediction and reservation semantics.
    fn pricing_inputs(&self, can_repeat: bool) -> (usize, usize) {
        if let Self::Batch([first, rest @ ..]) = self {
            if can_repeat && !rest.is_empty() && rest.iter().all(|ids| ids == first) {
                return (1, self.len());
            }
        }
        (self.len(), 1)
    }

    fn input_tokens(&self) -> Option<usize> {
        (!self.is_empty()).then(|| self.iter().map(<[u32]>::len).fold(0, usize::saturating_add))
    }
}

impl<'a> KvRequestTokens<'a> {
    pub(crate) fn prompts_for(self, worker: &dyn Worker) -> WorkerPrompts<'a> {
        match self {
            Self::Shared(Some(ids)) => WorkerPrompts::Single(ids),
            Self::Shared(None) => WorkerPrompts::Batch(&[]),
            Self::PerWorker(inputs) => {
                WorkerPrompts::Batch(inputs.get(worker.base_url()).map_or(&[], AsRef::as_ref))
            }
        }
    }
}

#[cfg(feature = "candidate")]
use std::hash::{DefaultHasher, Hash, Hasher};
// From src/policies/mod.rs in router.
/// Configuration for cache-aware policy
#[derive(Debug, Clone)]
pub struct CacheAwareConfig {
    pub cache_threshold: f32,
    pub balance_abs_threshold: usize,
    pub balance_rel_threshold: f32,
    pub eviction_interval_secs: u64,
    /// Per-worker character budget in each model tree, enforced by periodic eviction.
    pub max_tree_size: usize,
}

impl Default for CacheAwareConfig {
    fn default() -> Self {
        Self {
            cache_threshold: 0.5,
            balance_abs_threshold: 32,
            balance_rel_threshold: 1.1,
            eviction_interval_secs: 30,
            max_tree_size: 1 << 25,
        }
    }
}

/// Ask the worker for live availability. P/D projections delegate this
/// check while isolating the mutable breaker handle.
pub(crate) fn get_healthy_worker_indices(workers: &[Arc<dyn Worker>]) -> Vec<usize> {
    workers
        .iter()
        .enumerate()
        .filter(|(_, w)| w.is_available())
        .map(|(idx, _)| idx)
        .collect()
}

/// Helper function to normalize model_id to a key for policy lookups.
///
/// Use "default" for unknown/empty model_ids for backward compatibility
#[inline]
pub(crate) fn normalize_model_key(model_id: &str) -> &str {
    if model_id.is_empty() || model_id == "unknown" {
        "default"
    } else {
        model_id
    }
}

/// Picks uniformly among tied candidates.
///
/// Equal scores carry no ranking evidence. Keeping the first candidate would
/// encode slice order as a preference: with an idle pool every cold request of
/// the same length has one cost, and all of them would land on the same worker.
pub(crate) fn pick_tied(candidates: &[usize]) -> Option<usize> {
    match candidates {
        [] => None,
        [only] => Some(*only),
        _ => Some(candidates[rand::rng().random_range(0..candidates.len())]),
    }
}

// Fixture and selection helpers from the policy unit tests.
fn cache_fixture(
    worker_count: usize,
    config: CacheAwareConfig,
) -> (CacheAwarePolicy, Vec<Arc<dyn Worker>>) {
    let policy = CacheAwarePolicy::with_config(CacheAwareConfig {
        eviction_interval_secs: 0,
        ..config
    });
    let workers: Vec<Arc<dyn Worker>> = (0..worker_count)
        .map(|i| {
            Arc::new(BasicWorker::new(
                format!("http://w{i}:8000"),
                WorkerType::Regular,
            )) as Arc<dyn Worker>
        })
        .collect();
    policy.init_workers(&workers);
    (policy, workers)
}

fn select_tokens(policy: &CacheAwarePolicy, workers: &[Arc<dyn Worker>], ids: &[u32]) -> usize {
    policy
        .select_worker_with_inputs(
            workers,
            KvRequestTokens::Shared(Some(ids)),
            Some("model"),
            None,
            None,
            "regular",
        )
        .unwrap()
}
