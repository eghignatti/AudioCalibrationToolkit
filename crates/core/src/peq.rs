//! EQ parametrica automatica (`autoPEQ` di calmath.js) e intensità della correzione
//! (`INTENS` e `softer` di calui.js).
//!
//! Dalla misura (media dei punti, sulla griglia) e dalla curva obiettivo calcola una serie di
//! campane che avvicinano la misura all'obiettivo:
//! 1. smussa la misura (1/6 di ottava, più largo in alto; per il sub 1/6 semplice);
//! 2. porta l'obiettivo al livello della misura (media 300–2000 Hz, per il sub 40–100 Hz);
//! 3. trova fin dove arriva la cassa (in basso e in alto) e lì non corregge;
//! 4. mette una campana alla volta sull'errore più grande, poi ritocca tutte le campane a
//!    piccoli passi (guadagno, frequenza, Q) finché l'errore scende.
//!
//! Regole: gli eccessi pesano più dei buchi (i buchi contano 0,6); i buchi stretti (meno di
//! 1/3 di ottava) non si riempiono, perché sono cancellazioni; gli aumenti sono solo larghi
//! (Q ≤ 3); in alto campane larghe (Q ≤ 2 da 5 kHz), aumento ≤ 3 dB da 6 kHz, taglio ≤ 6 dB
//! da 8 kHz (vedi [`crate::smooth::hf`]).

use crate::filters::{Filter, peq_response};
use crate::grid::grid;
use crate::js_round;
use crate::smooth::{band_mean, hf, smooth, smooth_hf};
use crate::target::Target;

/// Opzioni di [`auto_peq`] (come `opts` di RoomCurve).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoPeqOpts {
    /// Frequenza di campionamento dei filtri.
    pub fs: f64,
    /// Numero massimo di campane (RoomCurve ne usa 12).
    pub max_filters: usize,
    /// Aumento massimo (dB).
    pub max_boost: f64,
    /// Taglio massimo (dB).
    pub max_cut: f64,
    /// Calcolo per un subwoofer.
    pub is_sub: bool,
    /// Limite basso della correzione (Hz); con `fixed_range` falso può salire se la cassa non
    /// arriva così in basso.
    pub fmin: f64,
    /// Limite alto della correzione (Hz); con `fixed_range` falso può scendere se la cassa non
    /// arriva così in alto.
    pub fmax: f64,
    /// Limiti impostati a mano: nessun rilevamento automatico (nemmeno `sub_max`).
    pub fixed_range: bool,
    /// Limite alto per il sub (Hz).
    pub sub_max: f64,
    /// Errore sotto il quale si smette di aggiungere campane (dB).
    pub tol: f64,
}

impl Default for AutoPeqOpts {
    /// Valori predefiniti di RoomCurve in `compute()`: 12 campane, +3 / −12 dB, 20 Hz–20 kHz.
    fn default() -> Self {
        AutoPeqOpts {
            fs: 48000.0,
            max_filters: 12,
            max_boost: 3.0,
            max_cut: 12.0,
            is_sub: false,
            fmin: 20.0,
            fmax: 20000.0,
            fixed_range: false,
            sub_max: 160.0,
            tol: 1.0,
        }
    }
}

/// Risultato di [`auto_peq`].
#[derive(Clone, Debug, PartialEq)]
pub struct AutoPeq {
    /// Campane (frequenza al decimo di Hz, guadagno al decimo di dB, Q al centesimo).
    pub filters: Vec<Filter>,
    /// Obiettivo portato al livello della misura.
    pub target: Vec<f64>,
    /// Misura smussata.
    pub smoothed: Vec<f64>,
    /// Misura smussata con le campane applicate.
    pub predicted: Vec<f64>,
    /// Zona corretta (Hz).
    pub range: (f64, f64),
    /// Spostamento dato all'obiettivo (dB).
    pub offset: f64,
}

