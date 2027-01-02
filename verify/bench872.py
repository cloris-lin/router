"""Exercise Router #872 over typed HTTP. Python 3.10+ and aiohttp, no GPU.

python bench872.py --router target/debug/vllm-router --mode before
python bench872.py --router target/debug/vllm-router --mode after
"""
import argparse
import asyncio
import json
import random
import shutil
import statistics
import sys
import tempfile
from contextlib import AsyncExitStack
from pathlib import Path

from aiohttp import ClientError, ClientSession, ClientTimeout, TCPConnector, web

HOST = "127.0.0.1"
CHAT = "/v1/chat/completions"
WORKERS = 4
USERS = 200
FIELDS = ["X-User-ID", "session_params.session_id", "user", "session_id", "user_id"]


def engine(index, counters, timed):
    slots = asyncio.Semaphore(8)
    async def chat(request):
        body = await request.json()
        if not body.get("messages"):
            raise web.HTTPBadRequest(text="Expected chat messages")
        counters[index] += 1
        if timed:
            async with slots:
                await asyncio.sleep(1.0)
        message = {"role": "assistant", "content": str(index)}
        return web.json_response({
            "id": f"chatcmpl-{index}", "model": "mock", "object": "chat.completion",
            "created": 1, "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
        })

    async def metadata(request):
        replies = {
            "/health": {"status": "ok"},
            "/v1/models": {"object": "list", "data": [{"object": "model", "id": "mock"}]},
            "/get_server_info": {"worker_id": str(index), "dp_size": 1, "load_in_flight": 0},
            "/get_model_info": {"model": "mock", "vocab_size": 32000},
        }
        return web.json_response(replies[request.path])

    app = web.Application()
    app.router.add_post(CHAT, chat)
    for path in ("/health", "/v1/models", "/get_server_info", "/get_model_info"):
        app.router.add_get(path, metadata)
    return app


async def stop(proc):
    if proc.returncode is None:
        proc.terminate()
        try:
            await asyncio.wait_for(proc.wait(), 5)
        except asyncio.TimeoutError:
            proc.kill()
            await proc.wait()


def payload(field, value):
    if field == FIELDS[0]:
        return {"X-User-ID": value}, {}
    if field == FIELDS[1]:
        return {}, {"session_params": {"session_id": value}}
    return {}, {field: value}


