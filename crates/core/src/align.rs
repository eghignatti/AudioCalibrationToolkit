//! Livelli, ritardi, polarità e incroci (`alignSub`, `alignSubMulti`, `xoScore`,
//! `polaritySign`, `polarityCheck` di calmath.js; livelli, ritardi e incrocio consigliato da
//! `compute()` di calui.js).
//!
//! - **Livelli**: media fra 500 e 2000 Hz (sub: 35–80 Hz) della differenza fra la misura
//!   smussata e la curva obiettivo; ogni cassa si porta alla media delle casse principali.
//! - **Ritardi delle casse principali**: dall'arrivo del suono diretto nel punto principale (le
//!   casse più vicine si ritardano). Fra casse simili va bene allineare sull'arrivo.
//! - **Sub e casse**: l'allineamento sul picco dell'impulso inganna all'incrocio; conta la fase
//!   nella zona dell'incrocio. Si cercano ritardo e polarità del sub che rendono la somma con le
//!   casse più forte (e, su più punti, più uniforme fra i posti) da metà a due volte la
//!   frequenza d'incrocio, come lo strumento di allineamento di REW.
//! - **Incrocio**: consigliato dove la cassa scende di 6 dB, poi scelto fra 60 e 150 Hz quello
//!   con i bassi più uniformi fra i posti e in frequenza (criterio di Welti e Devantier).
//! - **Polarità**: segno della prima oscillazione forte fra 100 e 400 Hz, confrontato con le
//!   altre casse.
//!
//! Vedi `docs/riferimenti.md`.

use crate::fft::Complex64;
use crate::filters::{Biquad, Kind, Side, bw_db, lr4_h, q_from_db};
use crate::grid::grid;
use crate::smooth::band_mean;
use crate::target::Target;
use crate::{js_round, onset, round_usize};
use std::f64::consts::PI;

/// Risposta complessa sulla griglia (parti reale e immaginaria, come in [`crate::Response`]).
#[derive(Clone, Copy, Debug)]
pub struct ReIm<'a> {
    pub re: &'a [f64],
    pub im: &'a [f64],
}

impl<'a> ReIm<'a> {
    pub fn new(re: &'a [f64], im: &'a [f64]) -> Self {
        ReIm { re, im }
    }
    fn at(&self, i: usize) -> Complex64 {
        Complex64::new(self.re[i], self.im[i])
    }
}

impl<'a> From<&'a crate::Response> for ReIm<'a> {
    fn from(r: &'a crate::Response) -> Self {
        ReIm { re: &r.re, im: &r.im }
    }
}

/// Rotazione di fase di un ritardo di `ms` millisecondi alla frequenza `f`.
fn delay_rot(f: f64, ms: f64) -> Complex64 {
    let ph = -2.0 * PI * f * ms / 1000.0;
    Complex64::new(ph.cos(), ph.sin())
}

/// Indici della griglia fra `xo/2` e `2·xo`.
fn xo_band(xo: f64) -> Vec<usize> {
    grid()
        .iter()
        .enumerate()
        .filter(|(_, f)| **f >= xo / 2.0 && **f <= xo * 2.0)
        .map(|(i, _)| i)
        .collect()
}

/// Ritardi provati: da `from` a `to` a passi di `step` sommati uno dopo l'altro (come il ciclo
/// `for (d = from; d <= to + 0.001; d += step)` di RoomCurve, compresi gli arrotondamenti).
fn steps(from: f64, to: f64, step: f64) -> Vec<f64> {
    let mut v = Vec::new();
    let mut d = from;
    while d <= to + 0.001 {
        v.push(d);
        d += step;
    }
    v
}

// ---------- livelli e ritardi ----------

/// Livello di una cassa rispetto alla curva obiettivo (`lvl` in compute()): media fra 500 e
/// 2000 Hz (sub: 35–80 Hz) di misura smussata − obiettivo.
pub fn channel_level(smoothed: &[f64], target: &Target, is_sub: bool) -> f64 {
    let d: Vec<f64> = smoothed.iter().zip(target.on_grid()).map(|(m, t)| m - t).collect();
    if is_sub {
        band_mean(&d, 35.0, 80.0)
    } else {
        band_mean(&d, 500.0, 2000.0)
    }
}