/// Aumento massimo alla frequenza `f`.
pub fn boost_cap(f: f64, max_boost: f64) -> f64 {
    if f >= hf::BOOST_F {
        max_boost.min(hf::BOOST_MAX)
    } else {
        max_boost
    }
}

/// Taglio massimo alla frequenza `f`.
pub fn cut_cap(f: f64, max_cut: f64) -> f64 {
    if f >= hf::CUT_F {
        max_cut.min(hf::CUT_MAX)
    } else {
        max_cut
    }
}

/// Indice del primo punto della griglia ≥ `f` (`findIndex`; −1 se non c'è).
fn find_index(f: f64) -> isize {
    grid().iter().position(|&x| x >= f).map_or(-1, |i| i as isize)
}

/// `Math.sign`
fn js_sign(x: f64) -> f64 {
    if x > 0.0 {
        1.0
    } else if x < 0.0 {
        -1.0
    } else {
        x
    }
}

/// EQ parametrica automatica: vedi la descrizione del modulo.
pub fn auto_peq(meas: &[f64], target: &Target, o: &AutoPeqOpts) -> AutoPeq {
    let g = grid();
    let n = g.len();
    let fs = o.fs;
    let sm = if o.is_sub {
        smooth(meas, 6.0)
    } else {
        smooth_hf(meas, 6.0)
    };
    let tgt = target.on_grid();
    let (r0, r1) = if o.is_sub { (40.0, 100.0) } else { (300.0, 2000.0) };
    let off = band_mean(&sm, r0, r1) - band_mean(&tgt, r0, r1);
    let t: Vec<f64> = tgt.iter().map(|v| v + off).collect();
    let diff = |j: usize| sm[j] - t[j];

    // limiti naturali del diffusore: niente correzione dove il diffusore non arriva
    let (mut lo, mut hi) = (o.fmin, o.fmax);
    if o.fixed_range {
        // limiti impostati a mano
    } else if !o.is_sub {
        // caduta naturale in basso: un'ottava intera sotto l'obiettivo di 6 dB, e anche il
        // terzo d'ottava più alto della finestra (i picchi della stanza sopra la caduta, es.
        // 80–110 Hz, vanno corretti; un buco della stanza non ferma la correzione)
        let mut i = find_index(150.0);
        while i > 48 {
            let iu = i as usize;
            let d: f64 = (iu - 48..=iu).map(diff).sum();
            let u: f64 = (iu - 16..=iu).map(diff).sum();
            if d / 49.0 < -6.0 && u / 17.0 < -6.0 {
                lo = lo.max(g[iu] * 1.12);
                break;
            }
            i -= 1;
        }
        // caduta naturale del tweeter: un terzo d'ottava intero sotto l'obiettivo di 8 dB
        let mut i = find_index(4000.0);
        while i >= 0 && (i as usize) + 16 < n {
            let iu = i as usize;
            let d: f64 = (iu..iu + 16).map(diff).sum();
            if d / 16.0 < -8.0 {
                hi = hi.min(g[iu] / 1.12);
                break;
            }
            i += 1;
        }
    } else {
        hi = hi.min(o.sub_max);
        let mut i = find_index(50.0);
        while i > 24 {
            let iu = i as usize;
            let d: f64 = (iu - 24..=iu).map(diff).sum();
            if d / 25.0 < -8.0 {
                lo = lo.max(g[iu] * 1.12);
                break;
            }
            i -= 1;
        }
    }
    let mut in_r: Vec<bool> = g.iter().map(|&f| f >= lo && f <= hi).collect();

    let weight = |v: f64| if v > 0.0 { v } else { v * 0.6 };
    let err = |filters: &[Filter]| -> Vec<f64> {
        let h = peq_response(filters, g, fs);
        (0..n).map(|i| sm[i] + h[i] - t[i]).collect()
    };
    let cost = |filters: &[Filter], in_r: &[bool]| -> f64 {
        err(filters)
            .iter()
            .zip(in_r)
            .filter(|(_, r)| **r)
            .map(|(v, _)| weight(*v).powi(2))
            .sum()
    };
    let clamp_g = |f: f64, gain: f64| (-cut_cap(f, o.max_cut)).max(boost_cap(f, o.max_boost).min(gain));

    let mut filters: Vec<Filter> = Vec::new();
    for _ in 0..o.max_filters {
        let e = err(&filters);
        let (mut bi, mut bv): (Option<usize>, f64) = (None, 0.0);
        for (i, &v) in e.iter().enumerate() {
            if !in_r[i] {
                continue;
            }
            let w = weight(v);
            if w.abs() > bv.abs() {
                bv = w;
                bi = Some(i);
            }
        }
        let Some(bi) = bi else { break };
        if e[bi].abs() < o.tol {
            break;
        }
        let sgn = js_sign(e[bi]);
        let half = e[bi].abs() / 2.0;
        let (mut a, mut b) = (bi, bi);
        while a > 0 && sgn * e[a] > half {
            a -= 1;
        }
        while b < n - 1 && sgn * e[b] > half {
            b += 1;
        }
        let bw = (1.0f64 / 24.0).max((b - a) as f64 / 48.0);
        if sgn < 0.0 && bw < 1.0 / 3.0 {
            // buchi stretti: non si riempiono (il giro conta comunque, come in RoomCurve)
            in_r[bi] = false;
            continue;
        }
        let r = 2f64.powf(bw);
        // tagli anche stretti (risonanze della stanza), aumenti solo larghi (Q fino a 3)
        let fb = g[bi];
        let q_top = (if fb < 300.0 {
            12.0
        } else if fb >= hf::Q_F {
            hf::Q_MAX
        } else {
            6.0
        })
        .min(if sgn > 0.0 { 99.0 } else { 3.0 });
        filters.push(Filter::peak(
            js_round(fb * 10.0) / 10.0,
            0.5f64.max(q_top.min(r.sqrt() / (r - 1.0))),
            clamp_g(fb, -e[bi]),
        ));
        // affinamento: piccoli passi su guadagno, frequenza e Q
        for _pass in 0..3 {
            for x in 0..filters.len() {
                for (k, steps) in [('g', [0.5, -0.5]), ('f', [1.03, 0.97]), ('q', [1.15, 0.87])] {
                    let mut best = cost(&filters, &in_r);
                    for s in steps {
                        let fl = &mut filters[x];
                        let old = match k {
                            'g' => fl.g,
                            'f' => fl.f,
                            _ => fl.q,
                        };
                        match k {
                            'g' => fl.g = clamp_g(fl.f, old + s),
                            'f' => {
                                fl.f = old * s;
                                if fl.f > 19000.0 {
                                    fl.f = 19000.0;
                                }
                                // come in RoomCurve il guadagno limitato resta anche se la
                                // nuova frequenza viene scartata
                                fl.g = clamp_g(fl.f, fl.g);
                            }
                            _ => {
                                let top = if fl.f >= hf::Q_F {
                                    hf::Q_MAX
                                } else if fl.g > 0.0 {
                                    3.0
                                } else {
                                    15.0
                                };
                                fl.q = 0.4f64.max(top.min(old * s));
                            }
                        }
                        let c = cost(&filters, &in_r);
                        if c < best - 1e-6 {
                            best = c;
                        } else {
                            let fl = &mut filters[x];
                            match k {
                                'g' => fl.g = old,
                                'f' => fl.f = old,
                                _ => fl.q = old,
                            }
                        }
                    }
                }
            }
        }
    }
    for x in &mut filters {
        x.f = js_round(x.f * 10.0) / 10.0;
        x.g = js_round(x.g * 10.0) / 10.0;
        x.q = js_round(x.q * 100.0) / 100.0;
    }
    let h = peq_response(&filters, g, fs);
    let predicted = (0..n).map(|i| sm[i] + h[i]).collect();
    AutoPeq {
        filters,
        target: t,
        smoothed: sm,
        predicted,
        range: (lo, hi),
        offset: off,
    }
}

