//! Progetto dei filtri biquad e loro risposta (`matchedPeak`, `biquadCoefs`, `biquadH`,
//! `peqResponse` di dsp.js; `lr4H` di calmath.js).
//!
//! Qui si calcolano solo i coefficienti e la risposta in frequenza: il DSP in tempo reale
//! (crate `act-dsp`) riceve i coefficienti così come sono, quindi quello che si vede nei
//! grafici e nei calcoli è quello che si sente.
//!
//! **Q.** In ACT il Q è sempre lineare. RoomCurve, come Web Audio, esprime il Q di passa-alto e
//! passa-basso in dB (`Q = 10^(q/20)`, Butterworth = −3,01 dB): la conversione si fa solo
//! leggendo dati di RoomCurve ([`Filter::from_roomcurve`]).

use crate::fft::Complex64;
use std::f64::consts::{FRAC_1_SQRT_2, PI, SQRT_2};

/// Q di Butterworth (1/√2): con due passa-basso (o passa-alto) uguali in serie si ottiene un
/// Linkwitz-Riley del 4° ordine.
pub const Q_BUTTERWORTH: f64 = FRAC_1_SQRT_2;

/// Tipo di filtro.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Campana (PEQ): frequenza, Q, guadagno. Progetto "matched" (Vicanek): la forma analogica
    /// anche vicino a Nyquist.
    Peaking,
    /// Campana del cookbook di R. Bristow-Johnson (trasformata bilineare): quella di Equalizer APO,
    /// JUCE e quasi tutti i programmi; si stringe vicino a Nyquist. Serve a rifare esattamente le
    /// correzioni di altri programmi (gemello di drizza).
    PeakingRbj,
    /// Scaffale basso, pendenza fissa S = 1 (il Q non conta).
    LowShelf,
    /// Scaffale alto, pendenza fissa S = 1 (il Q non conta).
    HighShelf,
    /// Passa-basso del 2° ordine (il guadagno non conta).
    LowPass,
    /// Passa-alto del 2° ordine (il guadagno non conta).
    HighPass,
    /// Notch (il guadagno non conta).
    Notch,
}

impl Kind {
    /// Dal nome usato da RoomCurve (e da Web Audio); `None` se sconosciuto
    /// (RoomCurve in quel caso usa un filtro che lascia passare tutto).
    pub fn from_roomcurve(name: &str) -> Option<Kind> {
        Some(match name {
            "peaking" => Kind::Peaking,
            "peaking-rbj" => Kind::PeakingRbj,
            "lowshelf" => Kind::LowShelf,
            "highshelf" => Kind::HighShelf,
            "lowpass" => Kind::LowPass,
            "highpass" => Kind::HighPass,
            "notch" => Kind::Notch,
            _ => return None,
        })
    }

    /// Nome usato da RoomCurve.
    pub fn roomcurve_name(self) -> &'static str {
        match self {
            Kind::Peaking => "peaking",
            Kind::PeakingRbj => "peaking-rbj",
            Kind::LowShelf => "lowshelf",
            Kind::HighShelf => "highshelf",
            Kind::LowPass => "lowpass",
            Kind::HighPass => "highpass",
            Kind::Notch => "notch",
        }
    }
}

/// Un filtro con i suoi parametri.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Filter {
    /// Acceso (un filtro spento non conta nella risposta).
    pub on: bool,
    pub kind: Kind,
    /// Frequenza (Hz).
    pub f: f64,
    /// Q lineare.
    pub q: f64,
    /// Guadagno (dB).
    pub g: f64,
}

impl Filter {
    /// Campana accesa.
    pub fn peak(f: f64, q: f64, g: f64) -> Filter {
        Filter {
            on: true,
            kind: Kind::Peaking,
            f,
            q,
            g,
        }
    }

    /// Da un filtro di RoomCurve (`{type, f, q, g, on}`): per passa-alto e passa-basso il Q è in
    /// dB e diventa lineare. `None` se il tipo è sconosciuto.
    pub fn from_roomcurve(kind: &str, f: f64, q: f64, g: f64, on: bool) -> Option<Filter> {
        let kind = Kind::from_roomcurve(kind)?;
        let q = match kind {
            Kind::LowPass | Kind::HighPass => q_from_db(q),
            _ => q,
        };
        Some(Filter { on, kind, f, q, g })
    }

    /// Coefficienti alla frequenza di campionamento `fs`.
    pub fn biquad(&self, fs: f64) -> Biquad {
        Biquad::design(self.kind, self.f, self.q, self.g, fs)
    }
}

/// Q in dB (convenzione di Web Audio per passa-alto e passa-basso) → Q lineare.
pub fn q_from_db(q_db: f64) -> f64 {
    10f64.powf(q_db / 20.0)
}

