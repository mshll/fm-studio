"""Minimal PE reader: sections, address conversion, C strings."""
import struct


class PE:
    def __init__(s,path):
        d=s.d=open(path,'rb').read()
        pe=struct.unpack_from('<I',d,0x3c)[0]
        nsec=struct.unpack_from('<H',d,pe+6)[0]; opt=struct.unpack_from('<H',d,pe+20)[0]
        s.base=struct.unpack_from('<Q',d,pe+24+24)[0]
        s.secs=[]
        o=pe+24+opt
        for i in range(nsec):
            name=d[o:o+8].rstrip(b'\0').decode(); vs,va,rs,ra=struct.unpack_from('<IIII',d,o+8)
            s.secs.append((name,va,vs,ra,rs)); o+=40
    def off2va(s,off):
        for n,va,vs,ra,rs in s.secs:
            if ra<=off<ra+rs: return s.base+va+off-ra
    def va2off(s,v):
        r=v-s.base
        for n,va,vs,ra,rs in s.secs:
            if va<=r<va+max(vs,rs): return ra+r-va
    def cstr(s,v):
        o=s.va2off(v)
        if o is None: return None
        e=s.d.find(b'\0',o); return s.d[o:e].decode('latin1')
