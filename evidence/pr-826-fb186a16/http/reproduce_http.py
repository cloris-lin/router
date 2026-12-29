"""CPU-only reproductions for vllm-project/router PR 826.

Run: python3 reproduce_http.py [--ports PORT0 PORT1] ROUTER [ROUTER ...]
Requires aiohttp. Starts mock HTTP workers on loopback. Both cases use CLI
defaults for retries, session affinity, thresholds, and health checks.
"""
import argparse
import asyncio
from contextlib import asynccontextmanager
import json
from pathlib import Path
import socket

import aiohttp
from aiohttp import web

HOST = "127.0.0.1"


def port():
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        return sock.getsockname()[1]


@asynccontextmanager
async def router(binary, client, urls):
    listen, metrics = port(), port()
    while metrics == listen:
        metrics = port()
    url = f"http://{HOST}:{listen}"
    process = await asyncio.create_subprocess_exec(
        str(binary.resolve()), "--policy", "cache_aware", "--host", HOST, "--port", str(listen),
        "--prometheus-host", HOST, "--prometheus-port", str(metrics),
        "--worker-urls", *urls, stdout=asyncio.subprocess.DEVNULL,
        stderr=asyncio.subprocess.DEVNULL)
    try:
        for _ in range(200):
            if process.returncode is not None:
                raise RuntimeError(f"Router exited with {process.returncode}")
            try:
                async with client.get(url + "/health") as resp:
                    if resp.status == 200:
                        break
            except aiohttp.ClientError:
                pass
            await asyncio.sleep(0.05)
        else:
            raise TimeoutError("Router startup")
        yield url
    finally:
        if process.returncode is None:
            process.kill()
        await process.wait()


async def main(args):
    arrivals = asyncio.Queue()
    attempts = []
    hold = asyncio.Event()
    hold.set()
    statuses = [200, 429]

    async def handle(req):
        if req.method == "GET":
            return web.json_response({"data": [{"id": "m"}]})
        if req.path != "/v1/completions":
            raise web.HTTPNotFound()
        ids = (await req.json())["prompt"]
        idx = req.app[worker_key]
        status = statuses[idx]
        attempts.append(idx)
        if not hold.is_set():
            arrivals.put_nowait((idx, ids[-1]))
            await hold.wait()
        if status == 429:
            return web.json_response({"error": {"message": "busy"}}, status=429)
        return web.json_response({"id": "x", "object": "text_completion", "created": 0,
                                  "model": "m", "choices": [
                                      {"index": 0, "text": "ok", "finish_reason": "length"}]})

    worker_key = web.AppKey("worker", int)
    runners = []
    urls = []
    try:
        for idx, listen in enumerate(args.ports):
            app = web.Application()
            app[worker_key] = idx
            app.router.add_route("*", "/{path:.*}", handle)
            runner = web.AppRunner(app, shutdown_timeout=1)
            runners.append(runner)
            await runner.setup()
            await web.TCPSite(runner, HOST, listen).start()
            urls.append(f"http://{HOST}:{runner.addresses[0][1]}")
        print(json.dumps({"workers": urls}), flush=True)
        async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=30)) as client:
            async def request(url, ids):
                async with client.post(url + "/v1/completions",
                                       json={"model": "m", "prompt": ids, "max_tokens": 1}) as resp:
                    await resp.read()
                    return resp.status

            async def burst(url, prompts):
                hold.clear()
                pending = []
                owners = []
                try:
                    for ids in prompts:
                        pending.append(asyncio.create_task(request(url, ids)))
                        idx, suffix = await asyncio.wait_for(arrivals.get(), timeout=5)
                        assert ids[-1] == suffix
                        owners.append(idx)
                finally:
                    hold.set()
                    codes = await asyncio.gather(*pending)
                assert codes == [200] * len(prompts), codes
                return [owners.count(i) for i in range(2)]

            for binary in args.routers:
                print(json.dumps({"router": str(binary)}), flush=True)
                statuses[:] = [200, 429]
                async with router(binary, client, urls[:1]) as url:
                    attempts.clear()
                    for i in range(1, 17):
                        status = await request(url, [i] * 1024)
                        assert status == 200
                    assert attempts == [0] * 16
                    async with client.post(url + "/add_worker", params={"url": urls[1]}) as resp:
                        assert resp.status == 200, await resp.text()
                    paths = {}
                    codes = []
                    for i in range(1, 17):
                        attempts.clear()
                        status = await request(url, [i] * 1024)
                        codes.append(status)
                        paths[i] = attempts.copy()
                    assert set(codes) <= {200, 429}
                    print(json.dumps({"case": "429", "ok": codes.count(200),
                                      "failed": codes.count(429), "paths": paths}), flush=True)
                statuses[:] = [200, 200]
                async with router(binary, client, urls) as url:
                    common = [42] * 1024
                    warm = await burst(url, [common + [i] * 3072 for i in (7, 8)])
                    assert warm == [1, 1], warm
                    results = {}
                    start = 1000
                    for size in (8, 32, 66):
                        prompts = [common + [i] * 512 for i in range(start, start + size)]
                        results[size] = await burst(url, prompts)
                        start += size
                    print(json.dumps({"case": "equal_match", "warm": warm,
                                      "all_200": True, "bursts": results}), flush=True)
    finally:
        hold.set()
        for runner in runners:
            await runner.cleanup()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ports", type=int, nargs=2, default=[0, 0])
    parser.add_argument("routers", type=Path, nargs="+")
    asyncio.run(main(parser.parse_args()))
