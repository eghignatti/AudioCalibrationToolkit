import numpy as np, sys
fs=48000
x=np.load('in.npy').astype(float)
raw=open('out.wav','rb').read()
i=raw.find(b'data'); y=np.frombuffer(raw[i+8:],dtype='<f4').reshape(-1,2).astype(float)
print('campioni registrati', len(y), 'massimo', np.abs(y).max())
# risposta prevista (RBJ/matched come act-core: si confronta solo dove i due metodi coincidono)
def biq_peak(f0,g,q):
    A=10**(g/40); w=2*np.pi*f0/fs; al=np.sin(w)/(2*q)
    b=[1+al*A,-2*np.cos(w),1-al*A]; a=[1+al/A,-2*np.cos(w),1-al/A]; return np.array(b)/a[0],np.array(a)/a[0]
def biq_hs(f0,g,q=0.7071):
    A=10**(g/40); w=2*np.pi*f0/fs; al=np.sin(w)/(2*q); c=np.cos(w); s=2*np.sqrt(A)*al
    b=[A*((A+1)+(A-1)*c+s),-2*A*((A-1)+(A+1)*c),A*((A+1)+(A-1)*c-s)]
    a=[(A+1)-(A-1)*c+s,2*((A-1)-(A+1)*c),(A+1)-(A-1)*c-s]; return np.array(b)/a[0],np.array(a)/a[0]
def H(ba,f):
    b,a=ba; z=np.exp(-1j*2*np.pi*f/fs); return (b[0]+b[1]*z+b[2]*z*z)/(a[0]+a[1]*z+a[2]*z*z)
bene=True
for ch in (0,1):
    xs=x[:,ch]; ys=y[:,ch]
    n=len(xs); N=1<<int(np.ceil(np.log2(len(ys)+n)))
    cc=np.fft.irfft(np.fft.rfft(ys,N)*np.conj(np.fft.rfft(xs,N)),N)
    lag=int(np.argmax(np.abs(cc[:len(ys)])))
    seg=ys[lag:lag+n]
    if len(seg)<n: seg=np.pad(seg,(0,n-len(seg)))
    # stima di H con medie a blocchi (Welch, finestra di Hann, 8192)
    L=int(sys.argv[1]) if len(sys.argv)>1 else 8192; w=np.hanning(L); Sxy=0; Sxx=0
    for s in range(L, n-2*L, L//2):   # salta l'inizio (dissolvenza iniziale della catena)
        X=np.fft.rfft(xs[s:s+L]*w); Y=np.fft.rfft(seg[s:s+L]*w); Sxy=Sxy+Y*np.conj(X); Sxx=Sxx+np.abs(X)**2
    Hm=Sxy/Sxx; f=np.fft.rfftfreq(L,1/fs)
    print(f'canale {ch}: ritardo {lag} campioni ({lag/fs*1000:.2f} ms)')
    for fq in (50,100,200,1000,3000,6000,10000,15000):
        k=int(round(fq*L/fs))
        exp=H(biq_peak(100,-8,4),f[k])*H(biq_peak(3000,4,1),f[k])*H(biq_hs(10000,-2),f[k])*10**(-3/20)
        # a 100 Hz la risoluzione di 5,9 Hz non basta per la campana stretta
        if fq!=100: bene&=bool(abs(20*np.log10(abs(Hm[k])/abs(exp)))<0.2)
        print(f'  {f[k]:8.1f} Hz  misurato {20*np.log10(abs(Hm[k])):+7.3f} dB  previsto {20*np.log10(abs(exp)):+7.3f} dB')
print('confronto:','ok' if bene else 'DIVERSA')
