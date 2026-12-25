"""Minimal NBT and region reader; trusts nothing but the format."""
import gzip, struct, zlib, pathlib
class Long(int): pass
class R:
    def __init__(s, b): s.b, s.i = b, 0
    def u(s, f):
        v = struct.unpack_from(">" + f, s.b, s.i); s.i += struct.calcsize(">" + f); return v[0]
    def st(s):
        n = s.u("H"); v = s.b[s.i:s.i + n].decode("utf-8", "replace"); s.i += n; return v
    def val(s, t):
        if t == 1: return s.u("b")
        if t == 2: return s.u("h")
        if t == 3: return s.u("i")
        if t == 4: return s.u("q")
        if t == 5: return s.u("f")
        if t == 6: return s.u("d")
        if t == 8: return s.st()
        if t == 9:
            k, n = s.u("B"), s.u("i"); return [s.val(k) for _ in range(n)]
        if t == 10:
            d = {}
            while (k := s.u("B")): name = s.st(); d[name] = s.val(k)
            return d
        n = s.u("i"); f, w = {7: ("b", 1), 11: ("i", 4), 12: ("q", 8)}[t]
        v = struct.unpack_from(f">{n}{f}", s.b, s.i); s.i += n * w; return v
def parse(b): r = R(b); t = r.u("B"); r.st(); return r.val(t)
def region(path):
    b = pathlib.Path(path).read_bytes()
    if len(b) < 8192: return
    for i in range(1024):
        o = struct.unpack_from(">I", b, i * 4)[0] >> 8
        if not o: continue
        n, c = struct.unpack_from(">IB", b, o * 4096); d = b[o * 4096 + 5:o * 4096 + 4 + n]
        yield parse(zlib.decompress(d) if c == 2 else gzip.decompress(d) if c == 1 else d)
