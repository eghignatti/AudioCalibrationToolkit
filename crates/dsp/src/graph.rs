//! Il percorso del segnale completo, da ingressi a uscite.
//!
//! ```text
//! ingressi ─► matrice ─► gestione dei bassi ─► per canale: livello e polarità ─► ritardo ─►
//!            (riduzione   (passa-alto LR4 alle    EQ (biquad) ─► FIR (convoluzione) ─►
//!             o upmix)     casse, passa-basso     compensazione della latenza
//!                          LR4 sommato al sub)  ─► volume generale ─► limitatore ─► uscite
//! ```
//!
//! La parte che dipende dalla configurazione ([`Core`]) si prepara fuori dal thread audio
//! (alloca) e si installa con [`Graph::install`]. Il cambio avviene senza click: la nuova
//! configurazione gira prima "a vuoto" finché filtri e ritardi sono a regime (tempo calcolato
//! dai poli dei filtri, al più [`MAX_SETTLE_S`]), poi una dissolvenza incrociata a coseno di
//! [`FADE_MS`] passa dall'una all'altra. La vecchia si recupera con [`Graph::take_retired`] e si
//! libera fuori dal thread audio. Volume generale e limitatore restano fuori dal cambio (il
//! volume ha una sua rampa). Nel percorso audio non si alloca.

use crate::biquad::Cascade;
use crate::conv::Convolver;
use crate::delay::Delay;
use crate::limiter::{Limiter, LimiterConfig};
use act_core::filters::{Biquad, Filter, Kind, Q_BUTTERWORTH};

/// Durata della dissolvenza fra due configurazioni (ms).
pub const FADE_MS: f64 = 50.0;
/// Assestamento massimo prima della dissolvenza (s).
pub const MAX_SETTLE_S: f64 = 1.0;
/// Costante di tempo della rampa del volume generale (ms).
pub const VOLUME_MS: f64 = 10.0;

/// Un canale d'uscita.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelConfig {
    /// Livello (dB).
    pub gain_db: f64,
    pub invert: bool,
    pub mute: bool,
    /// Ritardo (ms).
    pub delay_ms: f64,
    /// EQ.
    pub filters: Vec<Filter>,
    /// Risposta all'impulso da applicare (alla frequenza del grafo).
    pub fir: Option<Vec<f32>>,
}

/// Gestione dei bassi nel grafo.
#[derive(Clone, Debug, PartialEq)]
pub struct BassConfig {
    /// Canale (d'uscita) del sub.
    pub sub: usize,
    /// Incrocio di ogni canale (Hz); `None` = gamma intera, niente al sub. Quello del sub non conta.
    pub xover: Vec<Option<f64>>,
    /// Livello dei bassi mandati al sub, rispetto al canale LFE (dB).
    pub sub_gain_db: f64,
    /// Passa-basso del canale LFE (Hz).
    pub lfe_lpf: f64,
}

/// Configurazione del grafo (la parte che cambia con il profilo).
#[derive(Clone, Debug, PartialEq)]
pub struct GraphConfig {
    pub fs: f64,
    /// Matrice `uscite × ingressi`.
    pub matrix: Vec<Vec<f64>>,
    pub bass: Option<BassConfig>,
    pub channels: Vec<ChannelConfig>,
    /// Ritardi con la frazione di campione.
    pub fractional_delay: bool,
    /// Partizione del convolutore (campioni; latenza dei canali con FIR).
    pub fir_block: usize,
}

impl GraphConfig {
    /// Configurazione neutra: ingressi passati alle uscite uguali, nessun filtro.
    pub fn passthrough(fs: f64, channels: usize) -> Self {
        GraphConfig {
            fs,
            matrix: (0..channels)
                .map(|o| (0..channels).map(|i| if i == o { 1.0 } else { 0.0 }).collect())
                .collect(),
            bass: None,
            channels: vec![ChannelConfig::default(); channels],
            fractional_delay: true,
            fir_block: 1024,
        }
    }

