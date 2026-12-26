//! Limitatore true-peak con anticipo (look-ahead), comune a tutti i canali.
//!
//! - **Picco vero** (ITU-R BS.1770-4/5, allegato 2): il segnale si sovracampiona ×4 con un
//!   filtro polifase e si guarda il massimo anche fra un campione e l'altro, dove dopo la
//!   conversione analogica possono esserci picchi più alti di quelli dei campioni. Il filtro
//!   qui è un sinc con finestra di Kaiser (48 prese per fase) calcolato per qualsiasi frequenza
//!   di campionamento; la norma dà i coefficienti solo per 48 kHz.
//! - **Guadagno senza superare mai la soglia**: guadagno richiesto g = min(1, soglia/picco);
//!   minimo su una finestra di L campioni nel futuro (anticipo), poi rilascio esponenziale
//!   (solo verso l'alto), poi media mobile su L campioni. Ogni valore mediato copre il campione a
//!   cui si applica, quindi il guadagno non supera mai quello richiesto e cambia senza scalini
//!   (schema dei limitatori look-ahead; vedi anche D. Giannoulis, M. Massberg, J. D. Reiss,
//!   "Digital dynamic range compressor design — a tutorial and analysis", JAES 60(6), 2012).
//! - Canali legati (stesso guadagno per tutti): l'immagine stereo non si sposta.
//!
//! Limite noto: il contenuto vicino a Nyquist (sopra ~0,45·fs) nessun filtro finito lo
//! ricostruisce bene, e anche il ×4 legge fino a ~0,5 dB in meno per toni a 20 kHz (BS.1770). Con
//! 16 prese per fase un rumore bianco a piena banda 15 dB sopra la soglia usciva a +0,4 dBTP
//! (soglia −1); con 48 prese l'errore scende a ~0,2 dB. Con la musica (poca energia lassù) è
//! molto meno.
//!
//! Latenza: L + 23 campioni (anticipo più metà del filtro di sovracampionamento).

/// Prese per fase del filtro di sovracampionamento.
const TAPS: usize = 48;
/// Fasi (sovracampionamento ×4).
const PHASES: usize = 4;

/// Impostazioni del limitatore.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimiterConfig {
    /// Soglia (dB di picco vero, dBTP).
    pub ceiling_db: f64,
    /// Anticipo e attacco (ms).
    pub lookahead_ms: f64,
    /// Rilascio (ms, costante di tempo).
    pub release_ms: f64,
}

impl Default for LimiterConfig {
    fn default() -> Self {
        LimiterConfig {
            ceiling_db: -1.0,
            lookahead_ms: 5.0,
            release_ms: 150.0,
        }
    }
}

/// Filtro polifase di sovracampionamento ×4: `coef[p][k]`, uscita a n − TAPS/2 + p/4.
fn oversampling_filter() -> [[f64; TAPS]; PHASES] {
    let n = PHASES * TAPS + 1; // prototipo dispari, centro in 2·TAPS
    let c = (n - 1) as f64 / 2.0;
    let beta = 8.0;
    let i0 = |x: f64| {
        let (mut s, mut t) = (1.0, 1.0);
        for k in 1..40 {
            t *= (x / 2.0 / k as f64).powi(2);
            s += t;
        }
        s
    };
    // taglio al Nyquist d'origine: gli zeri del sinc cadono sui campioni, la fase 0 li riproduce
    let cutoff = 0.5 / PHASES as f64;
    let mut proto = vec![0.0; n];
    for (i, h) in proto.iter_mut().enumerate() {
        let x = i as f64 - c;
        let sinc = if x == 0.0 {
            2.0 * cutoff
        } else {
            (2.0 * std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * x)
        };
        let r = x / c;
        *h = sinc * i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0(beta);
    }
    let mut coef = [[0.0; TAPS]; PHASES];
    for (p, ph) in coef.iter_mut().enumerate() {
        for (k, v) in ph.iter_mut().enumerate() {
            *v = proto.get(PHASES * k + p).copied().unwrap_or(0.0);
        }
        // ogni fase con guadagno 1 in continua
        let s: f64 = ph.iter().sum();
        ph.iter_mut().for_each(|v| *v /= s);
    }
    coef
}