/// Coefficienti normalizzati (a0 = 1) di un biquad:
/// `y[n] = b0·x[n] + b1·x[n-1] + b2·x[n-2] − a1·y[n-1] − a2·y[n-2]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Biquad {
    /// Coefficienti come `biquadCoefs` di RoomCurve. Per la campana si usa la forma "matched"
    /// ([`matched_peak`]); se non è possibile (guadagno nullo, frequenza oltre 0,49·fs, valori
    /// non validi) la formula classica RBJ. Scaffali con pendenza fissa S = 1.
    pub fn design(kind: Kind, f: f64, q: f64, g: f64, fs: f64) -> Biquad {
        let w0 = 2.0 * PI * f / fs;
        let (cw, sw) = (w0.cos(), w0.sin());
        let a = 10f64.powf(g / 40.0);
        let (b0, b1, b2, a0, a1, a2);
        match kind {
            Kind::LowPass => {
                let al = sw / (2.0 * q);
                b0 = (1.0 - cw) / 2.0;
                b1 = 1.0 - cw;
                b2 = b0;
                a0 = 1.0 + al;
                a1 = -2.0 * cw;
                a2 = 1.0 - al;
            }
            Kind::HighPass => {
                let al = sw / (2.0 * q);
                b0 = (1.0 + cw) / 2.0;
                b1 = -(1.0 + cw);
                b2 = b0;
                a0 = 1.0 + al;
                a1 = -2.0 * cw;
                a2 = 1.0 - al;
            }
            Kind::Peaking | Kind::PeakingRbj => {
                if kind == Kind::Peaking {
                    if let Some(m) = matched_peak(f, q, g, fs) {
                        return m;
                    }
                }
                let al = sw / (2.0 * q);
                b0 = 1.0 + al * a;
                b1 = -2.0 * cw;
                b2 = 1.0 - al * a;
                a0 = 1.0 + al / a;
                a1 = -2.0 * cw;
                a2 = 1.0 - al / a;
            }
            Kind::Notch => {
                let al = sw / (2.0 * q);
                b0 = 1.0;
                b1 = -2.0 * cw;
                b2 = 1.0;
                a0 = 1.0 + al;
                a1 = -2.0 * cw;
                a2 = 1.0 - al;
            }
            Kind::LowShelf => {
                let al = sw / 2.0 * SQRT_2;
                let s = 2.0 * a.sqrt() * al;
                b0 = a * ((a + 1.0) - (a - 1.0) * cw + s);
                b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cw);
                b2 = a * ((a + 1.0) - (a - 1.0) * cw - s);
                a0 = (a + 1.0) + (a - 1.0) * cw + s;
                a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cw);
                a2 = (a + 1.0) + (a - 1.0) * cw - s;
            }
            Kind::HighShelf => {
                let al = sw / 2.0 * SQRT_2;
                let s = 2.0 * a.sqrt() * al;
                b0 = a * ((a + 1.0) + (a - 1.0) * cw + s);
                b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cw);
                b2 = a * ((a + 1.0) + (a - 1.0) * cw - s);
                a0 = (a + 1.0) - (a - 1.0) * cw + s;
                a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cw);
                a2 = (a + 1.0) - (a - 1.0) * cw - s;
            }
        }
        Biquad {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }

    /// Risposta complessa alla frequenza `f` (`biquadH`).
    pub fn h(&self, f: f64, fs: f64) -> Complex64 {
        let w = 2.0 * PI * f / fs;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let nr = self.b0 + self.b1 * c1 + self.b2 * c2;
        let ni = -(self.b1 * s1 + self.b2 * s2);
        let dr = 1.0 + self.a1 * c1 + self.a2 * c2;
        let di = -(self.a1 * s1 + self.a2 * s2);
        let den = dr * dr + di * di;
        Complex64::new((nr * dr + ni * di) / den, (ni * dr - nr * di) / den)
    }

    /// Coefficienti come in RoomCurve: `[b0, b1, b2, 1, a1, a2]`.
    pub fn to_array(&self) -> [f64; 6] {
        [self.b0, self.b1, self.b2, 1.0, self.a1, self.a2]
    }
}