    pub fn inputs(&self) -> usize {
        self.matrix.first().map_or(0, |r| r.len())
    }

    pub fn outputs(&self) -> usize {
        self.channels.len()
    }
}

/// Catena di un canale.
struct Chain {
    gain: f64,
    delay: Delay,
    eq: Cascade,
    fir: Option<Convolver>,
    /// Compensazione della latenza rispetto al canale più lento.
    comp: Delay,
}

/// Gestione dei bassi pronta: per canale passa-alto e passa-basso LR4, passa-basso dell'LFE.
struct Bass {
    sub: usize,
    split: Vec<Option<(Cascade, Cascade)>>,
    lfe_lp: Cascade,
    sub_gain: f64,
}

/// La parte del grafo che dipende dalla configurazione.
pub struct Core {
    fs: f64,
    matrix: Vec<Vec<f64>>,
    inputs: usize,
    bass: Option<Bass>,
    chains: Vec<Chain>,
    work: Vec<Vec<f64>>,
    tmp: Vec<f64>,
    bass_sum: Vec<f64>,
    latency: usize,
    settle: usize,
    max_block: usize,
}

fn lr4(kind: Kind, f: f64, fs: f64) -> Cascade {
    let c: Biquad = Filter {
        on: true,
        kind,
        f,
        q: Q_BUTTERWORTH,
        g: 0.0,
    }
    .biquad(fs);
    Cascade::new([c, c])
}

impl Core {
    /// Prepara la configurazione (alloca: da fare fuori dal thread audio). `max_block`: blocco
    /// più lungo che [`Graph::process`] riceverà in una volta (i più lunghi si spezzano).
    pub fn new(cfg: &GraphConfig, max_block: usize) -> Core {
        let fs = cfg.fs;
        let n = cfg.outputs();
        let max_settle = (MAX_SETTLE_S * fs) as usize;
        let bass = cfg.bass.as_ref().filter(|b| b.sub < n).map(|b| {
            let split = (0..n)
                .map(|k| {
                    b.xover
                        .get(k)
                        .copied()
                        .flatten()
                        .filter(|_| k != b.sub)
                        .map(|f| (lr4(Kind::HighPass, f, fs), lr4(Kind::LowPass, f, fs)))
                })
                .collect();
            Bass {
                sub: b.sub,
                split,
                lfe_lp: lr4(Kind::LowPass, b.lfe_lpf, fs),
                sub_gain: 10f64.powf(b.sub_gain_db / 20.0),
            }
        });
        let firs: Vec<Option<Convolver>> = cfg
            .channels
            .iter()
            .map(|c| c.fir.as_ref().map(|h| Convolver::new(h, cfg.fir_block)))
            .collect();
        let own: Vec<usize> = firs.iter().map(|f| f.as_ref().map_or(0, Convolver::latency)).collect();
        let lat = own.iter().copied().max().unwrap_or(0);
        let max_delay = cfg.channels.iter().map(|c| c.delay_ms).fold(0.0, f64::max) / 1000.0 * fs;
        let chains: Vec<Chain> = cfg
            .channels
            .iter()
            .zip(firs)
            .zip(&own)
            .map(|((c, fir), &o)| {
                let gain = if c.mute {
                    0.0
                } else {
                    10f64.powf(c.gain_db / 20.0) * if c.invert { -1.0 } else { 1.0 }
                };
                let d = (c.delay_ms / 1000.0 * fs).max(0.0);
                Chain {
                    gain,
                    delay: Delay::new(d, cfg.fractional_delay, max_delay.ceil() as usize + 1),
                    eq: Cascade::new(c.filters.iter().filter(|f| f.on).map(|f| f.biquad(fs))),
                    fir,
                    comp: Delay::new((lat - o) as f64, false, lat - o),
                }
            })
            .collect();
        let settle = chains
            .iter()
            .map(|c| {
                c.delay.settle()
                    + c.eq.settle(max_settle)
                    + c.fir.as_ref().map_or(0, Convolver::settle)
                    + c.comp.settle()
            })
            .max()
            .unwrap_or(0)
            .min(max_settle)
            + bass.as_ref().map_or(0, |b| b.lfe_lp.settle(max_settle / 4));
        Core {
            fs,
            matrix: cfg.matrix.clone(),
            inputs: cfg.inputs(),
            bass,
            work: vec![vec![0.0; max_block]; n],
            tmp: vec![0.0; max_block],
            bass_sum: vec![0.0; max_block],
            // le linee di ritardo hanno tutte BASE campioni in più (frazione): latenza comune
            latency: lat + crate::delay::BASE * 2,
            settle: settle.min(max_settle),
            chains,
            max_block,
        }
    }