pub struct Limiter {
    ceiling: f64,
    l: usize,
    rel: f64,
    /// Coefficienti per fase, in ordine inverso (dal campione più vecchio al più nuovo).
    coef: [[f64; TAPS]; PHASES],
    /// Storia dei campioni per il sovracampionamento, per canale.
    /// Storia doppia (ogni campione scritto in `pos` e `pos + TAPS`): finestra sempre contigua.
    hist: Vec<[f64; 2 * TAPS]>,
    hpos: usize,
    /// Minimo mobile: coda di (indice, valore) a valori crescenti.
    dq: Vec<(u64, f64)>,
    dq_head: usize,
    dq_len: usize,
    t: u64,
    released: f64,
    /// Media mobile del guadagno.
    box_buf: Vec<f64>,
    box_pos: usize,
    box_sum: f64,
    box_count: usize,
    /// Ritardo dell'audio, per canale.
    delay: Vec<Vec<f64>>,
    dpos: usize,
    /// Riduzione di guadagno più forte dall'ultima lettura (dB, ≤ 0).
    min_gain: f64,
}

impl Limiter {
    pub fn new(cfg: &LimiterConfig, fs: f64, channels: usize) -> Self {
        let l = ((cfg.lookahead_ms / 1000.0 * fs).round() as usize).max(1);
        let rel = (-1.0 / (cfg.release_ms.max(1.0) / 1000.0 * fs)).exp();
        let d = l + TAPS / 2 - 1;
        Limiter {
            ceiling: 10f64.powf(cfg.ceiling_db / 20.0),
            l,
            rel,
            coef: oversampling_filter().map(|mut ph| {
                ph.reverse();
                ph
            }),
            hist: vec![[0.0; 2 * TAPS]; channels],
            hpos: 0,
            dq: vec![(0, 1.0); l + 1],
            dq_head: 0,
            dq_len: 0,
            t: 0,
            released: 1.0,
            box_buf: vec![1.0; l],
            box_pos: 0,
            box_sum: l as f64,
            box_count: 0,
            delay: vec![vec![0.0; d.max(1)]; channels],
            dpos: 0,
            min_gain: 1.0,
        }
    }

    /// Latenza (campioni).
    pub fn latency(&self) -> usize {
        self.l + TAPS / 2 - 1
    }

    /// Riduzione di guadagno più forte dall'ultima chiamata (dB), poi azzerata.
    pub fn take_reduction_db(&mut self) -> f64 {
        let g = self.min_gain;
        self.min_gain = 1.0;
        20.0 * g.log10()
    }

