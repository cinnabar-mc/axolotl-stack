import os
import json,glob,sys,math,collections
def fit(path,start):
    """course changes: list of (step, course vector, position before), and the worst misfit of a kept course"""
    v=(0,0,0);p=start;c=None;ch=[];worst=0
    for n,row in enumerate(path):
        nv=[(row[i]-p[i]) for i in range(3)] if n else row[3:6]
        nv=row[3:6]
        course=[v[i]+(nv[i]-v[i])/0.2 for i in range(3)]
        if c is None or max(abs(course[i]-c[i]*1.025) for i in range(3))>0.0016:
            ch.append((n,[round(x,3) for x in course],[round(x,3) for x in p],round(math.sqrt(sum(x*x for x in course)),4)))
        else: worst=max(worst,max(abs(course[i]-c[i]*1.025) for i in range(3)))
        c=course;v=nv;p=row[:3]
    return ch,worst
if __name__=='__main__':
    for f in sorted(glob.glob(os.environ['BDS_RUNTIME']+f'/captures/technical/shulkers_{sys.argv[1]}-*Z.json'))[-1:]:
        d=json.load(open(f))
        for k,v in d.items():
            rows=v['rows'];s=[r[2] for r in rows if r[1]=='shot'];s.sort(key=lambda x:x['from']);fr=[x['from'] for x in s]
            print('==',k,len(s),'first',fr[:1],'iv',dict(collections.Counter(b-a for a,b in zip(fr,fr[1:]))),'hurt',collections.Counter(str(r[2]) for r in rows if r[1]=='hurt').most_common(2),'lift',set(str(r[2]) for r in rows if r[1]=='lift'), 'players',[r[2] for r in rows if r[1]=='player'][:3], v.get('errors',[])[:1])
            for x in s[:int(sys.argv[2])]:
                p0=[x['path'][0][i]-x['path'][0][i+3] for i in range(3)]
                ch,w=fit(x['path'],p0)
                print('  start',[round(a,4) for a in p0],'len',len(x['path']),'worst',round(w,5),'end',x['path'][-1])
                for c in ch: print('      ',c)
