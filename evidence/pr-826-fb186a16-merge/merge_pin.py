"""Use a merged vllm-router CLI with two real loopback HTTP workers."""
import asyncio, json, sys, socket
from contextlib import asynccontextmanager
import aiohttp
from aiohttp import web

HOST='127.0.0.1'
def free_port():
    with socket.socket() as sock:
        sock.bind((HOST,0))
        return sock.getsockname()[1]

@asynccontextmanager
async def serve(binary,mode,urls,client):
    port=free_port()
    prom=free_port()
    while prom==port:
        prom=free_port()
    router=await asyncio.create_subprocess_exec(binary, '--host', HOST, '--port', str(port), '--prometheus-host', HOST,
        '--prometheus-port', str(prom), '--policy', 'cache_aware', '--session-affinity',mode,
        '--worker-urls',*urls, stdout=asyncio.subprocess.DEVNULL,stderr=asyncio.subprocess.DEVNULL)
    url=f'http://{HOST}:{port}'
    try:
        for _ in range(200):
            if router.returncode is not None:
                raise RuntimeError(f'router exited with {router.returncode}')
            try:
                async with client.get(url+'/health') as r:
                    if r.status==200: break
            except aiohttp.ClientError:
                pass
            await asyncio.sleep(.05)
        else:
            raise TimeoutError('router startup timeout')
        yield url
    finally:
        if router.returncode is None: router.kill()
        await router.wait()

async def run():
    workers=[]
    urls=[]
    status=[200,200]
    trace=[]
    release=asyncio.Event()
    arrived=asyncio.Event()
    def handler(index):
        async def handle(req):
            if req.method=='GET':
                return web.json_response({'data':[{'id':'m'}]})
            ids=(await req.json())['prompt']
            code=status[index]
            trace.append([ids[-1],index,code])
            if ids[-1]==44:
                arrived.set()
                await release.wait()
            if code==429: return web.json_response({'error':{'message':'busy'}},status=429)
            return web.json_response({'id':'x','object':'text_completion','created':0,'model':'m',
                'choices':[{'index':0,'text':'ok','finish_reason':'length'}]})
        return handle
    try:
        for i in range(2):
            app=web.Application()
            app.router.add_route('*','/{path:.*}',handler(i))
            runner=web.AppRunner(app,shutdown_timeout=1)
            await runner.setup()
            workers.append(runner)
            await web.TCPSite(runner,HOST,0).start()
            urls.append(f'http://{HOST}:{runner.addresses[0][1]}')
        async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=25)) as client:
            for mode in ('hard','soft'):
                trace.clear()
                status[:]=[200,200]
                async with serve(sys.argv[1],mode,urls[:1],client) as url:
                    async def request(turn):
                        body={'model':'m','prompt':[17]*2048+[turn],'max_tokens':1}
                        async with client.post(url+'/v1/completions',headers={'X-Session-ID':'test-826'},json=body) as r:
                            data=await r.read()
                            assert r.status==200,(mode,trace,r.status,data[:250])
                    await request(41)
                    async with client.post(url+'/add_worker',params={'url':urls[1]}) as r:
                        assert r.status==200,await r.text()
                    status[0]=429
                    await request(42)
                    status[0]=200
                    await request(43)
                    print(json.dumps({'mode':mode,'turn_worker_status':trace}),flush=True)
                    assert trace==[[41,0,200],[42,0,429],[42,1,200],[43,0,200]],trace
                    if mode=='soft':
                        trace.clear()
                        status[1]=429
                        busy=asyncio.create_task(request(44))
                        try:
                            await asyncio.wait_for(arrived.wait(),5)
                            await request(45)
                        finally:
                            release.set()
                            await busy
                        print(json.dumps({'mode':'soft under load','turn_worker_status':trace}),flush=True)
                        assert trace==[[44,0,200],[45,1,429],[45,0,200]],trace
    finally:
        release.set()
        for runner in workers: await runner.cleanup()

if __name__=='__main__': asyncio.run(run())
