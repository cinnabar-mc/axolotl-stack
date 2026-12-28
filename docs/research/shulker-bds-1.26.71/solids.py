import os
import json,glob,sys,collections,re
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from peek import parse
def table():
    f=sorted(glob.glob(os.environ['BDS_RUNTIME']+'/captures/technical/shulkers_solids-*Z.json'))[-1]
    v=json.load(open(f))['solids'];o=parse(f);T={'under':{},'over':{}};bad=collections.Counter();turn={}
    for r in v['rows']:
        if r[1]=='case':
            how,b,u,there,home=r[2]
            face=[e[2] for e in o.get(str(u),[]) if e[1]==65]
            if not u or not there or not home or not face: bad[how,bool(u),there,home,bool(face)]+=1;continue
            T[how][b]=face[-1]
        if r[1]=='turn': turn[r[2][1]]=[e[2] for e in o.get(str(r[2][0]),[]) if e[1]==65]
    return T,bad,turn,v.get('errors',[])
if __name__=='__main__':
    T,bad,turn,err=table()
    print({h:collections.Counter(T[h].values()) for h in T},bad,err[:2]);print(turn)
    holds={b for b,f in T['under'].items() if f==0};shuts={b for b,f in T['over'].items() if f!=0}
    both=set(T['under'])&set(T['over'])
    print('holds not shuts',sorted((holds-shuts)&both),'shuts not holds',sorted((shuts-holds)&both))
    t=open('crates/unastar-data/src/blocks.rs',encoding='utf8').read()
    P={}
    for m in re.finditer(r'BlockData \{(.*?)network_hashes',t,re.S):
        q=m[1];n=re.search(r'"minecraft:([a-z_0-9]+)"',q)
        if n: P[n[1]]={k:(re.search(k+r': ([^,]+),',q) or [0,None])[1] for k in('solid','is_transparent','material','blocks_motion','filter_light')}
    k=set(P)&set(T['under']);print(len(P),'known',len(k),'unknown',sorted(set(T['under'])-set(P))[:40])
    for key in ('solid','is_transparent'):
        c=collections.Counter((P[b][key],b in holds) for b in k);print(key,c)
    print('solid but no hold',sorted(b for b in k if P[b]['solid']=='true' and b not in holds)[:90]);print('holds but not solid',sorted(b for b in k if P[b]['solid']!='true' and b in holds)[:90])
