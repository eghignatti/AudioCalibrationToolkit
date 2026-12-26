//! autoPEQ di ACT: campane scelte una alla volta e poi ottimizzate tutte insieme, con pesi per
//! frequenza e vincoli sul totale. Il metodo di RoomCurve ([`crate::peq::auto_peq`]) resta per i
//! confronti. Fonti e motivi in `docs/metodo.md`.
//!
//! In breve:
//! - **Curve.** Ogni punto è smussato a 1/24 di ottava sotto 200 Hz (dove si correggono i modi),
//!   1/6 sopra 500 Hz, più largo sopra 4 kHz; la curva è la media in dB, con i pesi dei punti.
//! - **Pesi per frequenza.** Meno peso dove i punti non sono d'accordo (dispersione: una
//!   correzione lì non regge appena ci si sposta; Radlović et al. 2000), dove il rapporto
//!   segnale/rumore è sotto 30 dB (nullo sotto 20) e nei buchi stretti (interferenze che
//!   dipendono dalla posizione: riempirli spreca margine). Gli scarti in eccesso (picchi)
//!   pesano il doppio di quelli in difetto (buchi), perché si sentono di più (Bücklein 1981).
//! - **Vincoli.** L'aumento **totale** delle campane non supera `max_boost` in nessun punto
//!   della curva (in RoomCurve il limite era per campana: due campane +3 dB vicine facevano +6);
//!   taglio per campana fino a `max_cut`, totale fino a `max_cut + 6`; Q fino a 20 sotto 120 Hz
//!   (il Q dei modi), fino a 10 sotto la frequenza di transizione, fino a 4 sopra; senza
//!   calibrazione del microfono niente aumenti sopra 8 kHz.
//! - **Fase.** Le campane sono a fase minima: non cambiano la parte in eccesso della fase della
//!   stanza, e la fase dopo la correzione segue il modulo corretto. Sui modi (risonanze a fase
//!   minima) un taglio della stessa larghezza corregge anche la fase e accorcia la coda; per
//!   questo la risoluzione fine nei bassi e il Q alto. Vedi `docs/metodo.md`.
//! - **Ottimizzazione.** Si sceglie il picco (o buco) che pesa di più, si aggiunge una campana e
//!   si ottimizzano frequenza, guadagno e Q di **tutte** le campane (Levenberg-Marquardt),
//!   come Ramos e López 2006, Behrends et al. 2011, Vairetti et al. 2018. Un candidato che non
//!   migliora non consuma un posto (in RoomCurve sì). Ci si ferma quando una campana in più
//!   migliora meno di 0,02 dB o quando il resto è sotto 0,5 dB.

use crate::filters::{Biquad, Filter, Kind};
use crate::grid::grid;
use crate::js_round;
use crate::peq::AutoPeq;
use crate::smooth::{average_w, band_mean, half_width, main_boost_at, power_mean, smooth, smooth_frac};
use crate::target::Target;
use std::f64::consts::PI;

/// Un punto misurato per l'EQ: modulo (dB sulla griglia), rumore (vuoto se non noto), peso.
#[derive(Clone, Copy, Debug)]
pub struct EqPoint<'a> {
    pub mag: &'a [f64],
    pub noise: &'a [f64],
    pub weight: f64,
}

/// Opzioni dell'autoPEQ di ACT.
#[derive(Clone, Debug, PartialEq)]
pub struct EqOpts {
    pub fs: f64,
    /// Numero massimo di campane.
    pub max_filters: usize,
    /// Aumento massimo **totale** (dB).
    pub max_boost: f64,
    /// Taglio massimo per campana (dB); il totale può arrivare a `max_cut + 6`.
    pub max_cut: f64,
    /// Calcolo per un subwoofer.
    pub is_sub: bool,
    /// Limiti della correzione (Hz); con `fixed_range` falso possono stringersi da soli.
    pub fmin: f64,
    pub fmax: f64,
    pub fixed_range: bool,
    /// Limite alto per il sub (Hz).
    pub sub_max: f64,
    /// C'è la calibrazione del microfono (altrimenti niente aumenti sopra 8 kHz, zona fino a 16 kHz).
    pub mic_calibrated: bool,
    /// Quanto pesano i picchi rispetto ai buchi (in potenza).
    pub peak_weight: f64,
    /// Frequenza di transizione della stanza (Hz): sotto, Q fino a 10 (sotto [`F_MODES`] fino a
    /// [`Q_MODES`]).
    pub transition: f64,
    /// Penalità sul guadagno delle campane (regolarizzazione): a parità di risultato vince la
    /// soluzione con campane più piccole, e campane che si combattono (un aumento largo sotto
    /// tagli stretti) costano. Con 0,15 una campana da 12 dB costa come uno scarto di
    /// 0,15 dB efficaci in più.
    pub gain_reg: f64,
}