/// Campana "matched" (`matchedPeak`): poli come il filtro analogico, zeri scelti per avere il
/// guadagno giusto a 0 Hz, al centro e a Nyquist. La formula classica (RBJ, bilineare) stringe e
/// deforma la campana sopra gli 8–10 kHz e cambia con la frequenza di campionamento; questa segue
/// il filtro analogico fino quasi a Nyquist. Sotto qualche kHz le due coincidono.
/// `None` se non si può usare (guadagno nullo, `f` ≥ 0,49·fs, parametri non validi).
pub fn matched_peak(f: f64, q: f64, g: f64, fs: f64) -> Option<Biquad> {
    // `!g` di JavaScript: vero per 0 e per NaN
    if !(f > 0.0 && q > 0.0 && fs > 0.0) || g == 0.0 || g.is_nan() || f >= fs * 0.49 {
        return None;
    }
    let a = 10f64.powf(g / 40.0);
    let g2 = 10f64.powf(g / 10.0);
    let w0 = 2.0 * PI * f / fs;
    let z = 1.0 / (2.0 * q * a); // smorzamento dei poli: denominatore analogico s² + s/(A·Q) + 1
    let e = (-z * w0).exp();
    let a2 = e * e;
    let a1 = if z <= 1.0 {
        -2.0 * e * (w0 * (1.0 - z * z).sqrt()).cos()
    } else {
        -2.0 * e * (w0 * (z * z - 1.0).sqrt()).cosh()
    };
    let aa0 = (1.0 + a1 + a2).powi(2);
    let aa1 = (1.0 - a1 + a2).powi(2);
    let aa2 = -4.0 * a2;
    // |H analogico|² alla pulsazione W
    let t = |w: f64| {
        let x = w / w0;
        let u = (1.0 - x * x).powi(2);
        (u + (a * x / q).powi(2)) / (u + (x / (a * q)).powi(2))
    };
    let p1 = (w0 / 2.0).sin().powi(2);
    let p0 = 1.0 - p1;
    let p2 = 4.0 * p0 * p1;
    let bb0 = aa0;
    let bb1 = aa1 * t(PI);
    let bb2 = (g2 * (aa0 * p0 + aa1 * p1 + aa2 * p2) - bb0 * p0 - bb1 * p1) / p2;
    let (s0, s1) = (bb0.sqrt(), bb1.sqrt());
    let b1 = (s0 - s1) / 2.0;
    let p = (s0 + s1) / 2.0;
    let d = p * p + bb2;
    if d < 0.0 || !d.is_finite() {
        return None;
    }
    let b0 = (p + d.sqrt()) / 2.0;
    let b2 = p - b0;
    let c = Biquad { b0, b1, b2, a1, a2 };
    c.to_array().iter().all(|v| v.is_finite()).then_some(c)
}

/// Risposta in dB di una serie di filtri alle frequenze date (`peqResponse`); i filtri spenti
/// non contano.
pub fn peq_response(filters: &[Filter], freqs: &[f64], fs: f64) -> Vec<f64> {
    let cs: Vec<Biquad> = filters.iter().filter(|f| f.on).map(|f| f.biquad(fs)).collect();
    freqs
        .iter()
        .map(|&fr| {
            let h = cs.iter().fold(Complex64::new(1.0, 0.0), |acc, c| acc * c.h(fr, fs));
            10.0 * (h.norm_sqr() + 1e-30).log10()
        })
        .collect()
}

/// Lato di un incrocio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Passa-basso (verso il sub).
    Low,
    /// Passa-alto (verso le casse).
    High,
}

/// Le due sezioni biquad (uguali) di un Linkwitz-Riley del 4° ordine a `fc`.
pub fn lr4_sections(side: Side, fc: f64, fs: f64) -> [Biquad; 2] {
    let kind = match side {
        Side::Low => Kind::LowPass,
        Side::High => Kind::HighPass,
    };
    let c = Biquad::design(kind, fc, q_from_db(bw_db()), 0.0, fs);
    [c, c]
}

/// Q di Butterworth in dB come in RoomCurve (`20·log10(√½)` ≈ −3,01): da qui si ricava il Q
/// lineare con [`q_from_db`], esattamente come fa RoomCurve.
pub fn bw_db() -> f64 {
    20.0 * FRAC_1_SQRT_2.log10()
}