/// Correzione di livello (dB) che porta una cassa al livello di riferimento, entro ±15 dB.
pub fn trim_db(reference: f64, level: f64) -> f64 {
    (reference - level).clamp(-15.0, 15.0)
}

/// Ritardi (ms) dagli arrivi del suono diretto (s) nel punto principale: le casse principali
/// (`main[k]`) che arrivano prima si ritardano fino all'arrivo della più lontana; nessun
/// ritardo per i canali senza arrivo. Anche il sub riceve qui un primo valore, che
/// l'allineamento all'incrocio poi sostituisce. Insieme: distanza in cm in più rispetto alla
/// cassa più lontana (negativa = più vicina), per le casse principali.
pub fn arrival_delays(arrivals: &[Option<f64>], main: &[bool]) -> (Vec<f64>, Vec<Option<f64>>) {
    let amax = arrivals
        .iter()
        .zip(main)
        .filter_map(|(a, m)| if *m { *a } else { None })
        .fold(f64::NEG_INFINITY, f64::max);
    let delays = arrivals
        .iter()
        .map(|a| a.map_or(0.0, |a| ((amax - a) * 1000.0).max(0.0)))
        .collect();
    let dist = arrivals
        .iter()
        .zip(main)
        .map(|(a, m)| a.filter(|_| *m).map(|a| js_round((a - amax) * 343.0 * 100.0)))
        .collect();
    (delays, dist)
}

// ---------- sub e casse ----------

/// Opzioni dell'allineamento del sub.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubAlignOpts {
    pub fs: f64,
    /// Frequenza d'incrocio (Hz).
    pub xover: f64,
    /// Gestione dei bassi attiva: cassa con passa-alto e sub con passa-basso LR4 a `xover`
    /// (altrimenti le risposte si sommano così come sono).
    pub bass_management: bool,
}

impl Default for SubAlignOpts {
    fn default() -> Self {
        SubAlignOpts {
            fs: 48000.0,
            xover: 80.0,
            bass_management: false,
        }
    }
}

/// Risultato dell'allineamento del sub.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubAlign {
    /// Ritardo da dare al sub rispetto alla cassa (ms, al decimo; negativo = anticipare).
    pub delay_ms: f64,
    /// Polarità del sub invertita.
    pub invert: bool,
    /// Guadagno della somma rispetto a nessuna correzione (dB, media nella zona d'incrocio).
    pub gain_db: f64,
    /// Dispersione fra i posti con la correzione e senza (dB; solo per più punti).
    pub spread_db: Option<f64>,
    pub spread_before: Option<f64>,
}

/// Allineamento del sub a una cassa in un punto (`alignSub`): ritardo fra −10 e +10 ms (passi
/// di 0,1 ms) e polarità che massimizzano la potenza media della somma fra `xo/2` e `2·xo`.
pub fn align_sub(main: ReIm, sub: ReIm, o: &SubAlignOpts) -> SubAlign {
    let idx = xo_band(o.xover);
    let g = grid();
    let h: Vec<(Complex64, Complex64)> = idx
        .iter()
        .map(|&i| {
            (
                lr4_h(Side::High, o.xover, g[i], o.fs),
                lr4_h(Side::Low, o.xover, g[i], o.fs),
            )
        })
        .collect();
    let ev = |d: f64, inv: bool| {
        let mut s = 0.0;
        for (j, &i) in idx.iter().enumerate() {
            let (mut m, mut sb) = (main.at(i), sub.at(i));
            if o.bass_management {
                m *= h[j].0;
                sb *= h[j].1;
            }
            let t = sb * delay_rot(g[i], d) * if inv { -1.0 } else { 1.0 };
            s += (m + t).norm_sqr();
        }
        s / idx.len() as f64
    };
    let (mut bd, mut binv, mut be) = (0.0, false, -1.0);
    for d in steps(-10.0, 10.0, 0.1) {
        for inv in [false, true] {
            let e = ev(d, inv);
            if e > be {
                (bd, binv, be) = (js_round(d * 10.0) / 10.0, inv, e);
            }
        }
    }
    let zero = ev(0.0, false);
    SubAlign {
        delay_ms: bd,
        invert: binv,
        gain_db: 10.0 * (be / zero.max(1e-30)).log10(),
        spread_db: None,
        spread_before: None,
    }
}

