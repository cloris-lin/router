from pathlib import Path
import sys, re
def method(s,name):
 i=re.search(r'^    (?:pub(?:\(crate\))? )?fn '+name+r'\(',s, flags=re.M).start()
 return s[i:s.index('\n    }',i)+6]+'\n'
root=Path(sys.argv[1])
s=(root/'src/policies/cache_aware.rs').read_text()
t=(root/'src/policies/mod.rs').read_text()
out=Path('boilerplate.rs').read_text().replace('fn increment_load(&self);','fn increment_load(&self);\n fn decrement_load(&self);').replace('fn increment_load(&self){self.load.set(self.load.get()+1)}','fn increment_load(&self){self.load.set(self.load.get()+1)}\n fn decrement_load(&self) {self.load.set(self.load.get().checked_sub(1).unwrap())}')
out+='''
#[allow(unused_imports)]
use std::{hash::{DefaultHasher, Hash, Hasher},num::NonZeroUsize,time::{Duration, Instant}};
#[allow(unused_imports)] use lru::LruCache;
#[allow(unused_imports)] use parking_lot::Mutex;
use rand::SeedableRng;
thread_local! { static DETERMINISTIC: std::cell::RefCell<rand::rngs::StdRng> = std::cell::RefCell::new(rand::rngs::StdRng::seed_from_u64(74)); }
'''
i=t.index('/// Configuration for cache-aware policy')
j=t.index('\n}',t.index('pub(crate) fn pick_tied('))+2
out+=t[i:j].replace('rand::rng().random_range(0..candidates.len())','DETERMINISTIC.with(|rng|rng.borrow_mut().random_range(0..candidates.len()))')+'\n'
i=s.index('const MIN_REBALANCE_TOKENS')
j=s.index('impl CacheAwarePolicy {',i)
out+=s[i:j]+'impl CacheAwarePolicy {\n'
for name in ['with_config','select_worker_with_inputs','prepare_selection','select_prepared','load_range','is_imbalanced','least_loaded','pick_least_loaded','record_selection','init_workers','add_worker']:
 out+=method(s,name)
out+='}\n'
out+=method(s,'select_tokens')
out+=Path('workload.rs').read_text()
Path('src/main.rs').write_text(out)