    /// Latenza (campioni): convoluzione più le due linee di ritardo fisse.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// Frequenza di campionamento per cui è preparata.
    pub fn fs(&self) -> f64 {
        self.fs
    }

    pub fn outputs(&self) -> usize {
        self.chains.len()
    }

    /// Elabora `n ≤ max_block` campioni: ingressi `f32`, risultato in `self.work`.
    fn process(&mut self, inputs: &[&[f32]], off: usize, n: usize) {
        for (o, row) in self.matrix.iter().enumerate() {
            let w = &mut self.work[o][..n];
            w.iter_mut().for_each(|v| *v = 0.0);
            for (i, &g) in row.iter().enumerate().take(self.inputs) {
                if g == 0.0 {
                    continue;
                }
                if let Some(x) = inputs.get(i) {
                    for (wv, xv) in w.iter_mut().zip(&x[off..off + n]) {
                        *wv += g * *xv as f64;
                    }
                }
            }
        }
        if let Some(Bass {
            sub,
            split,
            lfe_lp,
            sub_gain,
        }) = &mut self.bass
        {
            let bs = &mut self.bass_sum[..n];
            bs.iter_mut().for_each(|v| *v = 0.0);
            for (k, sp) in split.iter_mut().enumerate() {
                if let Some((hp, lp)) = sp {
                    let t = &mut self.tmp[..n];
                    t.copy_from_slice(&self.work[k][..n]);
                    lp.process(t);
                    for (b, v) in bs.iter_mut().zip(t.iter()) {
                        *b += *v;
                    }
                    hp.process(&mut self.work[k][..n]);
                }
            }
            let s = &mut self.work[*sub][..n];
            lfe_lp.process(s);
            for (v, b) in s.iter_mut().zip(bs.iter()) {
                *v += *b * *sub_gain;
            }
        }
        for (c, w) in self.chains.iter_mut().zip(self.work.iter_mut()) {
            let w = &mut w[..n];
            if c.gain == 0.0 {
                w.iter_mut().for_each(|v| *v = 0.0);
            } else if c.gain != 1.0 {
                w.iter_mut().for_each(|v| *v *= c.gain);
            }
            c.delay.process(w);
            c.eq.process(w);
            if let Some(f) = &mut c.fir {
                f.process(w);
            }
            c.comp.process(w);
        }
    }
}

/// Il grafo: configurazione attiva (e quella in arrivo), volume generale, limitatore.
pub struct Graph {
    fs: f64,
    cur: Option<Box<Core>>,
    next: Option<Box<Core>>,
    retired: Option<Box<Core>>,
    /// Campioni passati dall'installazione di `next`.
    next_age: usize,
    fade_len: usize,
    out: Vec<Vec<f64>>,
    volume: f64,
    volume_target: f64,
    vol_k: f64,
    limiter: Option<Limiter>,
    max_block: usize,
    channels: usize,
}