impl Default for EqOpts {
    fn default() -> Self {
        EqOpts {
            fs: 48000.0,
            max_filters: 12,
            max_boost: 3.0,
            max_cut: 12.0,
            is_sub: false,
            fmin: 20.0,
            fmax: 20000.0,
            fixed_range: false,
            sub_max: 160.0,
            mic_calibrated: false,
            peak_weight: 2.0,
            transition: 300.0,
            gain_reg: 0.15,
        }
    }
}

/// Smussamento nei bassi (1/24 di ottava). Con campane a fase minima la fase dopo la correzione
/// dipende solo dal modulo corretto (la parte in eccesso non cambia): conta che nei bassi non
/// restino residui stretti nel modulo, e questi si vedono solo a risoluzione fine. Su una
/// stanza vera, rispetto a 1/12: ritardo di gruppo e code dei modi più corti, modulo uguale.
pub const LF_FRAC: f64 = 24.0;
/// Sotto questa frequenza le campane possono arrivare a [`Q_MODES`]: il Q di un modo è
/// f·T60/2,2, quindi a 40–100 Hz con T60 di 0,5–1 s arriva a 10–40; con un taglio più largo
/// del modo restano residui di modulo e di fase ai lati (Mäkivirta et al. 2003).
pub const F_MODES: f64 = 120.0;
pub const Q_MODES: f64 = 20.0;

/// Frazione d'ottava dello smussamento di ACT alla frequenza `f`: 1/24 fino a 200 Hz, poi
/// verso 1/6 a 500 Hz, più largo sopra 4 kHz.
pub fn eq_frac(f: f64) -> f64 {
    let lf = LF_FRAC;
    if f <= 200.0 {
        lf
    } else if f < 500.0 {
        lf * (6.0 / lf).powf((f / 200.0).log2() / (500.0f64 / 200.0).log2())
    } else {
        smooth_frac(f, 6.0)
    }
}

/// Smussamento di ACT (vedi [`eq_frac`]), in potenza.
pub fn smooth_eq(mag: &[f64]) -> Vec<f64> {
    let g = grid();
    (0..mag.len())
        .map(|i| power_mean(mag, i, half_width(eq_frac(g[i]))))
        .collect()
}

/// Seni e coseni di ω e 2ω sulla griglia, per valutare in fretta i biquad.
struct Trig {
    c1: Vec<f64>,
    s1: Vec<f64>,
    c2: Vec<f64>,
    s2: Vec<f64>,
}

impl Trig {
    fn new(fs: f64) -> Trig {
        let w: Vec<f64> = grid().iter().map(|f| 2.0 * PI * f / fs).collect();
        Trig {
            c1: w.iter().map(|x| x.cos()).collect(),
            s1: w.iter().map(|x| x.sin()).collect(),
            c2: w.iter().map(|x| (2.0 * x).cos()).collect(),
            s2: w.iter().map(|x| (2.0 * x).sin()).collect(),
        }
    }

    /// Modulo (dB) sulla griglia di una campana (progetto "matched" come nel DSP).
    fn bell_db(&self, f: f64, g: f64, q: f64, fs: f64) -> Vec<f64> {
        let b = Biquad::design(Kind::Peaking, f, q, g, fs);
        (0..self.c1.len())
            .map(|i| {
                let nr = b.b0 + b.b1 * self.c1[i] + b.b2 * self.c2[i];
                let ni = -(b.b1 * self.s1[i] + b.b2 * self.s2[i]);
                let dr = 1.0 + b.a1 * self.c1[i] + b.a2 * self.c2[i];
                let di = -(b.a1 * self.s1[i] + b.a2 * self.s2[i]);
                10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
            })
            .collect()
    }
}