/// Una coppia cassa–sub misurata in un punto, per [`align_sub_multi`].
#[derive(Clone, Copy, Debug)]
pub struct SubPair<'a> {
    pub main: ReIm<'a>,
    pub sub: ReIm<'a>,
    /// Peso del punto (RoomCurve: 2 per il punto principale).
    pub w: f64,
    /// Ritardo già dato alla cassa rispetto alla cassa di riferimento (ms).
    pub shift_ms: f64,
}

/// Allineamento del sub su tutti i punti e più casse (`alignSubMulti`): ritardo fra −12 e +12
/// ms e polarità che massimizzano media − 0,6 × dispersione (dB) della somma fra `xo/2` e
/// `2·xo`. Con la gestione dei bassi la cassa ha il passa-alto e il sub il passa-basso LR4 a `xo`;
/// senza, nessun filtro. Ogni punto pesa per `w` (0 vale 1).
pub fn align_sub_multi(list: &[SubPair], o: &SubAlignOpts) -> SubAlign {
    let idx = xo_band(o.xover);
    let g = grid();
    let one = Complex64::new(1.0, 0.0);
    let h: Vec<(Complex64, Complex64)> = idx
        .iter()
        .map(|&i| {
            if o.bass_management {
                (
                    lr4_h(Side::High, o.xover, g[i], o.fs),
                    lr4_h(Side::Low, o.xover, g[i], o.fs),
                )
            } else {
                (one, one)
            }
        })
        .collect();
    let score = |d: f64, inv: bool| {
        let (mut sum, mut sum2, mut wt) = (0.0, 0.0, 0.0);
        for it in list {
            let w = if it.w != 0.0 { it.w } else { 1.0 };
            for (j, &i) in idx.iter().enumerate() {
                let f = g[i];
                let m = it.main.at(i) * delay_rot(f, it.shift_ms) * h[j].0;
                let s = it.sub.at(i) * h[j].1;
                let t = s * delay_rot(f, d) * if inv { -1.0 } else { 1.0 };
                let db = 10.0 * ((m + t).norm_sqr() + 1e-30).log10();
                sum += w * db;
                sum2 += w * db * db;
                wt += w;
            }
        }
        let mean = sum / wt;
        let sd = (sum2 / wt - mean * mean).max(0.0).sqrt();
        (mean - 0.6 * sd, mean, sd)
    };
    let (mut bd, mut binv, mut best) = (0.0, false, (-1e9, 0.0, 0.0));
    for d in steps(-12.0, 12.0, 0.1) {
        for inv in [false, true] {
            let r = score(d, inv);
            if r.0 > best.0 {
                (bd, binv, best) = (js_round(d * 10.0) / 10.0, inv, r);
            }
        }
    }
    let zero = score(0.0, false);
    SubAlign {
        delay_ms: bd,
        invert: binv,
        gain_db: best.1 - zero.1,
        spread_db: Some(best.2),
        spread_before: Some(zero.2),
    }
}

// ---------- incrocio ----------

/// Frequenze d'incrocio provate (Hz).
pub const XO_CANDIDATES: [f64; 8] = [60.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0, 150.0];

/// Incrocio minimo consigliato per una cassa (da compute()): dove la cassa (misura smussata)
/// scende di 6 dB sotto la media fra 300 e 2000 Hz per un'ottava intera, più un terzo d'ottava
/// di margine; arrotondato al primo valore di [`XO_CANDIDATES`] (almeno 60 Hz, al più 150).
pub fn recommend_xover(smoothed: &[f64]) -> f64 {
    let g = grid();
    let r = band_mean(smoothed, 300.0, 2000.0);
    let mut f6 = None;
    if let Some(start) = g.iter().position(|&f| f >= 250.0) {
        let mut i = start;
        while i > 0 {
            let f = g[i];
            if f < 25.0 {
                break;
            }
            if band_mean(smoothed, f / 1.26, f) < r - 6.0 && band_mean(smoothed, f / 2.0, f / 1.26) < r - 6.0 {
                f6 = Some(f);
                break;
            }
            i -= 1;
        }
    }
    let want = f6.map_or(60.0, |f| (f * 1.12).max(60.0));
    XO_CANDIDATES.iter().copied().find(|&x| x >= want).unwrap_or(150.0)
}

