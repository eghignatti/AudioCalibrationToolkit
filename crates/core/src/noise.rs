//! Misura con rumore marrone e microfono in movimento (il metodo di Drizza, vedi
//! [`crate::drizza`]): una cassa alla volta suona rumore marrone per qualche secondo mentre il
//! microfono si muove piano nella zona d'ascolto. Si confronta lo spettro registrato con quello
//! suonato (stesso orologio: il segnale mandato è noto esattamente) e si ottiene la risposta in
//! potenza mediata sul percorso del microfono: |H(f)|² medio, cioè la media spaziale della
//! stanza in quella zona, in un'unica misura.
//!
//! Analisi: spettri di Welch (finestre di Hann di 0,34 s, metà sovrapposte) della
//! registrazione e del segnale nello stesso tratto, rapporto delle potenze medie. Il tratto
//! salta l'inizio e la fine (dissolvenze del rumore, latenza, stanza che si riempie): con il
//! rumore stazionario non serve allineare i due segnali. Prima del primo canale 1 s di silenzio
//! dà il rumore di fondo, nelle stesse unità della risposta. Non c'è fase né risposta
//! all'impulso: niente ritardi, polarità, finestra variabile o curva sul suono diretto.
//!
//! Il rumore è quello di Drizza (`BrownNoiseGenerator`): passeggiata casuale (passo 0,025,
//! limitata a ±1, ×0,35), passa-alto a 25 Hz e passa-basso al limite alto, 2° ordine; qui con un
//! generatore pseudo-casuale proprio, dissolvenze di 200 ms e picco riportato a 1.

use crate::cal::{MicCal, cal_on_grid};
use crate::compute::ChannelMeas;
use crate::drizza::{LOW_HZ, effective_high};
use crate::filters::{Biquad, Kind, Q_BUTTERWORTH};
use crate::grid::grid;
use crate::import::{FreqPoint, FreqResponse};
use realfft::RealFftPlanner;

/// Silenzio iniziale per il rumore di fondo (s).
pub const LEAD: f64 = 1.0;
/// Silenzio fra un canale e l'altro (s): la coda della stanza si spegne.
pub const GAP: f64 = 0.6;
/// Coda dopo l'ultimo canale (s).
pub const TAIL: f64 = 0.4;
/// Tratto saltato all'inizio e alla fine di ogni canale (s).
pub const SKIP: f64 = 0.4;
/// Dissolvenze del rumore (s).
pub const FADE: f64 = 0.2;
/// Durata predefinita per canale (s).
pub const DEFAULT_SECONDS: f64 = 15.0;
/// Finestra di Welch a 48 kHz (campioni; 2,9 Hz).
const WELCH: usize = 16384;
/// Finestra di Welch (campioni) alla frequenza `fs`: circa la stessa durata, quindi la stessa
/// risoluzione nei bassi, a tutte le frequenze.
fn welch_len(fs: f64) -> usize {
    WELCH << (fs / 48000.0).log2().round().clamp(0.0, 4.0) as u32
}

/// Rapporto segnale/rumore sotto cui il canale non ha segnale (dB).
pub const NO_SIGNAL_DB: f64 = 10.0;

/// Tempi di una misura con `channels` canali in fila, `seconds` di rumore ciascuno.
#[derive(Clone, Debug, PartialEq)]
pub struct NoisePlan {
    pub fs: f64,
    pub channels: usize,
    pub seconds: f64,
}

impl NoisePlan {
    pub fn new(fs: f64, channels: usize, seconds: f64) -> NoisePlan {
        NoisePlan { fs, channels, seconds }
    }

    fn n(&self, s: f64) -> usize {
        (s * self.fs).round() as usize
    }

    /// Campione in cui parte il rumore del canale `i`.
    pub fn start(&self, i: usize) -> usize {
        self.n(LEAD + i as f64 * (self.seconds + GAP))
    }

    /// Campioni di rumore per canale.
    pub fn noise_len(&self) -> usize {
        self.n(self.seconds)
    }

    /// Lunghezza della riproduzione e della registrazione.
    pub fn len(&self) -> usize {
        self.start(self.channels) + self.n(TAIL)
    }

    pub fn is_empty(&self) -> bool {
        self.channels == 0
    }

    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.fs
    }
}

/// Generatore pseudo-casuale (xorshift64*): uniforme in [−1, 1).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let x = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (x >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }
}