/// Tutto quello che serve all'ottimizzazione.
struct Problem<'a> {
    o: &'a EqOpts,
    trig: Trig,
    /// Misura media smussata meno obiettivo (dB).
    diff: Vec<f64>,
    /// Peso di ogni punto della griglia (0 = non conta).
    w: Vec<f64>,
    /// Punti della griglia nella zona corretta (per i vincoli).
    zone: Vec<usize>,
    /// Dove possono stare le campane (Hz).
    bells: (f64, f64),
    /// Correzione già applicata (dB sulla griglia, vedi [`auto_eq_on`]), per i vincoli.
    base: Vec<f64>,
    /// Somma dei pesi.
    wsum: f64,
}

const PENALTY: f64 = 30.0;

impl Problem<'_> {
    fn qmax(&self, f: f64) -> f64 {
        if f < F_MODES {
            return Q_MODES;
        }
        if self.o.is_sub || f < self.o.transition {
            10.0
        } else {
            4.0
        }
    }

    /// Parametri (ln f, g, ln q) di una campana, riportati dentro i limiti.
    fn clip(&self, x: &mut [f64]) {
        for k in 0..x.len() / 3 {
            x[3 * k] = x[3 * k].clamp(self.bells.0.ln(), self.bells.1.ln());
            x[3 * k + 1] = x[3 * k + 1].clamp(-self.o.max_cut, self.o.max_boost);
            let qm = self.qmax(x[3 * k].exp());
            x[3 * k + 2] = x[3 * k + 2].clamp(0.5f64.ln(), qm.ln());
        }
    }

    fn curve(&self, x: &[f64], k: usize) -> Vec<f64> {
        self.trig
            .bell_db(x[3 * k].exp(), x[3 * k + 1], x[3 * k + 2].exp(), self.o.fs)
    }

    /// Scarto pesato in un punto: i buchi pesano meno dei picchi.
    fn err(&self, i: usize, eq: f64) -> f64 {
        let e = self.diff[i] + eq;
        let e = if e < 0.0 { e / self.o.peak_weight.sqrt() } else { e };
        self.w[i].sqrt() * e
    }

    /// Vettore dei residui: scarti pesati, poi i vincoli (aumento totale, taglio totale, alti
    /// senza calibrazione).
    fn residuals(&self, eq: &[f64], x: &[f64]) -> Vec<f64> {
        let g = grid();
        let mut r: Vec<f64> = (0..eq.len())
            .filter(|&i| self.w[i] > 0.0)
            .map(|i| self.err(i, eq[i]))
            .collect();
        for &i in &self.zone {
            let e = eq[i] + self.base[i];
            r.push(PENALTY * (e - self.o.max_boost).max(0.0));
            r.push(PENALTY * (-e - (self.o.max_cut + 6.0)).max(0.0));
            if !self.o.mic_calibrated && g[i] > 8000.0 {
                r.push(PENALTY * e.max(0.0));
            }
        }
        let reg = self.o.gain_reg * self.wsum.sqrt() / 12.0;
        for k in 0..x.len() / 3 {
            r.push(reg * x[3 * k + 1]);
        }
        r
    }

    /// Scarto efficace pesato (dB) della curva corretta.
    fn rms(&self, eq: &[f64]) -> f64 {
        let (mut s, mut w) = (0.0, 0.0);
        for (i, &v) in eq.iter().enumerate() {
            if self.w[i] > 0.0 {
                let e = self.err(i, v);
                s += e * e;
                w += self.w[i];
            }
        }
        if w > 0.0 { (s / w).sqrt() } else { 0.0 }
    }

    fn eq_of(curves: &[Vec<f64>], n: usize) -> Vec<f64> {
        let mut eq = vec![0.0; n];
        for c in curves {
            for (e, v) in eq.iter_mut().zip(c) {
                *e += v;
            }
        }
        eq
    }

    /// Levenberg-Marquardt su tutti i parametri; restituisce la somma dei quadrati dei residui.
    fn optimize(&self, x: &mut Vec<f64>, iters: usize) -> f64 {
        let n = self.diff.len();
        let p = x.len();
        self.clip(x);
        let mut curves: Vec<Vec<f64>> = (0..p / 3).map(|k| self.curve(x, k)).collect();
        let mut eq = Self::eq_of(&curves, n);
        let mut r = self.residuals(&eq, x);
        let mut cost: f64 = r.iter().map(|v| v * v).sum();
        let mut lam = 1e-3;
        for _ in 0..iters {
            // jacobiano per differenze finite: cambia una campana alla volta
            let m = r.len();
            let mut jac = vec![0.0; m * p];
            for j in 0..p {
                let k = j / 3;
                let h = 1e-4;
                let mut xp = x.clone();
                xp[j] += h;
                let ck = self.curve(&xp, k);
                let eqp: Vec<f64> = (0..n).map(|i| eq[i] - curves[k][i] + ck[i]).collect();
                let rp = self.residuals(&eqp, &xp);
                for i in 0..m {
                    jac[i * p + j] = (rp[i] - r[i]) / h;
                }
            }
            let mut a = vec![0.0; p * p];
            let mut b = vec![0.0; p];
            for i in 0..m {
                let row = &jac[i * p..(i + 1) * p];
                for u in 0..p {
                    b[u] += row[u] * r[i];
                    for v in u..p {
                        a[u * p + v] += row[u] * row[v];
                    }
                }
            }
            for u in 0..p {
                for v in 0..u {
                    a[u * p + v] = a[v * p + u];
                }
            }
            let mut improved = false;
            while lam < 1e10 {
                let mut aa = a.clone();
                for u in 0..p {
                    aa[u * p + u] += lam * a[u * p + u] + 1e-9;
                }
                let Some(d) = solve(&mut aa, &mut b.clone(), p) else {
                    lam *= 4.0;
                    continue;
                };
                let mut xn: Vec<f64> = x.iter().zip(&d).map(|(a, b)| a - b).collect();
                self.clip(&mut xn);
                let cn: Vec<Vec<f64>> = (0..p / 3).map(|k| self.curve(&xn, k)).collect();
                let eqn = Self::eq_of(&cn, n);
                let rn = self.residuals(&eqn, &xn);
                let c: f64 = rn.iter().map(|v| v * v).sum();
                if c < cost {
                    let rel = (cost - c) / cost.max(1e-30);
                    *x = xn;
                    curves = cn;
                    eq = eqn;
                    r = rn;
                    cost = c;
                    lam = (lam / 3.0).max(1e-9);
                    improved = rel > 1e-7;
                    break;
                }
                lam *= 4.0;
            }
            if !improved {
                break;
            }
        }
        cost
    }

    fn eq_curve(&self, x: &[f64]) -> Vec<f64> {
        let curves: Vec<Vec<f64>> = (0..x.len() / 3).map(|k| self.curve(x, k)).collect();
        Self::eq_of(&curves, self.diff.len())
    }
}

