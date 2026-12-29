from pathlib import Path
import csv,itertools,re,sys
variants=['head']+ (sys.argv[1:] or ['branch'])
headers=['variant','concurrency','warmup','urls','opening','seed','window','w0','w1','w2','w3','prefill','multi_owner','switches','misses','miss_on_switch','miss_same_owner']
rows=[]
for variant,concurrent,warmup,urls,opening,seed in itertools.product(variants,[1,8],['forced','dynamic'],['http','fixture'],['distinct','shared'],[1,2]):
 path=Path(f'long-{variant}-{concurrent}-{warmup}-{urls}-{opening}-{seed}.log')
 assert path.is_file(), path
 lines=path.read_text().splitlines()
 assert len(lines)==11,path
 for i,line in enumerate(lines[:-1]):
  nums=[int(x) for x in re.findall(r'\d+',line)]
  assert len(nums)==11 and nums[0]==i and sum(nums[1:5])==1200 and nums[8]==sum(nums[9:]),line
  rows.append(dict(zip(headers,[variant,concurrent,warmup,urls,opening,seed]+nums)))
with Path('long-windows.csv').open('w') as f:
 out=csv.DictWriter(f,fieldnames=headers);out.writeheader();out.writerows(rows)
totals=[]
metrics=headers[7:]
for n,variant,concurrent,warmup,urls,opening,seed in itertools.product([3,8],variants,[1,8],['forced','dynamic'],['http','fixture'],['distinct','shared'],[1,2]):
 key=dict(variant=variant,concurrency=concurrent,warmup=warmup,urls=urls,opening=opening,seed=seed)
 pick=[r for r in rows if all(r[k]==v for k,v in key.items()) and 2<=r['window']<n+2]
 assert len(pick)==n, key
 nums={k:sum(r[k] for r in pick) for k in metrics}
 reference=next((r for r in totals if r['variant']=='head' and r['post_windows']==n and all(r[k]==v for k,v in key.items() if k!='variant')),nums)
 totals.append(dict(post_windows=n,**key,**nums,delta_vs_head=nums['prefill']-reference['prefill']))
with Path('long-totals.csv').open('w') as f:
 out=csv.DictWriter(f,fieldnames=list(totals[0]));out.writeheader();out.writerows(totals)
print(len(rows),'windows',len(totals),'subtotals')
for n,variant,concurrent,warmup in itertools.product([3,8],variants[1:],[1,8],['forced','dynamic']):
 pick=[r for r in totals if r['post_windows']==n and r['variant']==variant and r['concurrency']==concurrent and r['warmup']==warmup]
 print(n,variant,concurrent,warmup,'prefill',sum(r['prefill'] for r in pick),'delta',sum(r['delta_vs_head'] for r in pick),'switches',sum(r['switches'] for r in pick),'misses',sum(r['misses'] for r in pick),'individual deltas', [r['delta_vs_head'] for r in pick])
 for r in pick:
  if r['delta_vs_head']!=0: print('  ',r['opening'],r['urls'],r['seed'],r['prefill'],r['delta_vs_head'])
