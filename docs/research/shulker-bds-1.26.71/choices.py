import os
import json,glob,sys,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from flight import fit
def name(c):
    n=[i for i in range(3) if abs(c[i])>0.03]
    return ('+' if c[n[0]]>0 else '-')+'xyz'[n[0]] if len(n)==1 else 'aim'
if __name__=='__main__':
    f=sorted(glob.glob(os.environ['BDS_RUNTIME']+f'/captures/technical/shulkers_{sys.argv[1]}-*Z.json'))[-1]
    d=json.load(open(f))
    for k,v in d.items():
        first=collections.Counter();dur=collections.Counter()
        for r in v['rows']:
            if r[1]!='shot' or not r[2]['path']: continue
            x=r[2];p0=[x['path'][0][i]-x['path'][0][i+3] for i in range(3)]
            ch,w=fit(x['path'],p0);ch.append((len(x['path']),[1,1,1]))
            seq=[(name(a[1]),b[0]-a[0]) for a,b in zip(ch,ch[1:])]
            first[' '.join(f'{n}{t}' for n,t in seq[:3])]+=1
        print(k,sum(first.values()));[print('    ',n,c) for n,c in first.most_common(9)]