/// Una coppia cassa–sub misurata in un punto, per [`xo_score`].
#[derive(Clone, Copy, Debug)]
pub struct XoPair<'a> {
    pub main: ReIm<'a>,
    pub sub: ReIm<'a>,
    pub w: f64,
    /// Ritardo della cassa (ms).
    pub main_ms: f64,
    /// Ritardo del sub (ms).
    pub sub_ms: f64,
}

/// Valutazione di un incrocio (`xoScore`): cassa con passa-alto e sub con passa-basso LR4 a
/// `xo`, sommati in ogni punto con i loro ritardi; fra 25 e 250 Hz si misurano la dispersione
/// fra i posti (`sd_seats`) e quella lungo le frequenze (`sd_freq`, i buchi pesano 1,6 volte:
/// l'EQ può abbassare un picco, non riempire un buco). Punteggio `s` più basso = migliore.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XoScore {
    pub s: f64,
    pub sd_seats: f64,
    pub sd_freq: f64,
}

pub fn xo_score(list: &[XoPair], xo: f64, fs: f64, inv: bool) -> XoScore {
    let g = grid();
    let idx: Vec<usize> = (0..g.len())
        .filter(|&i| g[i] >= 25.0 && g[i] <= 250.0 && i % 2 == 0)
        .collect();
    let mut sd_sum = 0.0;
    let mut curve = Vec::with_capacity(idx.len());
    for &i in &idx {
        let f = g[i];
        let (hp, lp) = (lr4_h(Side::High, xo, f, fs), lr4_h(Side::Low, xo, f, fs));
        let (mut s1, mut s2, mut ww) = (0.0, 0.0, 0.0);
        for it in list {
            let w = if it.w != 0.0 { it.w } else { 1.0 };
            let m = it.main.at(i) * hp * delay_rot(f, it.main_ms);
            let s = it.sub.at(i) * lp * delay_rot(f, it.sub_ms) * if inv { -1.0 } else { 1.0 };
            let db = 10.0 * ((m + s).norm_sqr() + 1e-30).log10();
            s1 += w * db;
            s2 += w * db * db;
            ww += w;
        }
        let m = s1 / ww;
        curve.push(m);
        sd_sum += (s2 / ww - m * m).max(0.0).sqrt();
    }
    let n = idx.len() as f64;
    let sd_seats = sd_sum / n;
    let mc = curve.iter().sum::<f64>() / curve.len() as f64;
    let sd_freq = (curve
        .iter()
        .map(|&v| if v < mc { 1.6 } else { 1.0 } * (v - mc).powi(2))
        .sum::<f64>()
        / curve.len() as f64)
        .sqrt();
    XoScore {
        s: sd_seats + 0.7 * sd_freq,
        sd_seats,
        sd_freq,
    }
}

/// Scelta dell'incrocio (da compute()): fra i [`XO_CANDIDATES`] non sotto `min_xo` quello con
/// il punteggio più basso; uno più alto vince solo se migliore di almeno 0,15.
pub fn choose_xover(list: &[XoPair], min_xo: f64, fs: f64, inv: bool) -> Option<(f64, XoScore)> {
    let mut best: Option<(f64, XoScore)> = None;
    for x in XO_CANDIDATES.iter().copied().filter(|&x| x >= min_xo) {
        let r = xo_score(list, x, fs, inv);
        if best.is_none_or(|(_, b)| r.s < b.s - 0.15) {
            best = Some((x, r));
        }
    }
    best
}

// ---------- polarità ----------

/// Filtro biquad in forma diretta trasposta (come `run` in calmath.js), sul posto.
fn run_biquad(c: &Biquad, x: &mut [f64]) {
    let (mut z1, mut z2) = (0.0, 0.0);
    for v in x.iter_mut() {
        let i = *v;
        let q = c.b0 * i + z1;
        z1 = c.b1 * i - c.a1 * q + z2;
        z2 = c.b2 * i - c.a2 * q;
        *v = q;
    }
}

