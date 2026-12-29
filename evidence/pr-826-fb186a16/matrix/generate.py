import random, struct
for seed in [1,2]:
 rnd=random.Random(seed)
 tokens=lambda n:[rnd.randrange(1000,50000) for _ in range(n)]
 with open(f'long-{seed}.bin','wb') as dst:
  for _ in range(40): dst.write(struct.pack('<4000I',*tokens(4000)))
  for _ in range(10):
   for p in rnd.choices(range(40),[1/(i+1) for i in range(40)],k=1200):
    dst.write(struct.pack('<65I',p,*tokens(64)))