    /// Elabora `n` campioni di tutti i canali sul posto.
    pub fn process(&mut self, chans: &mut [&mut [f64]], n: usize) {
        let lat = self.latency();
        for i in 0..n {
            // 1) picco vero del campione che esce ora dal filtro (n − TAPS/2)
            let mut peak = 0.0f64;
            for (c, ch) in chans.iter().enumerate() {
                let h = &mut self.hist[c];
                h[self.hpos] = ch[i];
                h[self.hpos + TAPS] = ch[i];
                let w = &h[self.hpos + 1..self.hpos + 1 + TAPS];
                for ph in &self.coef {
                    let y: f64 = ph.iter().zip(w).map(|(a, b)| a * b).sum();
                    peak = peak.max(y.abs());
                }
            }
            self.hpos = (self.hpos + 1) % TAPS;
            let need = if peak > self.ceiling { self.ceiling / peak } else { 1.0 };
            // 2) minimo sulle ultime L richieste (= minimo sulle prossime L per il campione ritardato)
            let cap = self.dq.len();
            while self.dq_len > 0 {
                let back = (self.dq_head + self.dq_len - 1) % cap;
                if self.dq[back].1 >= need {
                    self.dq_len -= 1;
                } else {
                    break;
                }
            }
            let slot = (self.dq_head + self.dq_len) % cap;
            self.dq[slot] = (self.t, need);
            self.dq_len += 1;
            while self.dq[self.dq_head].0 + (self.l as u64) <= self.t {
                self.dq_head = (self.dq_head + 1) % cap;
                self.dq_len -= 1;
            }
            let m = self.dq[self.dq_head].1;
            self.t += 1;
            // 3) rilascio esponenziale verso 1, mai sopra il minimo
            self.released = m.min(1.0 - (1.0 - self.released) * self.rel);
            // 4) media mobile su L
            self.box_sum += self.released - self.box_buf[self.box_pos];
            self.box_buf[self.box_pos] = self.released;
            self.box_pos = (self.box_pos + 1) % self.l;
            self.box_count += 1;
            if self.box_count >= 4096 {
                self.box_sum = self.box_buf.iter().sum();
                self.box_count = 0;
            }
            let g = (self.box_sum / self.l as f64).min(1.0);
            self.min_gain = self.min_gain.min(g);
            // 5) audio ritardato della latenza, per il guadagno
            for (c, ch) in chans.iter_mut().enumerate() {
                let d = &mut self.delay[c];
                let x = ch[i];
                ch[i] = d[self.dpos] * g;
                d[self.dpos] = x;
            }
            self.dpos = (self.dpos + 1) % lat.max(1);
        }
    }

    pub fn reset(&mut self) {
        self.hist.iter_mut().for_each(|h| *h = [0.0; 2 * TAPS]);
        self.delay.iter_mut().for_each(|d| d.iter_mut().for_each(|v| *v = 0.0));
        self.dq_len = 0;
        self.released = 1.0;
        self.box_buf.iter_mut().for_each(|v| *v = 1.0);
        self.box_sum = self.l as f64;
    }
}

/// Picco vero di un segnale (dB), con sovracampionamento ×4 come il limitatore.
pub fn true_peak_db(x: &[f64]) -> f64 {
    let coef = oversampling_filter();
    let mut h = [0.0; TAPS];
    let mut peak = 0.0f64;
    for (i, v) in x.iter().chain(std::iter::repeat_n(&0.0, TAPS)).enumerate() {
        h[i % TAPS] = *v;
        for ph in &coef {
            let mut y = 0.0;
            for (k, cf) in ph.iter().enumerate() {
                y += cf * h[(i + TAPS - k) % TAPS];
            }
            peak = peak.max(y.abs());
        }
    }
    20.0 * peak.log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sovracampionamento_esatto_sui_campioni() {
        // la fase 0 riproduce i campioni (ritardati), le altre interpolano
        let c = oversampling_filter();
        let s: f64 = c[0].iter().sum();
        assert!((s - 1.0).abs() < 1e-12);
        let big = c[0].iter().cloned().fold(0.0, f64::max);
        assert!(big > 0.99, "{big}");
        // picco fra i campioni: sinusoide a fs/4 con fase di 45°: campioni a 0,707, picco vero 1
        let x: Vec<f64> = (0..2000)
            .map(|i| {
                // entrata e uscita dolci: un inizio brusco farebbe oscillare il filtro (Gibbs)
                let fade = (i.min(1999 - i) as f64 / 300.0).min(1.0);
                let w = 0.5 - 0.5 * (std::f64::consts::PI * fade).cos();
                w * (std::f64::consts::PI / 2.0 * i as f64 + std::f64::consts::PI / 4.0).sin()
            })
            .collect();
        let tp = true_peak_db(&x);
        assert!(tp.abs() < 0.01, "{tp}");
    }

    #[test]
    fn mai_sopra_la_soglia() {
        let fs = 48000.0;
        let cfg = LimiterConfig::default();
        let mut lim = Limiter::new(&cfg, fs, 2);
        let n = 48000;
        // colpi forti e improvvisi e sinusoidi alte, a blocchi irregolari
        let mut a: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 / fs;
                let burst = if (i / 4000) % 2 == 1 { 3.0 } else { 0.3 };
                burst * (2.0 * std::f64::consts::PI * 997.0 * t).sin() + if i % 9000 == 0 { 4.0 } else { 0.0 }
            })
            .collect();
        let mut b: Vec<f64> = (0..n)
            .map(|i| 1.5 * (2.0 * std::f64::consts::PI * 11025.0 * i as f64 / fs + 0.7).sin())
            .collect();
        let mut i = 0;
        while i < n {
            let e = (i + 333).min(n);
            let (x, y) = (&mut a[i..e], &mut b[i..e]);
            let len = x.len();
            lim.process(&mut [x, y], len);
            i = e;
        }
        let ceil = cfg.ceiling_db;
        // margine per il picco vero fra campioni con guadagno che cambia
        assert!(true_peak_db(&a) < ceil + 0.05, "{}", true_peak_db(&a));
        assert!(true_peak_db(&b) < ceil + 0.05, "{}", true_peak_db(&b));
        assert!(lim.take_reduction_db() < -6.0);
    }

    #[test]
    fn trasparente_sotto_la_soglia() {
        let fs = 48000.0;
        let mut lim = Limiter::new(&LimiterConfig::default(), fs, 1);
        let x: Vec<f64> = (0..10000).map(|i| 0.5 * (i as f64 * 0.05).sin()).collect();
        let mut y = x.clone();
        let len = y.len();
        lim.process(&mut [&mut y[..]], len);
        let l = lim.latency();
        let err = (0..x.len() - l).map(|i| (y[i + l] - x[i]).abs()).fold(0.0, f64::max);
        assert!(err < 1e-12, "{err}");
        assert_eq!(lim.take_reduction_db(), 0.0);
    }
}