/// Rumore marrone di `n` campioni come quello di Drizza, con dissolvenze e picco 1.
pub fn brown_noise(fs: f64, n: usize, seed: u64) -> Vec<f32> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let hp = Biquad::design(Kind::HighPass, LOW_HZ, Q_BUTTERWORTH, 0.0, fs);
    let lp = Biquad::design(Kind::LowPass, effective_high(fs), Q_BUTTERWORTH, 0.0, fs);
    let mut s = [[0.0f64; 2]; 2];
    let run = |b: &Biquad, z: &mut [f64; 2], x: f64| {
        // forma diretta II trasposta
        let y = b.b0 * x + z[0];
        z[0] = b.b1 * x - b.a1 * y + z[1];
        z[1] = b.b2 * x - b.a2 * y;
        y
    };
    let mut brown = 0.0f64;
    let fade = ((FADE * fs) as usize).max(1);
    let mut v: Vec<f64> = (0..n)
        .map(|i| {
            brown = (brown + rng.next() * 0.025).clamp(-1.0, 1.0);
            let (a, b) = s.split_at_mut(1);
            let x = run(&hp, &mut a[0], brown * 0.35);
            let y = run(&lp, &mut b[0], x);
            let f = (i.min(n - 1 - i) as f64 / fade as f64).min(1.0);
            y * f
        })
        .collect();
    let peak = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if peak > 0.0 {
        v.iter_mut().for_each(|x| *x /= peak);
    }
    v.into_iter().map(|x| x as f32).collect()
}

/// Spettro di potenza medio (Welch, Hann, metà sovrapposte) di `x`: `len/2 + 1` valori.
fn welch(x: &[f32], len: usize, planner: &mut RealFftPlanner<f64>) -> Option<Vec<f64>> {
    if x.len() < len {
        return None;
    }
    let fft = planner.plan_fft_forward(len);
    let w: Vec<f64> = (0..len)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / len as f64).cos())
        .collect();
    let mut acc = vec![0.0; len / 2 + 1];
    let (mut inp, mut out) = (fft.make_input_vec(), fft.make_output_vec());
    let mut n = 0;
    let mut s = 0;
    while s + len <= x.len() {
        for (i, v) in inp.iter_mut().enumerate() {
            *v = x[s + i] as f64 * w[i];
        }
        fft.process(&mut inp, &mut out).ok()?;
        for (a, c) in acc.iter_mut().zip(&out) {
            *a += c.norm_sqr();
        }
        n += 1;
        s += len / 2;
    }
    acc.iter_mut().for_each(|a| *a /= n as f64);
    Some(acc)
}

/// Ritardo (campioni) della registrazione `y` rispetto al segnale `x` (picco della correlazione,
/// fra 0 e 1 s): con i due tratti allineati ogni finestra di Welch vede lo stesso rumore nei due
/// segnali e il rapporto non ha la variazione casuale dello spettro del rumore.
fn delay_of(x: &[f32], y: &[f32], fs: f64) -> usize {
    let max = (fs as usize).min(y.len().saturating_sub(1));
    let n = x.len().min(1 << 18).min(y.len().saturating_sub(max));
    if n < welch_len(fs) {
        return 0;
    }
    let size = crate::fft::pow2((n + max) as f64 * 2.0);
    let a: Vec<f64> = x[..n].iter().map(|v| *v as f64).collect();
    let b: Vec<f64> = y[..n + max].iter().map(|v| *v as f64).collect();
    let (fa, fb) = (crate::fft::rfft(&a, size), crate::fft::rfft(&b, size));
    let mut c: Vec<_> = fa.iter().zip(&fb).map(|(p, q)| p.conj() * q).collect();
    let r = crate::fft::irfft(&mut c, size);
    (0..=max)
        .max_by(|&i, &j| r[i].abs().total_cmp(&r[j].abs()))
        .unwrap_or(0)
}

/// Rapporto di due spettri di potenza (dB) portato sulla griglia di ACT.
fn ratio_on_grid(num: &[f64], den: &[f64], fs: f64) -> Vec<f64> {
    let df = fs / welch_len(fs) as f64;
    let pts: Vec<FreqPoint> = (1..num.len())
        .filter(|&k| den[k] > 0.0)
        .map(|k| FreqPoint {
            f: k as f64 * df,
            db: 10.0 * (num[k].max(1e-30) / den[k]).log10(),
            phase_deg: None,
            coherence: None,
        })
        .collect();
    FreqResponse { pts }
        .on_grid(None)
        .map_or_else(|| vec![-200.0; grid().len()], |g| g.mag)
}

