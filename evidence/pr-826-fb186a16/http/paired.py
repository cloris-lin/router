import json, pathlib,sys,statistics
total=[0,0];both=[]
for path in sys.argv[1:]:
  folder=pathlib.Path(path)
  run=[]
  for p in [36095,36341]:
    for s in [1,2]:
      values=[]
      for variant in ('head','branch'):
        f=folder/f'{variant}-{p}-{s}.jsonl'
        if not f.exists(): break
        rows=[json.loads(l) for l in f.read_text().splitlines()]
        if len(rows)!=5: break
        assert all(r['failed']==0 and len(r['events'])==1200 and sum(r['prefill'])==sum(4064-16*e[2] for e in r['events']) for r in rows)
        rows=rows[2:]
        values.append([sum(sum(r[k]) for r in rows) for k in ('prefill','misses','revisits_after_eviction')]+[sum(r['switches'] for r in rows),sum(sum(r['requests'][2:]) for r in rows),sum(sum(r['requests']) for r in rows),rows[-1]['elapsed']])
      if len(values)!=2:continue
      a,b=values
      print(path,p,s,'head',a,'revised',b,'delta',b[0]-a[0])
      run.append([a[0],b[0]])
  if not run: continue
  sums=list(map(sum,zip(*run)))
  print(path,sums,'pct',round((sums[1]/sums[0]-1)*100,2))
  total=[n+x for n,x in zip(total,sums)]
  both+=run
if both:
 print('Overall',len(both),total,round((total[1]/total[0]-1)*100,3),'%','lower, equal, higher',*[sum((b>a)-(a>b)==k for a,b in both) for k in [-1,0,1]])