#[cfg(test)]
mod reference {
    use super::*;

    /// Picco vero di riferimento: ×4 con sinc lungo (64 prese per fase, Kaiser β 10), bordi esclusi.
    pub fn ref_true_peak_db(x: &[f64]) -> f64 {
        let t = 64usize;
        let n = 4 * t + 1;
        let c = (n - 1) as f64 / 2.0;
        let i0 = |x: f64| {
            let (mut s, mut q) = (1.0, 1.0);
            for k in 1..60 {
                q *= (x / 2.0 / k as f64).powi(2);
                s += q;
            }
            s
        };
        let h: Vec<f64> = (0..n)
            .map(|i| {
                let u = (i as f64 - c) / 4.0;
                let s = if u == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u)
                };
                let r = (i as f64 - c) / c;
                s * i0(10.0 * (1.0 - r * r).max(0.0).sqrt()) / i0(10.0)
            })
            .collect();
        let mut peak = 0.0f64;
        for m in t..x.len() - t {
            for p in 0..4 {
                // uscita al tempo m + p/4
                let mut y = 0.0;
                for k in -(t as i64)..=(t as i64) {
                    let idx = 4 * k - p as i64 + c as i64;
                    if idx >= 0 && (idx as usize) < n {
                        y += h[idx as usize] * x[(m as i64 + k) as usize];
                    }
                }
                peak = peak.max(y.abs());
            }
        }
        20.0 * peak.log10()
    }

    #[test]
    fn rumore_bianco_molto_sopra_la_soglia() {
        let fs = 48000.0;
        let cfg = LimiterConfig::default();
        let mut lim = Limiter::new(&cfg, fs, 1);
        let mut seed = 1u64;
        let mut x: Vec<f64> = (0..48000)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                ((seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 6.0
            })
            .collect();
        let n = x.len();
        lim.process(&mut [&mut x[..]], n);
        let tp = ref_true_peak_db(&x[4800..]);
        eprintln!(
            "picco vero di riferimento {tp:.3} dBTP, stimato {:.3}",
            true_peak_db(&x[4800..])
        );
        // caso peggiore (vedi in cima): margine di 0,3 dB
        assert!(tp < cfg.ceiling_db + 0.3, "{tp}");
    }
}