impl Graph {
    /// Grafo con `channels` uscite, blocchi fino a `max_block` campioni.
    pub fn new(fs: f64, channels: usize, max_block: usize, limiter: Option<LimiterConfig>) -> Graph {
        Graph {
            fs,
            cur: None,
            next: None,
            retired: None,
            next_age: 0,
            fade_len: ((FADE_MS / 1000.0 * fs) as usize).max(1),
            out: vec![vec![0.0; max_block]; channels],
            volume: 1.0,
            volume_target: 1.0,
            vol_k: 1.0 - (-1.0 / (VOLUME_MS / 1000.0 * fs)).exp(),
            limiter: limiter.map(|l| Limiter::new(&l, fs, channels)),
            max_block,
            channels,
        }
    }

    pub fn fs(&self) -> f64 {
        self.fs
    }

    /// Installa una nuova configurazione (preparata fuori dal thread audio con [`Core::new`], alla
    /// stessa frequenza, con lo stesso `max_block` e lo stesso numero di uscite). Restituisce quella che era in
    /// attesa e non è mai partita, da liberare fuori dal thread audio.
    pub fn install(&mut self, core: Box<Core>) -> Option<Box<Core>> {
        debug_assert_eq!(core.fs, self.fs);
        debug_assert_eq!(core.outputs(), self.channels);
        debug_assert_eq!(core.max_block, self.max_block);
        self.next_age = 0;
        self.next.replace(core)
    }

    /// Configurazione sostituita, da liberare fuori dal thread audio.
    pub fn take_retired(&mut self) -> Option<Box<Core>> {
        self.retired.take()
    }

    /// Volume generale (dB), raggiunto con una rampa.
    pub fn set_volume_db(&mut self, db: f64) {
        self.volume_target = 10f64.powf(db / 20.0);
    }

    /// Latenza totale (campioni) della configurazione attiva.
    pub fn latency(&self) -> usize {
        self.cur.as_ref().map_or(0, |c| c.latency()) + self.limiter.as_ref().map_or(0, Limiter::latency)
    }

    /// Riduzione del limitatore dall'ultima lettura (dB).
    pub fn take_limiter_reduction_db(&mut self) -> f64 {
        self.limiter.as_mut().map_or(0.0, Limiter::take_reduction_db)
    }

