// Isolated policy replay for vllm-project/router issue 824.
#![allow(dead_code, private_interfaces, unexpected_cfgs)]
mod cache_routing;
mod tree;

use std::collections::VecDeque;
use std::io::{self, BufWriter, Read, Write};

include!("common.rs");
#[cfg(all(feature = "candidate", not(feature = "fixed")))]
include!("head.rs");
#[cfg(all(feature = "fixed", not(feature = "revised")))]
include!("fixed.rs");
#[cfg(feature = "revised")]
include!("revised.rs");
include!("drift.rs");
#[cfg(not(feature = "candidate"))]
include!("base.rs");
#[cfg(test)]
include!("checks.rs");

const PREFIX_TOKENS: usize = 4000;
const SUFFIX_TOKENS: usize = 64;
const TOKENS_PER_BLOCK: usize = 16;
const PREFIX_BLOCKS: usize = PREFIX_TOKENS / TOKENS_PER_BLOCK;
const PROMPT_BLOCKS: usize = (PREFIX_TOKENS + SUFFIX_TOKENS) / TOKENS_PER_BLOCK;
const CAPACITY: usize = 4000;
const REQUESTS: usize = 1200;

#[derive(Default)]
struct Model {
    // Each entry identifies a prefix, block position, and suffix incarnation.
    // Incarnation zero denotes a reusable prefix block.
    blocks: VecDeque<(usize, usize, usize)>,
    requests: usize,
    prefill: usize,
}

impl Model {
    fn serve(&mut self, prefix: usize, request: usize, common: usize) {
        // All blocks for a prefix are refreshed together, in reverse order.
        // Eviction therefore leaves a contiguous run of leading blocks.
        let before = self.blocks.len();
        // The leading common blocks use one shared ID across all 40 prefixes.
        // Every other reusable block, including the first divergent block,
        // is indexed by its own prefix ID. The suffix is unique per request.
        const SHARED: usize = usize::MAX;
        self.blocks
            .retain(|&(p, _, suffix)| suffix != 0 || (p != prefix && p != SHARED));
        let hit = before - self.blocks.len();
        for block in (0..PROMPT_BLOCKS).rev() {
            let suffix = if block < PREFIX_BLOCKS {
                0
            } else {
                request + 1
            };
            let parent = if block < common { SHARED } else { prefix };
            self.blocks.push_back((parent, block, suffix));
        }
        while self.blocks.len() > CAPACITY {
            self.blocks.pop_front();
        }
        self.requests += 1;
        self.prefill += PREFIX_TOKENS + SUFFIX_TOKENS - TOKENS_PER_BLOCK * hit;
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("drift") {
        return drift();
    }
    let shared = std::env::args().nth(1).as_deref() == Some("shared");
    let mut records = std::env::var_os("ROUTER_RECORDS").map(|path| {
        let file = std::fs::File::create_new(path).expect("open a new CSV");
        let mut out = BufWriter::new(file);
        writeln!(
            out,
            "window,request,prefix,worker,hit_blocks,prefill_tokens"
        )
        .unwrap();
        out
    });
    let mut data = Vec::new();
    io::stdin().read_to_end(&mut data).expect("read workload");
    let mut words = data
        .chunks_exact(4)
        .map(|v| u32::from_le_bytes(v.try_into().unwrap()));
    let mut next = || words.next().expect("truncated workload");
    let mut prefixes: Vec<Vec<u32>> = (0..40)
        .map(|_| (0..PREFIX_TOKENS).map(|_| next()).collect())
        .collect();
    let common = if shared { 1024 } else { 0 };
    let opening = prefixes[0][..common].to_vec();
    for tokens in &mut prefixes {
        tokens[..common].copy_from_slice(&opening);
    }
    let mut branches = std::collections::HashSet::new();
    for tokens in &prefixes {
        assert!(branches.insert(tokens[common..common + TOKENS_PER_BLOCK].to_vec()));
    }
    let (policy, mut workers) = cache_fixture(2, CacheAwareConfig::default());
    let mut models: Vec<Model> = (0..4).map(|_| Model::default()).collect();
    for window in 0..5 {
        if window == 2 {
            for i in 2..4 {
                let worker = Arc::new(BasicWorker::new(
                    format!("http://w{i}:8000"),
                    WorkerType::Regular,
                ));
                policy.add_worker(worker.as_ref());
                workers.push(worker);
            }
        }
        for model in &mut models {
            model.requests = 0;
            model.prefill = 0;
        }
        for request in 0..REQUESTS {
            let prefix = next() as usize;
            let mut ids = prefixes[prefix].clone();
            ids.extend((0..SUFFIX_TOKENS).map(|_| next()));
            let owner = if window < 2 {
                // Force identical pre-scale histories in the two implementations.
                let initial = prefix % 2;
                assert_eq!(select_tokens(&policy, &workers[initial..=initial], &ids), 0);
                initial
            } else {
                select_tokens(&policy, &workers, &ids)
            };
            let before = models[owner].prefill;
            models[owner].serve(
                prefix,
                REQUESTS * window + request,
                common / TOKENS_PER_BLOCK,
            );
            if let Some(out) = &mut records {
                let prefill = models[owner].prefill - before;
                let hits = (ids.len() - prefill) / TOKENS_PER_BLOCK;
                writeln!(out, "{window},{request},{prefix},{owner},{hits},{prefill}").unwrap();
            }
        }
        let counts: Vec<_> = models.iter().map(|m| m.requests).collect();
        let prefill: usize = models.iter().map(|m| m.prefill).sum();
        assert_eq!(counts.iter().sum::<usize>(), REQUESTS);
        println!("window {window}: worker counts {counts:?}, prefill {prefill}");
    }
    if let Some(out) = &mut records {
        out.flush().unwrap();
    }
    assert_eq!(words.next(), None, "unexpected trailing data");
}

#[test]
fn shared_blocks_are_credited_once() {
    let mut model = Model::default();
    let shared = 1024 / TOKENS_PER_BLOCK;
    model.serve(0, 0, shared);
    assert_eq!(model.prefill, 4064);
    model.serve(1, 1, shared);
    assert_eq!(model.prefill, 4064 + 3040);
    model.serve(0, 2, shared);
    assert_eq!(model.prefill, 4064 + 3040 + 64);
    assert_eq!(model.blocks.len(), 2 * PREFIX_BLOCKS - shared + 12);
    for id in 2..32 {
        model.serve(id, id + 1, shared);
    }
    assert_eq!(model.blocks.len(), CAPACITY);
    let old = model.prefill;
    model.serve(0, 33, shared);
    assert_eq!(model.prefill - old, 3040);
}
