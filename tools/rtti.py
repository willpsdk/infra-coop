import sys, struct, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE
def find_vtables(e, clsname):
    """clsname like 'CGameServer' -> list of (vtable_va, offset)"""
    pat=('.?AV%s@@'%clsname).encode()+b'\0'
    res=[]
    i=0
    while True:
        i=e.data.find(pat,i)
        if i<0: break
        td_f=i-8                       # TypeDescriptor starts 8 bytes before name
        td_va=e.f2va(td_f)
        i+=1
        if td_va is None: continue
        # find COLs referencing this TypeDescriptor (field +0x0C)
        for f,va in e.xrefs_abs(td_va):
            if f<4: continue
            col_f=f-0x0C
            col_va=e.f2va(col_f)
            if col_va is None: continue
            sig=struct.unpack_from('<I',e.data,col_f)[0]
            if sig!=0: continue
            off=struct.unpack_from('<I',e.data,col_f+4)[0]
            # find vtables whose [-4] == col_va
            for f2,va2 in e.xrefs_abs(col_va):
                vt=e.f2va(f2+4)
                if vt: res.append((vt,off,clsname))
    return res
if __name__=='__main__':
    e=PE(sys.argv[1])
    for c in sys.argv[2:]:
        r=find_vtables(e,c)
        if not r: print(f"{c}: not found")
        for vt,off,n in r: print(f"{c}: vtable 0x{vt:08X}  base-offset {off}")