/// Risposta complessa di un Linkwitz-Riley del 4° ordine (`lr4H`): il quadrato di un
/// Butterworth del 2° ordine.
pub fn lr4_h(side: Side, fc: f64, f: f64, fs: f64) -> Complex64 {
    let h = lr4_sections(side, fc, fs)[0].h(f, fs);
    h * h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(h: Complex64) -> f64 {
        10.0 * h.norm_sqr().log10()
    }

    #[test]
    fn costanti() {
        assert!((bw_db() + 3.0103).abs() < 1e-4);
        assert!((q_from_db(bw_db()) - Q_BUTTERWORTH).abs() < 1e-15);
        assert!((20.0 * Q_BUTTERWORTH.log10() - bw_db()).abs() < 1e-12);
    }

    #[test]
    fn campana() {
        for fs in [44100.0, 48000.0, 96000.0] {
            for (f, q, g) in [
                (100.0, 4.0, -6.0),
                (1000.0, 1.0, 3.0),
                (12000.0, 2.0, -4.0),
                (40.0, 0.3, 8.0),
            ] {
                let c = Biquad::design(Kind::Peaking, f, q, g, fs);
                // guadagno al centro e niente effetto lontano dal centro
                assert!(
                    (db(c.h(f, fs)) - g).abs() < 1e-9,
                    "{f} Hz Q {q} {g} dB a {fs}: {}",
                    db(c.h(f, fs))
                );
                assert!(db(c.h(f / 64.0, fs)).abs() < 0.1 + g.abs() * 0.02);
            }
        }
        // guadagno nullo: filtro neutro
        let c = Biquad::design(Kind::Peaking, 1000.0, 1.0, 0.0, 48000.0);
        assert!(db(c.h(1000.0, 48000.0)).abs() < 1e-12);
    }

    #[test]
    fn campana_uguale_a_frequenze_diverse() {
        // il motivo della forma "matched": una campana a 10 kHz ha la stessa forma a 44,1 e 96 kHz
        let (f, q, g) = (10000.0, 1.5, 6.0);
        let a = Biquad::design(Kind::Peaking, f, q, g, 44100.0);
        let b = Biquad::design(Kind::Peaking, f, q, g, 96000.0);
        for fr in [5000.0, 8000.0, 12000.0, 15000.0] {
            let d = db(a.h(fr, 44100.0)) - db(b.h(fr, 96000.0));
            assert!(d.abs() < 0.3, "{fr} Hz: {d} dB");
        }
    }

    #[test]
    fn scaffali_passa_alto_basso_notch() {
        let fs = 48000.0;
        let ls = Biquad::design(Kind::LowShelf, 100.0, 1.0, 6.0, fs);
        assert!((db(ls.h(10.0, fs)) - 6.0).abs() < 0.05 && db(ls.h(5000.0, fs)).abs() < 0.05);
        assert!((db(ls.h(100.0, fs)) - 3.0).abs() < 0.05); // metà del guadagno alla frequenza
        let hs = Biquad::design(Kind::HighShelf, 5000.0, 1.0, -4.0, fs);
        assert!((db(hs.h(20000.0, fs)) + 4.0).abs() < 0.15 && db(hs.h(100.0, fs)).abs() < 0.05);
        let lp = Biquad::design(Kind::LowPass, 1000.0, Q_BUTTERWORTH, 0.0, fs);
        assert!((db(lp.h(1000.0, fs)) + 3.0103).abs() < 0.01 && db(lp.h(10.0, fs)).abs() < 1e-6);
        let hp = Biquad::design(Kind::HighPass, 1000.0, Q_BUTTERWORTH, 0.0, fs);
        assert!((db(hp.h(1000.0, fs)) + 3.0103).abs() < 0.01 && db(hp.h(20000.0, fs)).abs() < 0.01);
        let n = Biquad::design(Kind::Notch, 1000.0, 5.0, 0.0, fs);
        assert!(db(n.h(1000.0, fs)) < -100.0);
    }

    #[test]
    fn linkwitz_riley() {
        let fs = 48000.0;
        for fc in [60.0, 80.0, 120.0] {
            let lo = lr4_h(Side::Low, fc, fc, fs);
            let hi = lr4_h(Side::High, fc, fc, fs);
            // -6 dB ciascuno all'incrocio, in fase: la somma è piatta (0 dB) a ogni frequenza
            assert!((db(lo) + 6.0206).abs() < 0.01 && (db(hi) + 6.0206).abs() < 0.01);
            for f in [20.0, fc / 2.0, fc, fc * 2.0, 1000.0] {
                let s = lr4_h(Side::Low, fc, f, fs) + lr4_h(Side::High, fc, f, fs);
                assert!(db(s).abs() < 1e-6, "{fc}: somma a {f} Hz = {} dB", db(s));
            }
        }
    }

    #[test]
    fn risposta_di_piu_filtri() {
        let fs = 48000.0;
        let fl = [
            Filter::peak(100.0, 2.0, -6.0),
            Filter {
                on: false,
                ..Filter::peak(1000.0, 1.0, 10.0)
            },
        ];
        let r = peq_response(&fl, &[100.0, 1000.0], fs);
        assert!((r[0] + 6.0).abs() < 1e-9 && r[1].abs() < 0.05);
        assert!(peq_response(&[], &[1000.0], fs)[0].abs() < 1e-12);
        let f = Filter::from_roomcurve("highpass", 80.0, bw_db(), 0.0, true).unwrap();
        assert!((f.q - Q_BUTTERWORTH).abs() < 1e-15);
        assert_eq!(Filter::from_roomcurve("allpass", 80.0, 1.0, 0.0, true), None);
    }
}