    /// Elabora un blocco: `inputs[i]` e `outputs[o]` lunghi uguali (qualsiasi lunghezza).
    pub fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]]) {
        let total = outputs.first().map_or(0, |o| o.len());
        let mut off = 0;
        while off < total {
            let n = (total - off).min(self.max_block);
            self.process_block(inputs, outputs, off, n);
            off += n;
        }
    }

    fn process_block(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], off: usize, n: usize) {
        let channels = self.channels;
        for o in self.out.iter_mut() {
            o[..n].iter_mut().for_each(|v| *v = 0.0);
        }
        if let Some(cur) = &mut self.cur {
            cur.process(inputs, off, n);
            for (o, w) in self.out.iter_mut().zip(&cur.work) {
                o[..n].copy_from_slice(&w[..n]);
            }
        }
        if let Some(next) = &mut self.next {
            next.process(inputs, off, n);
            // prima a vuoto finché è a regime, poi la dissolvenza (subito se non c'è nulla prima)
            let start = if self.cur.is_some() { next.settle } else { 0 };
            for i in 0..n {
                let age = self.next_age + i;
                let t = if age < start {
                    0.0
                } else {
                    ((age - start) as f64 / self.fade_len as f64).min(1.0)
                };
                if t > 0.0 {
                    let g = 0.5 - 0.5 * (std::f64::consts::PI * t).cos();
                    for (o, w) in self.out.iter_mut().zip(&next.work) {
                        o[i] = o[i] * (1.0 - g) + w[i] * g;
                    }
                }
            }
            self.next_age += n;
            // a dissolvenza finita la vecchia va nel posto dei ritirati; se è ancora occupato
            // (il controllo non l'ha svuotato) si continua a calcolarle entrambe, con la nuova al
            // 100 %, finché si libera: nel thread audio non si libera memoria
            if self.next_age >= start + self.fade_len && self.retired.is_none() {
                let done = self.next.take();
                self.retired = std::mem::replace(&mut self.cur, done);
            }
        }
        for i in 0..n {
            self.volume += (self.volume_target - self.volume) * self.vol_k;
            for o in self.out.iter_mut() {
                o[i] *= self.volume;
            }
        }
        if let Some(l) = &mut self.limiter {
            let mut refs: [&mut [f64]; 32] = Default::default();
            let mut k = 0;
            for o in self.out.iter_mut().take(32) {
                refs[k] = &mut o[..n];
                k += 1;
            }
            l.process(&mut refs[..k], n);
        }
        for (o, w) in outputs.iter_mut().zip(&self.out).take(channels) {
            for (d, s) in o[off..off + n].iter_mut().zip(&w[..n]) {
                *d = *s as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::filters::peq_response;

    fn run(g: &mut Graph, inputs: &[Vec<f32>], block: usize) -> Vec<Vec<f32>> {
        let n = inputs[0].len();
        let mut outs = vec![vec![0f32; n]; g.channels];
        let mut i = 0;
        while i < n {
            let e = (i + block).min(n);
            let ins: Vec<&[f32]> = inputs.iter().map(|x| &x[i..e]).collect();
            let mut o: Vec<&mut [f32]> = outs.iter_mut().map(|x| &mut x[i..e]).collect();
            g.process(&ins, &mut o);
            i = e;
        }
        outs
    }

    fn dft_db(x: &[f32], f: f64, fs: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * f / fs;
        let (mut re, mut im) = (0.0, 0.0);
        for (k, v) in x.iter().enumerate() {
            re += *v as f64 * (w * k as f64).cos();
            im -= *v as f64 * (w * k as f64).sin();
        }
        10.0 * (re * re + im * im).log10()
    }

    #[test]
    fn canale_con_livello_ritardo_e_eq() {
        let fs = 48000.0;
        let mut cfg = GraphConfig::passthrough(fs, 2);
        let fl = vec![Filter::peak(100.0, 4.0, -8.0), Filter::peak(3000.0, 1.0, 3.0)];
        cfg.channels[0] = ChannelConfig {
            gain_db: -6.0,
            delay_ms: 1.0,
            filters: fl.clone(),
            ..Default::default()
        };
        cfg.channels[1] = ChannelConfig {
            invert: true,
            ..Default::default()
        };
        let mut g = Graph::new(fs, 2, 512, None);
        g.install(Box::new(Core::new(&cfg, 512)));
        let n = 1 << 16;
        let mut x = vec![0f32; n];
        x[0] = 1.0;
        // il primo blocco installa (dissolvenza da silenzio): impulso dopo la dissolvenza
        let mut ins = vec![vec![0f32; n + 4800]; 2];
        ins[0][4800] = 1.0;
        ins[1][4800] = 1.0;
        let out = run(&mut g, &ins, 300);
        let lat = g.latency();
        let l: Vec<f32> = out[0][4800..].to_vec();
        // impulso del canale 0: ritardo 48 campioni + latenza fissa
        let peak = l
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .unwrap()
            .0;
        assert!((peak as i64 - (48 + lat) as i64).abs() <= 2, "{peak} {lat}");
        let expect = peq_response(&fl, &[100.0, 1000.0, 3000.0], fs);
        for (f, e) in [100.0, 1000.0, 3000.0].iter().zip(expect) {
            let m = dft_db(&l, *f, fs);
            assert!((m - (e - 6.0)).abs() < 0.01, "{f} Hz: {m} contro {}", e - 6.0);
        }
        // canale 1 invertito, solo latenza
        assert!((out[1][4800 + lat] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn gestione_dei_bassi_somma_piatta() {
        // L e sub con incrocio LR4 a 80 Hz, sub con i bassi di L a 0 dB: la somma L + sub è un
        // passa-tutto (modulo piatto)
        let fs = 48000.0;
        let mut cfg = GraphConfig::passthrough(fs, 2);
        cfg.bass = Some(BassConfig {
            sub: 1,
            xover: vec![Some(80.0), None],
            sub_gain_db: 0.0,
            lfe_lpf: 120.0,
        });
        cfg.matrix = vec![vec![1.0, 0.0], vec![0.0, 0.0]];
        let mut g = Graph::new(fs, 2, 1024, None);
        g.install(Box::new(Core::new(&cfg, 1024)));
        let n = 1 << 16;
        let mut ins = vec![vec![0f32; n + 4800]; 2];
        ins[0][4800] = 1.0;
        let out = run(&mut g, &ins, 1024);
        let sum: Vec<f32> = out[0][4800..].iter().zip(&out[1][4800..]).map(|(a, b)| a + b).collect();
        for f in [20.0, 50.0, 80.0, 120.0, 500.0, 5000.0] {
            assert!(dft_db(&sum, f, fs).abs() < 0.01, "{f} Hz: {}", dft_db(&sum, f, fs));
        }
        assert!(dft_db(&out[1][4800..], 1000.0, fs) < -60.0);
        assert!(dft_db(&out[0][4800..], 20.0, fs) < -20.0);
    }

    #[test]
    fn cambio_senza_scalini() {
        // seno continuo; si cambia livello e EQ: nessun salto fra un campione e l'altro più
        // grande di quelli del segnale stesso
        let fs = 48000.0;
        let mut g = Graph::new(fs, 1, 256, None);
        g.install(Box::new(Core::new(&GraphConfig::passthrough(fs, 1), 256)));
        let n = 96000;
        let x: Vec<f32> = (0..n)
            .map(|i| (2.0 * std::f64::consts::PI * 200.0 * i as f64 / fs).sin() as f32 * 0.5)
            .collect();
        let mut out = vec![0f32; n];
        let mut cfg = GraphConfig::passthrough(fs, 1);
        cfg.channels[0].gain_db = -12.0;
        cfg.channels[0].filters = vec![Filter::peak(200.0, 2.0, 6.0)];
        cfg.channels[0].delay_ms = 3.0;
        let mut i = 0;
        while i < n {
            let e = (i + 256).min(n);
            if i == 24064 {
                assert!(g.install(Box::new(Core::new(&cfg, 256))).is_none());
            }
            g.process(&[&x[i..e]], &mut [&mut out[i..e]]);
            i = e;
        }
        assert!(g.next.is_none());
        assert!(g.take_retired().is_some());
        let max_step = out
            .windows(2)
            .skip(3000)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        let sig_step = (2.0 * std::f64::consts::PI * 200.0 / fs * 0.5 * 2.0) as f32; // con l'EQ +6 dB
        assert!(max_step <= sig_step * 1.05, "{max_step} contro {sig_step}");
        // alla fine: −12 + 6 dB = −6 dB
        let tail = &out[n - 4800..];
        let amp = tail.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!((20.0 * (amp as f64 / 0.5).log10() + 6.0).abs() < 0.1, "{amp}");
    }

    #[test]
    fn fir_e_compensazione_della_latenza() {
        let fs = 48000.0;
        let mut cfg = GraphConfig::passthrough(fs, 2);
        cfg.fir_block = 256;
        cfg.channels[0].fir = Some(vec![0.0, 0.0, 0.5]);
        let mut g = Graph::new(fs, 2, 128, None);
        g.install(Box::new(Core::new(&cfg, 128)));
        let mut ins = vec![vec![0f32; 20000]; 2];
        ins[0][4800] = 1.0;
        ins[1][4800] = 1.0;
        let out = run(&mut g, &ins, 100);
        let lat = g.latency();
        assert_eq!(lat, 256 + 4);
        assert!((out[0][4800 + lat + 2] - 0.5).abs() < 1e-6);
        assert!((out[1][4800 + lat] - 1.0).abs() < 1e-6);
    }
}