async def experiment(args, log):
    executable = shutil.which(args.router)
    if not executable:
        raise FileNotFoundError(f"Cannot find executable {args.router!r}")
    port = args.port
    base = f"http://{HOST}:{port}"
    urls = [f"http://{HOST}:{port + 1 + i}" for i in range(WORKERS)]
    counters = [0] * WORKERS
    async with AsyncExitStack() as stack:
        for i in range(WORKERS):
            runner = web.AppRunner(engine(i, counters, args.timed), access_log=None)
            await runner.setup()
            stack.push_async_callback(runner.cleanup)
            await web.TCPSite(runner, HOST, port + 1 + i).start()
        proc = await asyncio.create_subprocess_exec(
            str(Path(executable).resolve()), "--host", HOST, "--port", str(port),
            "--prometheus-port", str(port + 9), "--policy", "consistent_hash",
            "--log-level", "error", "--worker-urls", *urls, stdout=log, stderr=log,
        )
        stack.push_async_callback(stop, proc)
        session = await stack.enter_async_context(ClientSession(
            connector=TCPConnector(limit=0 if args.timed else 16), timeout=ClientTimeout(total=15),
        ))

        async def ask(headers, fields, prompt):
            body = {"model": "mock", "messages": [{"role": "user", "content": prompt}], **fields}
            async with session.post(base + CHAT, json=body, headers=headers) as response:
                if response.status != 200:
                    raise RuntimeError(f"{CHAT} HTTP {response.status}: {(await response.text())[:500]}")
                data = await response.json(content_type=None)
                return int(data["choices"][0]["message"]["content"])

        async def ready():
            while proc.returncode is None:
                try:
                    await ask({}, {}, "warmup")
                    return
                except (ClientError, RuntimeError, asyncio.TimeoutError):
                    await asyncio.sleep(0.2)
            raise RuntimeError(f"Router exited during startup (status {proc.returncode})")

        try:
            await asyncio.wait_for(ready(), 60)
        except asyncio.TimeoutError as exc:
            raise RuntimeError("Router not ready for chat after 60 seconds") from exc

        if args.timed:
            # Seed 1, 200 samples with replacement over 20 s as in the issue.
            rng = random.Random(1)
            plan = sorted((rng.uniform(0, 20), rng.randrange(USERS)) for _ in range(200))
            loop = asyncio.get_running_loop()
            for field in FIELDS:
                counters[:] = [0] * WORKERS
                begin = loop.time()
                async def timed_call(at, uid):
                    await asyncio.sleep(max(0, begin + at - loop.time()))
                    start = loop.time()
                    idx = await ask(*payload(field, f"customer-1-{uid}"), f"Question of {uid}")
                    return idx, loop.time() - start
                rows = await asyncio.gather(*(timed_call(*item) for item in plan))
                times = sorted(row[1] for row in rows)
                if [sum(row[0] == i for row in rows) for i in range(WORKERS)] != counters:
                    raise RuntimeError("Observed and reported workers differ")
                print(json.dumps(dict(mode=args.mode, field=field, workers=counters,
                                      requests=len(rows), distinct_ids=len(set(uid for _, uid in plan)),
                                      median_s=round(statistics.median(times),3),
                                      p95_s=round(times[int(0.95*len(times))],3))),flush=True)
            return

        async def sweep(field, repeat, lower=()):
            counters[:] = [0] * WORKERS
            calls = []
            # Same ordering would let round robin mimic affinity when USERS % WORKERS == 0.
            ids = list(range(USERS))
            if repeat:
                random.Random(872 + len(lower)).shuffle(ids)
            for i in ids:
                headers, fields = payload(field, f"customer-{i:04d}")
                for subordinate in lower:
                    _, extra = payload(subordinate, f"other-{subordinate}-{USERS-i:04d}")
                    fields.update(extra)
                # A constant first prompt rules out distribution by message content.
                prompt = "hello" if not repeat else f"different follow-up {i}"
                calls.append(ask(headers, fields, prompt))
            observed = await asyncio.gather(*calls)
            routes = [None] * USERS
            for uid, worker in zip(ids, observed):
                routes[uid] = worker
            if counters != [routes.count(i) for i in range(WORKERS)] or sum(counters) != USERS:
                raise RuntimeError(f"{field}: worker counts disagree with returned IDs: {counters}")
            return routes, counters.copy()

        result = {"mode": args.mode, "urls": urls, "ids": USERS, "fields": {}, "priority": {}}
        failures = []
        reference = {}
        for field in FIELDS:
            first, n1 = await sweep(field, False)
            second, n2 = await sweep(field, True)
            reference[field] = first
            moved = sum(a != b for a, b in zip(first, second))
            result["fields"][field] = {"first": n1, "follow_up": n2, "changed_worker": moved}
            expected = 1 if args.mode == "before" and field in FIELDS[2:] else WORKERS
            if moved or len(set(first)) != expected:
                failures.append(f"{field}: expected {expected} active workers and no movement")
        for i, field in enumerate(FIELDS[:-1]):
            # Every lower-priority field has a different value than the key under test.
            mixed, counts = await sweep(field, True, FIELDS[i+1:])
            mismatches = sum(a != b for a, b in zip(reference[field], mixed))
            result["priority"][field] = {"mixed": counts, "mismatches": mismatches}
            if mismatches:
                failures.append(f"{field}: {mismatches} lower-priority overrides")
        result.update(total_requests=USERS * (3 * len(FIELDS) - 1), failures=failures)
        print(json.dumps(result, sort_keys=True), flush=True)
        if failures:
            raise RuntimeError("; ".join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--router", default="vllm-router")
    parser.add_argument("--mode", choices=("before", "after"), required=True)
    parser.add_argument("--port", type=int, default=21800)
    parser.add_argument("--timed", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryFile() as log:
        try:
            asyncio.run(asyncio.wait_for(experiment(args, log), timeout=240))
        except Exception:
            log.seek(max(0, log.tell() - 3000))
            print("Router log tail:", log.read().decode(errors="replace"), file=sys.stderr)
            raise


if __name__ == "__main__":
    main()