/// Segno della prima oscillazione forte del woofer (`polaritySign`): risposta all'impulso
/// filtrata fra 100 e 400 Hz (due passa-alto e due passa-basso del 2° ordine); nei primi 8 ms
/// dall'inizio del suono diretto, il primo campione oltre metà del massimo. +1, −1, o 0 se
/// non si capisce.
pub fn polarity_sign(ir: &[f32], fs: f64) -> i8 {
    let o = onset(ir, fs).onset;
    let q = q_from_db(bw_db());
    let h = Biquad::design(Kind::HighPass, 100.0, q, 0.0, fs);
    let l = Biquad::design(Kind::LowPass, 400.0, q, 0.0, fs);
    let n = ir.len().min(o + round_usize(fs * 0.03));
    let mut y: Vec<f64> = ir[..n].iter().map(|&v| v as f64).collect();
    run_biquad(&h, &mut y);
    run_biquad(&h, &mut y);
    run_biquad(&l, &mut y);
    run_biquad(&l, &mut y);
    let b = y.len().min(o + round_usize(fs * 0.008));
    let mx = y
        .get(o..b)
        .map_or(0.0, |s| s.iter().fold(0.0, |m: f64, v| m.max(v.abs())));
    for &v in y.get(o..b).unwrap_or(&[]) {
        if v.abs() > 0.5 * mx {
            return if v > 0.0 { 1 } else { -1 };
        }
    }
    0
}

/// Cassa probabilmente collegata al contrario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolarityFlag {
    /// Canale.
    pub ch: usize,
    /// Punti in cui ha il segno opposto alla maggioranza.
    pub opposite: usize,
    /// Punti valutati.
    pub n: usize,
}

