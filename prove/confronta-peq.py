import numpy as np, sys
fs=48000
def biq_peak(f0,g,q):
    A=10**(g/40); w=2*np.pi*f0/fs; al=np.sin(w)/(2*q)
    b=[1+al*A,-2*np.cos(w),1-al*A]; a=[1+al/A,-2*np.cos(w),1-al/A]; return np.array(b)/a[0],np.array(a)/a[0]
def biq_hs(f0,g,q=0.7071):
    A=10**(g/40); w=2*np.pi*f0/fs; al=np.sin(w)/(2*q); c=np.cos(w); s=2*np.sqrt(A)*al
    b=[A*((A+1)+(A-1)*c+s),-2*A*((A-1)+(A+1)*c),A*((A+1)+(A-1)*c-s)]
    a=[(A+1)-(A-1)*c+s,2*((A-1)-(A+1)*c),(A+1)-(A-1)*c-s]; return np.array(b)/a[0],np.array(a)/a[0]
def H(ba,f):
    b,a=ba; z=np.exp(-1j*2*np.pi*f/fs); return (b[0]+b[1]*z+b[2]*z*z)/(a[0]+a[1]*z+a[2]*z*z)
for fn in sys.argv[1:]:
    d=np.array([[float(v) for v in l.split()] for l in open(fn) if l[0].isdigit()])
    f,m=d[:,0],d[:,1]
    exp=20*np.log10(np.abs(H(biq_peak(100,-8,4),f)*H(biq_peak(3000,4,1),f)*H(biq_hs(10000,-2),f)))-3
    e=m-exp
    print(fn)
    for lo,hi in ((25,300),(300,5000),(5000,16000)):
        s=(f>=lo)&(f<hi); print(f'  {lo}-{hi} Hz: scarto max {np.abs(e[s]).max():.3f} dB, medio {e[s].mean():+.3f}')
    ok=np.abs(e[(f>=25)&(f<16000)]).max()<0.5 and np.abs(e[(f>=300)&(f<16000)]).max()<0.15
    print(f"  {fn.split('/')[-1]}: {'ok' if ok else 'DIVERSA'}")
    for q in (50,100,200,1000,3000,10000,15000):
        k=np.argmin(np.abs(f-q)); print(f'  {f[k]:8.1f} Hz misurato {m[k]:+7.2f} previsto {exp[k]:+7.2f}')