/// Avvisi della misura col rumore.
#[derive(Clone, Debug, PartialEq)]
pub enum NoiseWarning {
    /// Più di 10 campioni sopra 0,98.
    Clipped { samples: usize },
    /// Rapporto segnale/rumore basso (dB) sul canale `index`.
    WeakSignal { index: usize, snr: f64 },
    /// Il canale `index` non si sente.
    NoSignal { index: usize },
}

/// Risultato: un [`ChannelMeas`] per canale, come i punti con lo sweep (modulo in `mag`, fase
/// nulla, `arrival` = 0 se c'è segnale, `None` se no, nessuna risposta all'impulso).
#[derive(Clone, Debug)]
pub struct NoiseMeas {
    pub channels: Vec<ChannelMeas>,
    pub peak_dbfs: f64,
    pub noise_dbfs: f64,
    pub warnings: Vec<NoiseWarning>,
}

/// Analizza la registrazione: `played[i]` è il segnale suonato dal canale `i` (già al suo
/// livello), che parte a `plan.start(i)`.
pub fn analyze_noise(rec: &[f32], plan: &NoisePlan, played: &[Vec<f32>], cal: Option<&MicCal>) -> NoiseMeas {
    let fs = plan.fs;
    let mut planner = RealFftPlanner::<f64>::new();
    let g = grid();
    let mut warnings = Vec::new();
    let clipped = rec.iter().filter(|v| v.abs() > 0.98).count();
    if clipped > 10 {
        warnings.push(NoiseWarning::Clipped { samples: clipped });
    }
    let peak = rec.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
    let lead = &rec[(0.1 * fs) as usize..((LEAD - 0.05) * fs) as usize];
    let noise_rms = (lead.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / lead.len() as f64).sqrt();
    let len = welch_len(fs);
    let p_noise = welch(lead, len, &mut planner);
    let calg = cal_on_grid(cal);
    let skip = (SKIP * fs) as usize;
    let mut channels = Vec::new();
    for (i, x) in played.iter().enumerate() {
        let s = plan.start(i) + delay_of(x, &rec[plan.start(i).min(rec.len())..], fs);
        let (a, b) = (skip, x.len().saturating_sub(skip));
        let b = b.min(rec.len().saturating_sub(s));
        let pr = (b > a).then(|| welch(&x[a..b], len, &mut planner)).flatten();
        let py = (b > a).then(|| welch(&rec[s + a..s + b], len, &mut planner)).flatten();
        let (Some(pr), Some(py)) = (pr, py) else {
            warnings.push(NoiseWarning::NoSignal { index: i });
            channels.push(silent());
            continue;
        };
        let mag: Vec<f64> = ratio_on_grid(&py, &pr, fs)
            .iter()
            .zip(&calg)
            .map(|(m, c)| m - c)
            .collect();
        let noise: Vec<f64> = match &p_noise {
            Some(pn) => ratio_on_grid(pn, &pr, fs)
                .iter()
                .zip(&calg)
                .map(|(m, c)| m - c)
                .collect(),
            None => Vec::new(),
        };
        // rapporto segnale/rumore complessivo nella banda utile (potenze sommate 50 Hz–16 kHz)
        let df = fs / welch_len(fs) as f64;
        let band = |p: &[f64]| -> f64 {
            p.iter()
                .enumerate()
                .filter(|(k, _)| (50.0..=16000.0).contains(&(*k as f64 * df)))
                .map(|(_, v)| v)
                .sum()
        };
        let snr = match &p_noise {
            Some(pn) => 10.0 * (band(&py) / band(pn).max(1e-30)).log10(),
            None => f64::INFINITY,
        };
        let valid = snr >= NO_SIGNAL_DB;
        if !valid {
            warnings.push(NoiseWarning::NoSignal { index: i });
        } else if snr < 25.0 {
            warnings.push(NoiseWarning::WeakSignal { index: i, snr });
        }
        let re = mag.iter().map(|m| 1000.0 * 10f64.powf(m / 20.0)).collect();
        channels.push(ChannelMeas {
            re,
            im: vec![0.0; g.len()],
            mag,
            arrival: valid.then_some(0.0),
            snr,
            ir: None,
            noise,
        });
    }
    NoiseMeas {
        channels,
        peak_dbfs: 20.0 * (peak + 1e-30).log10(),
        noise_dbfs: 20.0 * (noise_rms + 1e-30).log10(),
        warnings,
    }
}