/// Controllo della polarità (`polarityCheck`): in ogni punto ([canale, risposta all'impulso]
/// delle casse principali, senza sub) si confronta il segno di ogni cassa con quello della
/// maggioranza; una cassa con il segno opposto in almeno il 70% dei punti (e in almeno 2 punti)
/// è segnalata. Servono almeno 3 casse con segno chiaro in un punto: con un impianto 2.0
/// questo controllo non dà mai risultati (come in RoomCurve).
pub fn polarity_check(positions: &[Vec<(usize, &[f32])>], fs: f64) -> Vec<PolarityFlag> {
    let mut votes: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
    for p in positions {
        let sg: Vec<(usize, i8)> = p.iter().map(|(k, ir)| (*k, polarity_sign(ir, fs))).collect();
        let vals: Vec<i8> = sg.iter().map(|x| x.1).filter(|v| *v != 0).collect();
        if vals.len() < 3 {
            continue;
        }
        let sum: i32 = vals.iter().map(|&v| v as i32).sum();
        if sum == 0 {
            continue;
        }
        let maj = sum.signum() as i8;
        for (k, s) in sg {
            let e = votes.entry(k).or_insert((0, 0));
            if s != 0 {
                e.1 += 1;
                if s != maj {
                    e.0 += 1;
                }
            }
        }
    }
    votes
        .into_iter()
        .filter(|(_, (opp, n))| *n >= 2 && *opp as f64 / *n as f64 >= 0.7)
        .map(|(ch, (opposite, n))| PolarityFlag { ch, opposite, n })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::{Filter, peq_response};

    /// Risposta complessa sulla griglia di una serie di filtri con un ritardo (ms).
    fn curve(filters: &[Filter], delay_ms: f64, gain: f64) -> (Vec<f64>, Vec<f64>) {
        let fs = 48000.0;
        grid()
            .iter()
            .map(|&f| {
                let h = filters
                    .iter()
                    .fold(Complex64::new(gain, 0.0), |a, x| a * x.biquad(fs).h(f, fs))
                    * delay_rot(f, delay_ms);
                (h.re, h.im)
            })
            .unzip()
    }

    #[test]
    fn livelli_e_ritardi() {
        let t = Target::preset("flat");
        let m = vec![-4.0; grid().len()];
        assert!((channel_level(&m, &t, false) + 4.0).abs() < 1e-12);
        assert_eq!(trim_db(0.0, -20.0), 15.0);
        // L a 3,00 m (8,746 ms), R a 2,50 m, sub a 2 m: R si ritarda di 1,458 ms (50 cm più vicina)
        let a = [Some(3.0 / 343.0), Some(2.5 / 343.0), Some(2.0 / 343.0)];
        let (d, dist) = arrival_delays(&a, &[true, true, false]);
        assert!(d[0].abs() < 1e-12 && (d[1] - 0.5 / 343.0 * 1000.0).abs() < 1e-9);
        assert_eq!(dist, vec![Some(0.0), Some(-50.0), None]);
        let (d, _) = arrival_delays(&[None, Some(0.01)], &[true, true]);
        assert_eq!(d, vec![0.0, 0.0]);
    }

    #[test]
    fn sub_in_ritardo_si_ritrova() {
        // cassa piatta; sub uguale ma arrivato 3 ms dopo: il sub va anticipato di 3 ms
        let (mr, mi) = curve(&[], 0.0, 1.0);
        let (sr, si) = curve(&[], 3.0, 1.0);
        let o = SubAlignOpts {
            bass_management: true,
            ..Default::default()
        };
        let r = align_sub(ReIm::new(&mr, &mi), ReIm::new(&sr, &si), &o);
        assert_eq!((r.delay_ms, r.invert), (-3.0, false));
        assert!(r.gain_db > 0.0);
        // sub collegato al contrario e in anticipo di 2 ms
        let (sr, si) = curve(&[], -2.0, -1.0);
        let l = [SubPair {
            main: ReIm::new(&mr, &mi),
            sub: ReIm::new(&sr, &si),
            w: 1.0,
            shift_ms: 0.0,
        }];
        let r = align_sub_multi(&l, &o);
        assert_eq!((r.delay_ms, r.invert), (2.0, true));
        assert!(r.spread_db.unwrap() < 1e-6);
    }

    #[test]
    fn incrocio_consigliato() {
        let fs = 48000.0;
        // cassa che scende sotto 70 Hz (LR4): incrocio almeno 80 Hz
        let hp = [Filter {
            kind: Kind::HighPass,
            f: 70.0,
            q: crate::Q_BUTTERWORTH,
            g: 0.0,
            on: true,
        }; 2];
        let m = peq_response(&hp, grid(), fs);
        let r = recommend_xover(&crate::smooth(&m, 3.0));
        assert!((80.0..=100.0).contains(&r), "{r}");
        // cassa che arriva in basso: 60 Hz
        assert_eq!(recommend_xover(&vec![0.0; grid().len()]), 60.0);
    }

    #[test]
    fn scelta_incrocio() {
        // casse e sub piatti e allineati: tutti gli incroci sommano piatto; vince il primo (60)
        let (r, i) = curve(&[], 0.0, 1.0);
        let l = [XoPair {
            main: ReIm::new(&r, &i),
            sub: ReIm::new(&r, &i),
            w: 1.0,
            main_ms: 0.0,
            sub_ms: 0.0,
        }];
        let (x, s) = choose_xover(&l, 60.0, 48000.0, false).unwrap();
        assert_eq!(x, 60.0);
        assert!(s.s < 1e-6);
        assert_eq!(choose_xover(&l, 200.0, 48000.0, false), None);
    }

    #[test]
    fn polarita() {
        let fs = 48000.0;
        // impulso filtrato come un woofer: segno positivo; invertito: negativo
        let mut ir = vec![0f32; 9600];
        ir[1000] = 1.0;
        ir[1001] = 0.5;
        let neg: Vec<f32> = ir.iter().map(|v| -v).collect();
        assert_eq!(polarity_sign(&ir, fs), 1);
        assert_eq!(polarity_sign(&neg, fs), -1);
        assert_eq!(polarity_sign(&vec![0f32; 100], fs), 0);
        // tre casse, la 2 invertita in tutti e due i punti
        let p: Vec<(usize, &[f32])> = vec![(0, &ir), (1, &ir), (2, &neg)];
        let flags = polarity_check(&[p.clone(), p], fs);
        assert_eq!(
            flags,
            vec![PolarityFlag {
                ch: 2,
                opposite: 2,
                n: 2
            }]
        );
        // impianto 2.0: nessun giudizio possibile
        let p2: Vec<(usize, &[f32])> = vec![(0, &ir), (1, &neg)];
        assert!(polarity_check(&[p2.clone(), p2], fs).is_empty());
    }
}