/// Intensità della correzione (`INTENS` di calui.js).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Intensity {
    /// Delicata: sopra i 500 Hz corregge metà della differenza (rispetta di più il carattere
    /// delle casse).
    Soft,
    /// Normale.
    #[default]
    Normal,
    /// Decisa: 1 dB in più di aumento e 3 dB in più di taglio.
    Strong,
}

impl Intensity {
    /// Nome nei file e nelle opzioni.
    pub fn id(self) -> &'static str {
        match self {
            Intensity::Soft => "soft",
            Intensity::Normal => "normal",
            Intensity::Strong => "strong",
        }
    }

    pub fn parse(s: &str) -> Option<Intensity> {
        [Intensity::Soft, Intensity::Normal, Intensity::Strong]
            .into_iter()
            .find(|i| i.id() == s)
    }

    /// Quanta differenza dall'obiettivo si corregge sopra i 500 Hz (1 = tutta).
    pub fn k(self) -> f64 {
        if self == Intensity::Soft { 0.5 } else { 1.0 }
    }
    /// Aumento massimo in più (dB).
    pub fn extra_boost(self) -> f64 {
        if self == Intensity::Strong { 1.0 } else { 0.0 }
    }
    /// Taglio massimo in più (dB).
    pub fn extra_cut(self) -> f64 {
        if self == Intensity::Strong { 3.0 } else { 0.0 }
    }
}