/// Sistema lineare `a·x = b` (`p`×`p`), eliminazione con pivot parziale.
fn solve(a: &mut [f64], b: &mut [f64], p: usize) -> Option<Vec<f64>> {
    for c in 0..p {
        let piv = (c..p).max_by(|&i, &j| a[i * p + c].abs().total_cmp(&a[j * p + c].abs()))?;
        if a[piv * p + c].abs() < 1e-300 {
            return None;
        }
        if piv != c {
            for k in 0..p {
                a.swap(c * p + k, piv * p + k);
            }
            b.swap(c, piv);
        }
        for i in c + 1..p {
            let f = a[i * p + c] / a[c * p + c];
            if f != 0.0 {
                for k in c..p {
                    a[i * p + k] -= f * a[c * p + k];
                }
                b[i] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; p];
    for c in (0..p).rev() {
        let s: f64 = (c + 1..p).map(|k| a[c * p + k] * x[k]).sum();
        x[c] = (b[c] - s) / a[c * p + c];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

fn find(f: f64) -> usize {
    grid().iter().position(|&x| x >= f).unwrap_or(grid().len() - 1)
}

/// Zona da correggere (Hz). Sotto: dove la cassa scende (media di un'ottava, o di quanto c'è fino
/// a 20 Hz, almeno 1/3, sotto l'obiettivo di 6 dB), cercata fino a 25 Hz (RoomCurve si fermava a
/// 40 Hz); mai dove il rapporto segnale/rumore è sotto 20 dB. Sopra: caduta del tweeter (1/3 di
/// ottava sotto di 8 dB), al massimo 16 kHz senza calibrazione del microfono. Sub: in alto fino
/// a `sub_max` o alla caduta (1/3 di ottava sotto di 6 dB), in basso caduta di 8 dB.
fn zone(diff: &[f64], snr: &[f64], o: &EqOpts) -> (f64, f64) {
    let g = grid();
    let n = g.len();
    let (mut lo, mut hi) = (o.fmin, o.fmax);
    if !o.fixed_range {
        if !o.is_sub {
            let mut i = find(150.0);
            let stop = find(25.0);
            while i > stop {
                let wl = i.min(48);
                let d: f64 = diff[i - wl..=i].iter().sum::<f64>() / (wl + 1) as f64;
                let u: f64 = diff[i - 16..=i].iter().sum::<f64>() / 17.0;
                if d < -6.0 && u < -6.0 {
                    lo = lo.max(g[i] * 1.12);
                    break;
                }
                i -= 1;
            }
            let mut i = find(4000.0);
            while i + 16 < n {
                let d: f64 = diff[i..i + 16].iter().sum::<f64>() / 16.0;
                if d < -8.0 {
                    hi = hi.min(g[i] / 1.12);
                    break;
                }
                i += 1;
            }
        } else {
            hi = hi.min(o.sub_max);
            // caduta in alto: 1/3 di ottava sotto l'obiettivo di 6 dB (niente aumenti per
            // riempire il passa-basso del sub)
            let mut i = find(60.0);
            while i + 16 < n && g[i] < hi {
                let d: f64 = diff[i..i + 16].iter().sum::<f64>() / 16.0;
                if d < -6.0 {
                    hi = hi.min(g[i] / 1.12);
                    break;
                }
                i += 1;
            }
            let mut i = find(50.0);
            let stop = find(25.0);
            while i > stop {
                let wl = i.min(24);
                let d: f64 = diff[i - wl..=i].iter().sum::<f64>() / (wl + 1) as f64;
                if d < -8.0 {
                    lo = lo.max(g[i] * 1.12);
                    break;
                }
                i -= 1;
            }
        }
        // rumore: dal basso finché il rapporto è sotto 20 dB
        let mut i = 0;
        while i < n && g[i] < 200.0 && snr[i] < 20.0 {
            i += 1;
        }
        if i > 0 && i < n {
            lo = lo.max(g[i]);
        }
    }
    // senza calibrazione del microfono al massimo 16 kHz, se la zona non è scelta a mano
    if !o.mic_calibrated && !o.fixed_range {
        hi = hi.min(16000.0);
    }
    (lo, hi.max(lo * 1.5))
}

/// Curva media dei punti per l'EQ e dispersione (dB sulla griglia).
///
/// Media in dB dei punti smussati ([`smooth_eq`]): è la curva che, corretta, dà lo scarto
/// quadratico medio più basso su tutti i punti (con la media in potenza un picco presente in un
/// punto solo diventa un picco "medio" da tagliare, e peggiora gli altri). In alto il punto
/// principale pesa di più, come in RoomCurve ([`main_boost_at`]). La dispersione è la
/// deviazione standard pesata.
pub fn mean_curve(points: &[EqPoint], main: usize) -> (Vec<f64>, Vec<f64>) {
    let g = grid();
    let n = g.len();
    let per: Vec<Vec<f64>> = points.iter().map(|p| smooth_eq(p.mag)).collect();
    let wp = |p: usize, f: f64| points[p].weight * if p == main { main_boost_at(f) } else { 1.0 };
    let mut avg = vec![0.0; n];
    let mut sd = vec![0.0; n];
    for i in 0..n {
        let wsum: f64 = (0..per.len()).map(|p| wp(p, g[i])).sum::<f64>().max(1e-12);
        let m = (0..per.len()).map(|p| wp(p, g[i]) * per[p][i]).sum::<f64>() / wsum;
        avg[i] = m;
        sd[i] = ((0..per.len())
            .map(|p| wp(p, g[i]) * (per[p][i] - m).powi(2))
            .sum::<f64>()
            / wsum)
            .sqrt();
    }
    (avg, sd)
}

/// autoPEQ di ACT su più punti. `main` è l'indice del punto principale (pesa di più in alto,
/// come in RoomCurve).
pub fn auto_eq(points: &[EqPoint], main: usize, target: &Target, o: &EqOpts) -> AutoPeq {
    auto_eq_on(points, main, target, o, None, None)
}

/// Come [`auto_eq`], sopra una correzione già applicata (`base`, dB sulla griglia: entra nello
/// scarto e nei vincoli di aumento e taglio) e con le campane solo sotto `bell_max` Hz. Lo scarto
/// si guarda su tutta la zona, così i fianchi delle campane che sconfinano sopra `bell_max` contano.
/// I filtri restituiti sono solo quelli nuovi; `predicted` comprende anche `base`.
pub fn auto_eq_on(
    points: &[EqPoint],
    main: usize,
    target: &Target,
    o: &EqOpts,
    base: Option<&[f64]>,
    bell_max: Option<f64>,
) -> AutoPeq {
    let g = grid();
    let n = g.len();
    let refs: Vec<&[f64]> = points.iter().map(|p| p.mag).collect();
    let ws: Vec<f64> = points.iter().map(|p| p.weight).collect();
    let (avg, sd) = mean_curve(points, main);
    let avg_raw = average_w(&refs, &ws, main);
    // rapporto segnale/rumore: il peggiore fra i punti
    let snr: Vec<f64> = (0..n)
        .map(|i| {
            points
                .iter()
                .filter(|p| p.noise.len() == n)
                .map(|p| smooth(p.mag, 3.0)[i] - p.noise[i])
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    // obiettivo al livello della misura
    let tgt = target.on_grid();
    let (r0, r1) = if o.is_sub { (40.0, 100.0) } else { (300.0, 2000.0) };
    let offset = band_mean(&avg, r0, r1) - band_mean(&tgt, r0, r1);
    let t: Vec<f64> = tgt.iter().map(|v| v + offset).collect();
    let diff: Vec<f64> = avg.iter().zip(&t).map(|(a, b)| a - b).collect();
    let range = zone(&diff, &snr, o);
    let base: Vec<f64> = base.map_or_else(|| vec![0.0; n], |b| b.to_vec());
    let diff: Vec<f64> = diff.iter().zip(&base).map(|(d, b)| d + b).collect();
    let bells = (range.0, bell_max.map_or(range.1, |m| m.min(range.1)));
    // pesi
    // buco stretto: la media (in potenza, non smussata) sotto la sua versione a 1/3 di ottava
    let third = smooth(&avg_raw, 3.0);
    let fine = smooth_eq(&avg_raw);
    let w: Vec<f64> = (0..n)
        .map(|i| {
            if g[i] < range.0 || g[i] > range.1 {
                return 0.0;
            }
            let spread = 1.0 / (1.0 + (sd[i] / 3.0).powi(2));
            let noise = ((snr[i] - 20.0) / 10.0).clamp(0.0, 1.0);
            let null = if fine[i] - third[i] < -3.0 { 0.2 } else { 1.0 };
            spread * noise * null
        })
        .collect();
    let zone_idx: Vec<usize> = (0..n).filter(|&i| g[i] >= range.0 && g[i] <= range.1).collect();
    let wsum = w.iter().sum();
    let pb = Problem {
        wsum,
        o,
        trig: Trig::new(o.fs),
        diff,
        w,
        zone: zone_idx,
        bells,
        base,
    };

    // parametri: terne (ln f, g, ln Q) delle campane
    let mut x: Vec<f64> = Vec::new();
    let mut eq = vec![0.0; n];
    let mut best = pb.rms(&eq);
    let mut tried = vec![false; n];
    let mut attempts = 0;
    while x.len() / 3 < o.max_filters && attempts < 3 * o.max_filters {
        // candidato: lo scarto che pesa di più (i buchi contano meno), fuori dalle zone già provate
        let score = |i: usize| {
            let e = pb.diff[i] + eq[i];
            pb.w[i] * if e > 0.0 { e } else { -e / o.peak_weight }
        };
        let Some(i) = (0..n)
            .filter(|&i| !tried[i] && pb.w[i] > 0.0 && g[i] >= bells.0 && g[i] <= bells.1)
            .max_by(|&a, &b| score(a).total_cmp(&score(b)))
        else {
            break;
        };
        let e = pb.diff[i] + eq[i];
        if e.abs() < 0.5 {
            break;
        }
        attempts += 1;
        // larghezza: dove lo scarto resta oltre metà, dallo stesso lato
        let same = |j: usize| (pb.diff[j] + eq[j]) * e.signum() >= e.abs() / 2.0;
        let (mut a, mut b) = (i, i);
        while a > 0 && same(a - 1) {
            a -= 1;
        }
        while b + 1 < n && same(b + 1) {
            b += 1;
        }
        let bw = ((b - a + 1) as f64 / 48.0).max(1.0 / 24.0);
        let q = 2f64.powf(bw / 2.0) / (2f64.powf(bw) - 1.0);
        let mut xn = x.clone();
        xn.extend([g[i].ln(), -e, q.ln()]);
        pb.optimize(&mut xn, 40);
        let eqn = pb.eq_curve(&xn);
        let r = pb.rms(&eqn);
        if best - r < 0.02 {
            // non serve: la zona non si riprova, ma il posto resta libero
            for t in tried.iter_mut().take((i + 8).min(n - 1) + 1).skip(i.saturating_sub(8)) {
                *t = true;
            }
            continue;
        }
        x = xn;
        eq = eqn;
        best = r;
    }
    // via le campane quasi inutili, rifinitura, arrotondamento
    let mut k = 0;
    while k < x.len() / 3 {
        if x[3 * k + 1].abs() < 0.25 {
            x.drain(3 * k..3 * k + 3);
        } else {
            k += 1;
        }
    }
    if !x.is_empty() {
        pb.optimize(&mut x, 100);
    }
    let filters: Vec<Filter> = (0..x.len() / 3)
        .map(|k| {
            Filter::peak(
                js_round(x[3 * k].exp() * 10.0) / 10.0,
                js_round(x[3 * k + 2].exp() * 100.0) / 100.0,
                js_round(x[3 * k + 1] * 10.0) / 10.0,
            )
        })
        .collect();
    let mut eq = vec![0.0; n];
    for f in &filters {
        for (e, v) in eq.iter_mut().zip(pb.trig.bell_db(f.f, f.g, f.q, o.fs)) {
            *e += v;
        }
    }
    AutoPeq {
        filters,
        target: t,
        predicted: avg.iter().zip(&eq).zip(&pb.base).map(|((a, e), b)| a + e + b).collect(),
        smoothed: avg,
        range,
        offset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::peq_response;

    fn flat_target() -> Target {
        Target::preset("flat")
    }

    /// Punti finti: stessa "stanza" (filtri) più differenze fra punti.
    fn points(room: &[Filter], extra: &[Vec<Filter>]) -> Vec<Vec<f64>> {
        extra
            .iter()
            .map(|e| {
                let mut all = room.to_vec();
                all.extend(e.iter().copied());
                peq_response(&all, grid(), 48000.0)
            })
            .collect()
    }

    fn residual(r: &AutoPeq) -> f64 {
        let g = grid();
        let v: Vec<f64> = (0..g.len())
            .filter(|&i| g[i] >= r.range.0 && g[i] <= r.range.1)
            .map(|i| r.predicted[i] - r.target[i])
            .collect();
        (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt()
    }

    #[test]
    fn corregge_picchi_della_stanza() {
        let room = [
            Filter::peak(45.0, 5.0, 10.0),
            Filter::peak(105.0, 4.0, 12.0),
            Filter::peak(350.0, 1.5, 5.0),
        ];
        let m = points(&room, &[vec![]]);
        let pts = [EqPoint {
            mag: &m[0],
            noise: &[],
            weight: 1.0,
        }];
        let r = auto_eq(
            &pts,
            0,
            &flat_target(),
            &EqOpts {
                mic_calibrated: true,
                ..Default::default()
            },
        );
        assert!(residual(&r) < 0.3, "resto {} dB, filtri {:?}", residual(&r), r.filters);
        assert!(r.filters.len() <= 6, "{:?}", r.filters);
    }

    #[test]
    fn aumento_totale_limitato() {
        // un buco largo di −10 dB: due campane +3 non devono sommarsi a +6
        let room = [Filter::peak(80.0, 1.0, -10.0)];
        let m = points(&room, &[vec![]]);
        let pts = [EqPoint {
            mag: &m[0],
            noise: &[],
            weight: 1.0,
        }];
        let o = EqOpts {
            mic_calibrated: true,
            ..Default::default()
        };
        let r = auto_eq(&pts, 0, &flat_target(), &o);
        let eq: Vec<f64> = r.predicted.iter().zip(&r.smoothed).map(|(p, s)| p - s).collect();
        let mx = eq.iter().fold(f64::NEG_INFINITY, |a, &b| a.max(b));
        assert!(mx < o.max_boost + 0.15, "aumento totale {mx} dB");
    }

    #[test]
    fn niente_aumenti_alti_senza_calibrazione() {
        let room = [Filter::peak(12000.0, 1.0, -6.0)];
        let m = points(&room, &[vec![]]);
        let pts = [EqPoint {
            mag: &m[0],
            noise: &[],
            weight: 1.0,
        }];
        let r = auto_eq(&pts, 0, &flat_target(), &EqOpts::default());
        let g = grid();
        let eq: Vec<f64> = r.predicted.iter().zip(&r.smoothed).map(|(p, s)| p - s).collect();
        let mx = (0..g.len())
            .filter(|&i| g[i] > 8000.0)
            .map(|i| eq[i])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(mx < 0.15, "aumento sopra 8 kHz {mx} dB");
        assert!(r.range.1 <= 16000.0);
    }

    #[test]
    fn dove_i_punti_non_sono_d_accordo_corregge_meno() {
        // picco comune a 60 Hz; a 2 kHz un picco che c'è in un punto solo su tre
        let room = [Filter::peak(60.0, 5.0, 8.0)];
        let m = points(
            &room,
            &[
                vec![Filter::peak(2000.0, 4.0, 8.0)],
                vec![Filter::peak(2000.0, 4.0, -8.0)],
                vec![],
            ],
        );
        let pts: Vec<EqPoint> = m
            .iter()
            .map(|v| EqPoint {
                mag: v,
                noise: &[],
                weight: 1.0,
            })
            .collect();
        let r = auto_eq(
            &pts,
            0,
            &flat_target(),
            &EqOpts {
                mic_calibrated: true,
                ..Default::default()
            },
        );
        let at = |hz: f64| {
            let i = find(hz);
            r.predicted[i] - r.smoothed[i]
        };
        assert!(at(60.0) < -6.0, "60 Hz: {}", at(60.0));
        assert!(at(2000.0).abs() < 1.5, "2 kHz: {}", at(2000.0));
    }

    #[test]
    fn zona_bassa_trovata_sotto_40_hz() {
        // cassa che tiene fino a ~30 Hz e poi crolla (passa-alto di quarto ordine a 28 Hz)
        let hp = Filter {
            kind: Kind::HighPass,
            ..Filter::peak(28.0, 0.707, 0.0)
        };
        let m = points(&[hp, hp, Filter::peak(50.0, 4.0, 6.0)], &[vec![]]);
        let pts = [EqPoint {
            mag: &m[0],
            noise: &[],
            weight: 1.0,
        }];
        let r = auto_eq(
            &pts,
            0,
            &flat_target(),
            &EqOpts {
                mic_calibrated: true,
                ..Default::default()
            },
        );
        assert!(r.range.0 > 25.0 && r.range.0 < 40.0, "zona {:?}", r.range);
    }

    #[test]
    fn rumore_restringe_la_zona() {
        let m = points(&[Filter::peak(50.0, 4.0, 6.0)], &[vec![]]);
        let g = grid();
        // rumore alto sotto 35 Hz (S/R 10 dB), basso sopra
        let noise: Vec<f64> = g.iter().map(|&f| if f < 35.0 { -10.0 } else { -80.0 }).collect();
        let pts = [EqPoint {
            mag: &m[0],
            noise: &noise,
            weight: 1.0,
        }];
        let r = auto_eq(
            &pts,
            0,
            &flat_target(),
            &EqOpts {
                mic_calibrated: true,
                ..Default::default()
            },
        );
        assert!(r.range.0 >= 35.0, "zona {:?}", r.range);
    }
}
