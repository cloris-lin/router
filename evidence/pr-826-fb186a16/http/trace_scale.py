"""cache_aware: workers added with /add_worker get no requests while the older workers' prefix caches overflow.
The router is real. The workers are MODELLED: HTTP servers with an LRU prefix cache of 4000 blocks of 16 tokens, no GPU, no vLLM.
40 shared prefixes of 4000 tokens (250 blocks): they do not fit into the caches of 2 workers, but they fit into those of 4.
Needs aiohttp, uses 127.0.0.1 only. Usage: python trace_scale.py PATH_TO_VLLM_ROUTER [SEED] [RUN] [PORT_BASE]"""
import time, json, asyncio, collections, random, socket, subprocess, sys
import aiohttp
from aiohttp import web

SEED = int(sys.argv[2]) if len(sys.argv) > 2 else 1
rnd = random.Random(SEED)
tokens = lambda n: [rnd.randrange(1000, 50000) for _ in range(n)]
PREFIXES = [tokens(4000) for _ in range(40)]

RUN = sys.argv[3] if len(sys.argv) > 3 else "run"
BASE = int(sys.argv[4]) if len(sys.argv) > 4 else 36341
ports = iter(range(BASE, BASE + 4))
PIDS = {tuple(p[:8]): i for i,p in enumerate(PREFIXES)}
assert len(PIDS)==40
events = []
placement_seen = set()
start = time.monotonic()
def summary(name, failed):
    counts = [[0]*4 for _ in PREFIXES]
    misses = [[0]*4 for _ in PREFIXES]
    prefill = [[0]*4 for _ in PREFIXES]
    repeats = [[0]*4 for _ in PREFIXES]
    last = {}
    changes = [0] * 40
    for pid, worker, hit, t in events:
        counts[pid][worker]+=1
        prefill[pid][worker]+=4064-hit*16
        if hit < 250:
            misses[pid][worker]+=1
            if (pid,worker) in placement_seen: repeats[pid][worker]+=1
        placement_seen.add((pid,worker))
        if pid in last and last[pid] !=worker: changes[pid]+=1
        last[pid]=worker
    by_worker = lambda x: list(map(sum,zip(*x)))
    spread = [sum(v>0 for v in row) for row in counts]
    log=dict(name=name,failed=failed,elapsed=round(time.monotonic()-start,3),requests=by_worker(counts),prefill=by_worker(prefill),per_worker_prefixes=[sum(v>0 for v in col) for col in zip(*counts)],total_copies=sum(spread),duplicate_prefixes=sum(n>1 for n in spread),switches=sum(changes),misses=by_worker(misses),revisits_after_eviction=by_worker(repeats))
    print(json.dumps(log),flush=True)
    with open(RUN+'.jsonl','a') as f: print(json.dumps(dict(log,by_prefix_requests=counts,by_prefix_misses=misses,by_prefix_prefill=prefill,by_prefix_repeats=repeats,by_prefix_switches=changes,events=events)),file=f)
    events.clear()
def free_port():
    with socket.socket() as s: s.bind(("127.0.0.1", 0)); return s.getsockname()[1]
def blocks(ids):
    h, out = 0, []
    for i in range(0, len(ids) // 16 * 16, 16): h = hash((h, *ids[i:i + 16])); out.append(h)
    return out

class Worker:
    def __init__(self): self.port, self.requests, self.prefill = next(ports), 0, 0
    async def handle(self, request):
        if request.method == "GET": return web.json_response({"data": [{"id": "m"}]})
        ids = (await request.json())["prompt"]; keys = blocks(ids)
        async with self.gpu:
            hit = next((i for i, k in enumerate(keys) if k not in self.cache), len(keys))
            events.append((PIDS[tuple(ids[:8])],self.port-BASE,hit,round(time.monotonic()-start,3)))
            for k in reversed(keys): self.cache[k] = 1; self.cache.move_to_end(k)      # the end of a prompt is evicted first
            while len(self.cache) > 4000: self.cache.popitem(last=False)
            self.requests += 1; self.prefill += len(ids) - 16 * hit
            await asyncio.sleep((len(ids) - 16 * hit) / 400_000)
        await asyncio.sleep(0.03)
        return web.json_response({"id": "x", "object": "text_completion", "created": 0, "model": "m", "choices": [{"index": 0, "text": "ok", "finish_reason": "length"}]})
    async def start(self):
        self.cache, self.gpu = collections.OrderedDict(), asyncio.Lock()
        app = web.Application(client_max_size=1 << 24); app.router.add_route("*", "/{path:.*}", self.handle)
        self.runner = web.AppRunner(app, shutdown_timeout=1); await self.runner.setup()
        await web.TCPSite(self.runner, "127.0.0.1", self.port).start()

async def run(at_start):
    workers = [Worker() for _ in range(4)]; urls = [f"http://127.0.0.1:{w.port}" for w in workers]
    for w in workers: await w.start()
    async with aiohttp.ClientSession() as http:
        async def start_router(worker_urls):
            port = free_port()
            router = subprocess.Popen([sys.argv[1], "--host", "127.0.0.1", "--prometheus-host", "127.0.0.1", "--policy", "cache_aware", "--port", str(port), "--prometheus-port", str(free_port()),
                "--worker-urls", *worker_urls], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            while True:
                if router.poll() is not None: raise RuntimeError('router exited')
                try:
                    async with http.get(f"http://127.0.0.1:{port}/health") as r:
                        if r.status == 200: return router, f"http://127.0.0.1:{port}"
                except aiohttp.ClientError: pass
                await asyncio.sleep(0.5)
        async def traffic(name):                                    # 1200 requests, 8 in flight, popularity of prefix i ~ 1/i
            before, failed = [(w.requests, w.prefill) for w in workers], 0
            todo = iter([p + tokens(64) for p in rnd.choices(PREFIXES, [1 / (i + 1) for i in range(40)], k=1200)])
            async def client():
                nonlocal failed
                for ids in todo:
                    async with http.post(url + "/v1/completions", json={"model": "m", "prompt": ids, "max_tokens": 1}) as r: failed += r.status != 200
            await asyncio.gather(*(client() for _ in range(8)))
            summary(name, failed)
            print(f"  {name:22} prefill tokens {sum(w.prefill - b[1] for w, b in zip(workers, before)):7}   "
                  f"requests per worker {[w.requests - b[0] for w, b in zip(workers, before)]}   failed {failed}", flush=True)
        router, url = await start_router(urls[:at_start])
        try:
            await traffic("warm-up"); await traffic(f"{at_start} workers")
            if at_start < 4:
                for u in urls[at_start:]:
                    async with http.post(url + "/add_worker", params={"url": u}) as r: print("  /add_worker", r.status)
            for i in 1, 2, 3: await traffic(f"4 workers, window {i}")
        finally:
            router.kill(); router.wait()
            for w in workers: await w.runner.cleanup()

print(f"seed {SEED}; 1200 requests per line, 1200 x 64 = 76800 tokens are unavoidable")

print("router started with 2 workers, 2 more added:"); asyncio.run(run(2))

