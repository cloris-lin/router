#![allow(dead_code, private_interfaces, unexpected_cfgs)]
mod tree;
mod cache_routing;
use std::sync::Arc;
use std::cell::Cell;
use std::collections::HashMap;
use dashmap::DashMap;
use rand::Rng;
use tracing::{debug,info};
use std::thread;
use tree::Tree;

struct RouterMetrics;
impl RouterMetrics {
 fn record_load_balancing_event(){}
 fn set_load_range(_:usize,_:usize){}
 fn record_prefix_routing_decision(_:&str,_:&str,_:&str){}
}
trait Worker {
 fn is_available(&self)->bool;
 fn url(&self)->&str;
 fn base_url(&self)->&str {self.url()}
 fn model_id(&self)->&str {"unknown"}
 fn load(&self)->usize;
 fn increment_load(&self);
 fn set_healthy(&self, value:bool);
 fn increment_processed(&self) {}
 fn record_processed_policy_decision(&self,_:&str) {}
}
enum WorkerType{Regular}
struct BasicWorker { id:String, load:Cell<usize>, healthy:Cell<bool> }
impl BasicWorker{
 fn new(id:String,_:WorkerType)->Self{ Self {id,load:Cell::new(0),healthy:Cell::new(true)} }
}
impl Worker for BasicWorker{
 fn url(&self)->&str {&self.id}
 fn load(&self)->usize {self.load.get()}
 fn increment_load(&self){self.load.set(self.load.get()+1)}
 fn is_available(&self)->bool {self.healthy.get()}
 fn set_healthy(&self,b:bool){self.healthy.set(b)}
}
type WorkerTokenInputs=HashMap<String,Arc<[Vec<u32>]>>;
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
