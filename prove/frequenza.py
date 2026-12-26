import sys,json,base64,numpy as np
FS=48000
# FL: EQ + ritardo; FR: FIR (due echi) senza EQ. I due canali devono restare allineati a 0,30 ms.
fir=np.zeros(300,'<f4'); fir[0]=0.8; fir[7]=0.3; fir[40]=-0.2
P=[(100,4,-8),(3000,1,4),(9000,2,-3)]
def pk(f0,q,g,f,fs):   # campana analogica (la "matched" di ACT la segue)
    A=10**(g/40); s=1j*f/f0; return (s*s+s*A/q+1)/(s*s+s/(A*q)+1)
a=sys.argv
if a[1]=='profilo':
    ch=lambda n,fl,d,h:{"nome":n,"livello_db":-3,"inverti":False,"muto":False,"ritardo_ms":d,"filtri":[{"tipo":"peaking","f":f,"q":q,"g":g,"on":True} for f,q,g in fl],"fir":h}
    json.dump({"act":"profilo","versione":1,"nome":"prova","nota":"","fs":FS,"ritardo_frazionario":True,"blocco_fir":256,"matrice":[[1,0],[0,1]],"bassi":None,
      "uscite":[ch("FL",P,0.3,None),ch("FR",[],0,base64.b64encode(fir.tobytes()).decode())]},open(a[2],'w'))
elif a[1]=='confronta':
    for fn in [x for x in a[2:] if x.endswith('.txt')]:
        d=np.array([[float(v) for v in l.split()] for l in open(fn) if l[0].isdigit()]); f,m=d[:,0],d[:,1]
        if 'FL' in fn: H=np.prod([pk(*p[:1],p[1],p[2],f,FS) for p in P],axis=0)
        else: H=np.array([np.sum(fir*np.exp(-2j*np.pi*x/FS*np.arange(len(fir)))) for x in f])
        e=m-(20*np.log10(abs(H))-3)
        ok=abs(e[(f>=25)&(f<16000)]).max()<0.25
        print(fn.split('/')[-1]+(': ok' if ok else ': DIVERSA'), '; '.join(f'{lo}-{hi} Hz: max {abs(e[(f>=lo)&(f<hi)]).max():.2f} dB' for lo,hi in ((25,300),(300,8000),(8000,16000))))
    p=[json.load(open(x)) for x in a[2:] if x.endswith('.json')]
    if p: print('fs dei punti',[x['fs'] for x in p])
