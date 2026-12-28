"""Per actor what the observer was told, by the script tick it belongs to."""
import os
import re, subprocess, json, sys, collections
from pathlib import Path
DUMP=os.environ['BDS_RUNTIME']+'/bin/bds-sweep-dump.exe'
def lines(run, names='AddActor,SetActorData,LevelSoundEvent,Text,LevelEvent,MoveActorDelta,ActorEvent,RemoveActor', player='BDSSweep'):
    p=Path(run).with_suffix('')/player/'packets.jsonl'
    return subprocess.run([DUMP,str(p),'--input-tick','--name',names],capture_output=True,check=True).stdout.decode('utf8','replace').splitlines()
def ticks(run, **k):
    t=None
    for l in lines(run,**k):
        m=re.search(r'bds-sweep:mark t(\d+) ',l)
        if m: t=int(m[1]); continue
        if t is not None: yield t,l
if __name__=='__main__':
    n=int(sys.argv[2]) if len(sys.argv)>2 else 20
    seen=collections.Counter()
    for t,l in ticks(sys.argv[1]):
        k=re.search(r'(\w+Packet)',l); k=k and k[1]
        seen[k]+=1
        if seen[k]<=3: print(t,l[:n*100])
    print(seen)