/// Misura "ammorbidita" (`softer` di calui.js): sopra i 500 Hz la differenza dall'obiettivo
/// (portato al livello della misura fra 500 e 2000 Hz) si riduce al fattore `k`; sotto i 300 Hz
/// resta intera; in mezzo passaggio graduale in ottave. Così l'EQ corregge meno in alto.
pub fn soften(mag: &[f64], target: &Target, k: f64) -> Vec<f64> {
    let t = target.on_grid();
    let d: Vec<f64> = mag.iter().zip(&t).map(|(v, x)| v - x).collect();
    let off = band_mean(&d, 500.0, 2000.0);
    mag.iter()
        .zip(grid())
        .enumerate()
        .map(|(i, (&v, &f))| {
            let w = if f <= 300.0 {
                1.0
            } else if f >= 500.0 {
                k
            } else {
                1.0 - (1.0 - k) * (f / 300.0).log2() / (500f64 / 300.0).log2()
            };
            t[i] + off + w * (v - t[i] - off)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::Filter;

    fn flat_target() -> Target {
        Target::preset("flat")
    }

    #[test]
    fn misura_piatta_nessun_filtro() {
        let m = vec![-3.0; grid().len()];
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(r.filters.is_empty());
        assert!((r.offset + 3.0).abs() < 1e-12);
        assert_eq!(r.range, (20.0, 20000.0));
    }

    #[test]
    fn corregge_una_risonanza() {
        // risonanza della stanza a 63 Hz, +8 dB, Q 5: l'EQ la taglia
        let fs = 48000.0;
        let room = [Filter::peak(63.0, 5.0, 8.0)];
        let m = peq_response(&room, grid(), fs);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(!r.filters.is_empty());
        let f0 = &r.filters[0];
        assert!((f0.f / 63.0 - 1.0).abs() < 0.05 && f0.g < -6.0, "{f0:?}");
        // dopo la correzione resta poco (smussato a 1/6 di ottava)
        let i = grid().iter().position(|&f| f >= 63.0).unwrap();
        assert!(
            (r.predicted[i] - r.target[i]).abs() < 1.0,
            "resto {}",
            r.predicted[i] - r.target[i]
        );
    }

    #[test]
    fn buchi_stretti() {
        // Il controllo "buco stretto" si fa sulla misura già smussata a 1/6 di ottava.
        // Una cancellazione molto stretta (Q 30) resta stretta: la regola esclude un punto alla
        // volta, quindi resta al più un riempimento trascurabile (in RoomCurve +0,7 dB).
        let m = peq_response(&[Filter::peak(120.0, 30.0, -15.0)], grid(), 48000.0);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(r.filters.iter().all(|f| f.g < 1.0), "{:?}", r.filters);
        // Con Q 12 lo smussamento la allarga a 1/3 di ottava: RoomCurve la riempie, ma solo
        // fino all'aumento massimo (+3 dB) e con Q ≤ 3.
        let m = peq_response(&[Filter::peak(120.0, 12.0, -15.0)], grid(), 48000.0);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(
            r.filters.iter().all(|f| f.g <= 3.0 && (f.g <= 0.0 || f.q <= 3.0)),
            "{:?}",
            r.filters
        );
    }

    #[test]
    fn limiti_di_aumento_e_taglio() {
        // larga conca di -10 dB a 1 kHz: aumento al massimo 3 dB
        let m = peq_response(&[Filter::peak(1000.0, 0.7, -10.0)], grid(), 48000.0);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(r.filters.iter().all(|f| f.g <= 3.0 + 1e-9));
        // gobba di +12 dB a 10 kHz: taglio al massimo 6 dB, Q al massimo 2
        let m = peq_response(&[Filter::peak(10000.0, 1.0, 12.0)], grid(), 48000.0);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        for f in &r.filters {
            if f.f >= 8000.0 {
                assert!(f.g >= -6.0 - 1e-9, "{f:?}");
            }
            if f.f >= 5000.0 {
                assert!(f.q <= 2.0 + 1e-9, "{f:?}");
            }
        }
    }

    #[test]
    fn caduta_naturale_della_cassa() {
        // cassa che scende sotto i 60 Hz (Linkwitz-Riley del 4° ordine, -6 dB a 60 Hz): la
        // correzione parte da circa 75 Hz, dove la cassa è scesa di ~2,5 dB, così il calo
        // naturale non viene spinto (le campane, ritoccate, possono scivolare un poco più giù)
        let fs = 48000.0;
        let hp = [
            Filter {
                kind: crate::filters::Kind::HighPass,
                ..Filter::peak(60.0, crate::filters::Q_BUTTERWORTH, 0.0)
            },
            Filter {
                kind: crate::filters::Kind::HighPass,
                ..Filter::peak(60.0, crate::filters::Q_BUTTERWORTH, 0.0)
            },
        ];
        let m = peq_response(&hp, grid(), fs);
        let r = auto_peq(&m, &flat_target(), &AutoPeqOpts::default());
        assert!(r.range.0 > 70.0 && r.range.0 < 80.0, "zona {:?}", r.range);
        assert!(r.filters.iter().all(|f| f.g <= 3.0));
    }

    #[test]
    fn intensita_delicata() {
        let t = flat_target();
        let m: Vec<f64> = grid().iter().map(|&f| if f > 1000.0 { 4.0 } else { 0.0 }).collect();
        let s = soften(&m, &t, Intensity::Soft.k());
        let i_lo = grid().iter().position(|&f| f >= 100.0).unwrap();
        let i_hi = grid().iter().position(|&f| f >= 5000.0).unwrap();
        let off = band_mean(&m, 500.0, 2000.0);
        assert!((s[i_lo] - m[i_lo]).abs() < 1e-12); // sotto i 300 Hz invariata
        assert!((s[i_hi] - (off + 0.5 * (4.0 - off))).abs() < 1e-12); // sopra i 500 Hz a metà
        assert!(soften(&m, &t, 1.0).iter().zip(&m).all(|(a, b)| (a - b).abs() < 1e-12));
    }
}