fn silent() -> ChannelMeas {
    let n = grid().len();
    ChannelMeas {
        mag: vec![-200.0; n],
        re: vec![0.0; n],
        im: vec![0.0; n],
        arrival: None,
        snr: 0.0,
        ir: None,
        noise: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::{Filter, peq_response};

    #[test]
    fn rumore_come_drizza() {
        let fs = 48000.0;
        let x = brown_noise(fs, (4.0 * fs) as usize, 7);
        let peak = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((peak - 1.0).abs() < 1e-6);
        // spettro: −6 dB/ottava fra 100 Hz e 5 kHz (entro 1 dB per ottava in media)
        let mut p = RealFftPlanner::new();
        let s = welch(&x, WELCH, &mut p).unwrap();
        let df = fs / WELCH as f64;
        let lvl = |f: f64| {
            let k0 = (f / 1.2 / df) as usize;
            let k1 = (f * 1.2 / df) as usize;
            10.0 * (s[k0..k1].iter().sum::<f64>() / (k1 - k0) as f64).log10()
        };
        let slope = (lvl(4000.0) - lvl(125.0)) / 5.0;
        assert!((slope + 6.0).abs() < 1.0, "pendenza {slope} dB/ottava");
        // stesso seme, stesso rumore; semi diversi, rumori diversi
        assert_eq!(x, brown_noise(fs, (4.0 * fs) as usize, 7));
        assert_ne!(x, brown_noise(fs, (4.0 * fs) as usize, 8));
    }

    /// Stanza finta (campane larghe) e un po' di rumore di fondo: la risposta torna entro pochi
    /// decimi di dB dove il segnale supera il rumore.
    #[test]
    fn ritrova_la_risposta() {
        let fs = 48000.0;
        let plan = NoisePlan::new(fs, 2, 6.0);
        let room = [
            vec![Filter::peak(80.0, 0.8, 8.0), Filter::peak(3000.0, 1.0, -6.0)],
            vec![Filter::peak(200.0, 1.0, -5.0)],
        ];
        let gain = 10f32.powf(-20.0 / 20.0);
        let played: Vec<Vec<f32>> = (0..2)
            .map(|i| {
                brown_noise(fs, plan.noise_len(), i as u64 + 1)
                    .iter()
                    .map(|v| v * gain)
                    .collect()
            })
            .collect();
        let mut rec = vec![0f32; plan.len()];
        let mut rng = Rng(99);
        for v in rec.iter_mut() {
            *v = (rng.next() * 1e-4) as f32;
        }
        for (i, x) in played.iter().enumerate() {
            // filtro della stanza (biquad in serie) e ritardo di 30 ms
            let cs: Vec<Biquad> = room[i].iter().map(|f| f.biquad(fs)).collect();
            let mut z = vec![[0.0f64; 2]; cs.len()];
            let d = (0.03 * fs) as usize;
            for (k, &v) in x.iter().enumerate() {
                let mut y = v as f64;
                for (c, zz) in cs.iter().zip(z.iter_mut()) {
                    let o = c.b0 * y + zz[0];
                    zz[0] = c.b1 * y - c.a1 * o + zz[1];
                    zz[1] = c.b2 * y - c.a2 * o;
                    y = o;
                }
                rec[plan.start(i) + d + k] += y as f32;
            }
        }
        let m = analyze_noise(&rec, &plan, &played, None);
        assert!(m.warnings.is_empty(), "{:?}", m.warnings);
        let g = grid();
        for (i, c) in m.channels.iter().enumerate() {
            let want = peq_response(&room[i], g, fs);
            let mut worst = 0.0f64;
            for (k, &f) in g.iter().enumerate() {
                if (40.0..=15000.0).contains(&f) {
                    worst = worst.max((c.mag[k] - want[k]).abs());
                }
            }
            assert!(worst < 0.5, "canale {i}: scarto {worst} dB");
            assert!(c.snr > 40.0 && c.arrival == Some(0.0));
            assert!(c.noise.len() == g.len());
        }
    }

    #[test]
    fn canale_muto() {
        let fs = 48000.0;
        let plan = NoisePlan::new(fs, 1, 3.0);
        let played = vec![brown_noise(fs, plan.noise_len(), 1)];
        let mut rng = Rng(5);
        let rec: Vec<f32> = (0..plan.len()).map(|_| (rng.next() * 1e-3) as f32).collect();
        let m = analyze_noise(&rec, &plan, &played, None);
        assert_eq!(m.channels[0].arrival, None);
        assert!(m.warnings.contains(&NoiseWarning::NoSignal { index: 0 }));
    }
}
