import struct, capstone

class PE:
    def __init__(self, path):
        self.path=path
        self.data=open(path,'rb').read()
        d=self.data
        pe=struct.unpack_from('<I',d,0x3c)[0]
        nsec=struct.unpack_from('<H',d,pe+6)[0]
        optsz=struct.unpack_from('<H',d,pe+20)[0]
        self.base=struct.unpack_from('<I',d,pe+24+28)[0]
        self.sects=[]
        off=pe+24+optsz
        for i in range(nsec):
            name=d[off:off+8].rstrip(b'\0').decode(errors='replace')
            vsz,rva,rsz,raw=struct.unpack_from('<IIII',d,off+8)
            self.sects.append((name,rva,vsz,raw,rsz)); off+=40
        self.md=capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_32)
        self.md.detail=True
    def va2f(self,va):
        r=va-self.base
        for n,rva,vsz,raw,rsz in self.sects:
            if rva<=r<rva+max(vsz,rsz): 
                o=raw+(r-rva)
                return o if o<len(self.data) else None
        return None
    def f2va(self,fo):
        for n,rva,vsz,raw,rsz in self.sects:
            if raw<=fo<raw+rsz: return self.base+rva+(fo-raw)
        return None
    def sect(self,name):
        for s in self.sects:
            if s[0]==name: return s
        return None
    def read(self,va,n):
        f=self.va2f(va)
        return self.data[f:f+n] if f is not None else b''
    def dis(self,va,n=200,stop_ret=True):
        f=self.va2f(va); buf=self.data[f:f+n*8]
        out=[]
        for ins in self.md.disasm(buf,va):
            out.append(ins)
            if stop_ret and ins.mnemonic in ('ret','retn') : break
            if len(out)>=n: break
        return out
    def show(self,va,n=120,stop_ret=True,label=''):
        print(f"--- {label} 0x{va:08X} (file 0x{self.va2f(va):X}) ---")
        for i in self.dis(va,n,stop_ret):
            print("  0x%08X  %-24s %s %s"%(i.address,i.bytes.hex(),i.mnemonic,i.op_str))
    def callers(self,target_va):
        """find E8 rel32 calls and E9 jmps to target"""
        res=[]
        t=self.sect('.text'); lo,hi=t[3],t[3]+t[4]
        d=self.data
        i=lo
        while i<hi-5:
            op=d[i]
            if op in (0xE8,0xE9):
                rel=struct.unpack_from('<i',d,i+1)[0]
                va=self.f2va(i)
                if va is not None and va+5+rel==target_va:
                    res.append((va,'call' if op==0xE8 else 'jmp'))
            i+=1
        return res
    def xrefs_abs(self,target_va):
        """find absolute dword references to target_va anywhere"""
        res=[]; pat=struct.pack('<I',target_va); d=self.data; i=0
        while True:
            i=d.find(pat,i)
            if i<0: break
            res.append((i,self.f2va(i))); i+=1
        return res
