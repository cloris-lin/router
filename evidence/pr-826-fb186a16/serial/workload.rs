use std::collections::VecDeque;
struct Model { blocks:LruCache<usize,()>, requests:usize, cost:usize }
impl Model {
    fn serve(&mut self, prefix:usize, request:usize, shared:bool)->usize {
        let block=|b:usize| {
            if b>=250 { 11000+request*4+b-250 }
            else if shared && b<64 { 40*256+b }
            else { prefix*256+b }
        };
        let hit=(0..254).find(|&b| !self.blocks.contains(&block(b))).unwrap_or(254);
        for b in (0..254).rev(){self.blocks.put(block(b),());}
        self.requests+=1;
        let prefill=4064-16*hit;
        self.cost+=prefill;
        prefill
    }
}
fn main() {
    let args:Vec<String>=std::env::args().collect();
    let input=&args[1];
    let concurrent:usize=args[2].parse().unwrap();
    let shared=&args[3]=="shared";
    let addresses=&args[4];
    let forced=&args[5]=="forced";
    let config=CacheAwareConfig {eviction_interval_secs:0, balance_abs_threshold:64,balance_rel_threshold:1.5,..Default::default()};
    let policy=CacheAwarePolicy::with_config(config);
    let make=|i:usize| {
        let url=if addresses=="http" {format!("http://127.0.0.1:{}",36095+i)} else {format!("http://w{i}:8000")};
        Arc::new(BasicWorker::new(url,WorkerType::Regular)) as Arc<dyn Worker>
    };
    let mut workers:Vec<_>=(0..2).map(make).collect();
    policy.init_workers(&workers);
    let mut models:Vec<_>=(0..4).map(|_|Model{blocks:LruCache::new(NonZeroUsize::new(4000).unwrap()),requests:0,cost:0}).collect();
    let file=std::fs::read(input).unwrap();
    let mut words=file.chunks_exact(4).map(|b|u32::from_le_bytes(b.try_into().unwrap()));
    let mut prefixes:Vec<Vec<_>>=(0..40).map(|_|words.by_ref().take(4000).collect()).collect();
    if shared { let opening=prefixes[0][..1024].to_vec();for prefix in &mut prefixes { prefix[..1024].copy_from_slice(&opening); } }
    let mut last:[Option<usize>;40]=[None;40];
    let mut total=[0usize;6];
    let windows=(file.len()-40*4000*4)/(1200*65*4);
    for window in 0..windows {
        if window==2 {
            for i in 2..4 {
                let worker=make(i);
                policy.add_worker(worker.as_ref());
                workers.push(worker);
            }
        }
        for m in &mut models {m.requests=0;m.cost=0;}
        let mut active=VecDeque::<usize>::new();
        let mut seen=[0u32;40];
        let mut changes=0;
        let mut misses=0;
        let mut changes_missed=0;
        let mut miss_no_switch=0;
        for request in 0..1200 {
            if active.len()==concurrent { workers[active.pop_front().unwrap()].decrement_load(); }
            let p=words.next().unwrap() as usize;
            let mut ids=prefixes[p].clone();
            ids.extend(words.by_ref().take(64));
            let owner=if forced && window<2 {select_tokens(&policy,&workers[p%2..p%2+1],&ids); p%2} else {select_tokens(&policy,&workers,&ids)};
            let prefill=models[owner].serve(p,1200*window+request,shared);
            let changed=last[p].is_some_and(|old|old!=owner);
            if changed {changes+=1;}
            if prefill>64 {misses+=1; if changed {changes_missed+=1} else {miss_no_switch+=1}}
            if std::env::var_os("TRACE").is_some(){eprintln!("{window},{request},{p},{owner},{prefill},{}",workers[owner].load());}
            seen[p]|=1<<owner;
            last[p]=Some(owner);
            workers[owner].increment_load();
            active.push_back(owner);
        }
        while let Some(i)=active.pop_front() {workers[i].decrement_load();}
        let duplicated=seen.iter().filter(|bits|bits.count_ones()>1).count();
        let cost=models.iter().map(|m|m.cost).sum::<usize>();
        let counts=models.iter().map(|m|m.requests).collect::<Vec<_>>();
        println!("window {window}: counts {counts:?}, prefill {cost}, multi {duplicated}, switches {changes}, misses {misses} (switch {changes_missed}, same {miss_no_switch})");
        if window>=2 {
            for (slot,n) in total.iter_mut().zip([cost,duplicated,changes,misses,changes_missed,counts[2]+counts[3]]){*slot+=n;}
        }
    }
    println!("total {} {} {} {} {} {}: {} {} {} {} {} {}",args[0],input,concurrent,args[3],addresses,args[5],total[0],total[1],total[2],total[3],total[4],total[5]);
}
