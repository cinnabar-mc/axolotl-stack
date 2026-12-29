import os
import re,sys,json,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from wire import ticks
def parse(run,**k):
    """events: per unique id list of (tick,key,value)"""
    uid={};out=collections.defaultdict(list)
    for t,l in ticks(run,**k):
        if 'AddActorPacket(' in l:
            u=re.search(r'actor_unique_id: (-?\d+)',l)[1];rt=re.search(r'actor_runtime_id: (\d+)',l)[1];uid[rt]=u
            out[u].append((t,'add',re.search(r'actor_type: "minecraft:(\w+)',l)[1]))
        elif 'LevelSoundEventPacket(' in l:
            m=re.search(r'sound_event: "?([^",]+)"?, position: Vec3 \{ x: ([-\d.e]+), y: ([-\d.e]+), z: ([-\d.e]+) \}, data: (-?\d+), actor_identifier: "([^"]*)".*actor_unique_id: (-?\d+)',l)
            out[m[7]].append((t,'sound',m[1],[float(m[i]) for i in (2,3,4)],int(m[5]),m[6]))
            continue
        elif 'SetActorDataPacket(' in l: rt=re.search(r'actor_runtime_id: (\d+)',l)[1]
        else: continue
        u=uid.get(rt)
        for i,v in re.findall(r'id: (64|65|67|2), payload: \w+\(\w+ \{ type_: \w+, value: (-?\d+|\w+ \{[^}]*\})',l):
            out[u].append((t,int(i),v if not v.lstrip('-').isdigit() else int(v)))
    return out
if __name__=='__main__':
    run=sys.argv[1];o=parse(run)
    meta={v[1]:v for _,k,v in json.load(open(run))['idle']['rows'] if k=='is'}
    dur=[];gap=[];vals=collections.Counter();snd=collections.Counter();n=0;boat=collections.Counter()
    for u,(i,_,where) in meta.items():
        last=0;was=1;openat=None
        for e in o[u]:
            if e[1]==64:
                if e[2]==last: continue
                vals[where,e[2]]+=1
                if e[2]>0:
                    if where=='floor': gap.append(e[0]-was)
                    openat=e[0]
                else:
                    if where=='floor': dur.append(e[0]-openat)
                    was=e[0]
                last=e[2];chg=e[0]
            elif e[1]=='sound' and 'shulker' in e[2]: snd[e[2],e[0]-chg]+=1
    print(vals);print('dur',len(dur),sorted(collections.Counter(dur).items()))
    print('gap mean',sum(gap)/len(gap),min(gap),sorted(gap)[:20],'n',len(gap));print(snd)
    print('gap mod20',sorted(collections.Counter(g%20 for g in gap).items()))
    print([e for e in o[next(iter(meta))]][:24])
    print([ (k,v) for _,k,v in json.load(open(run))['idle']['rows'] if k.startswith('at')][:3], sum(k.startswith('at') for _,k,v in json.load(open(run))['idle']['rows']))
