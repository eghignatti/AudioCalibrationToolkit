//! Filtri biquad in cascata, in doppia precisione.
//!
//! Struttura: forma diretta II trasposta (TDF-II) in `f64`, come CamillaDSP. In virgola mobile
//! la TDF-II ha buone proprietà numeriche (J. O. Smith, *Introduction to Digital Filters*;
//! Dattorro 1988 preferiva la forma diretta I, ma per l'aritmetica a virgola fissa); in doppia
//! precisione il rumore di arrotondamento resta sotto i −250 dB anche per campane strette a
//! 20 Hz, dove in `f32` i poli vicini a z = 1 danno problemi. I valori subnormali nello stato
//! si azzerano a fine blocco (sono lentissimi da calcolare e inudibili).

use act_core::filters::Biquad;

/// Una sezione biquad con il suo stato.
#[derive(Clone, Debug)]
pub struct Section {
    c: Biquad,
    s1: f64,
    s2: f64,
}

impl Section {
    pub fn new(c: Biquad) -> Self {
        Section { c, s1: 0.0, s2: 0.0 }
    }

    #[inline(always)]
    pub fn tick(&mut self, x: f64) -> f64 {
        let c = &self.c;
        let y = self.s1 + c.b0 * x;
        self.s1 = self.s2 + c.b1 * x - c.a1 * y;
        self.s2 = c.b2 * x - c.a2 * y;
        y
    }

    pub fn process(&mut self, buf: &mut [f64]) {
        for v in buf.iter_mut() {
            *v = self.tick(*v);
        }
        if self.s1.is_subnormal() {
            self.s1 = 0.0;
        }
        if self.s2.is_subnormal() {
            self.s2 = 0.0;
        }
    }

    pub fn reset(&mut self) {
        self.s1 = 0.0;
        self.s2 = 0.0;
    }

    pub fn coefficients(&self) -> &Biquad {
        &self.c
    }

    /// Campioni perché la risposta libera scenda di 60 dB (dal polo più lento).
    pub fn settle(&self) -> usize {
        settle_samples(&self.c)
    }
}

/// Raggio del polo più lento di un biquad (1 o più = instabile o integratore).
pub fn pole_radius(c: &Biquad) -> f64 {
    let disc = c.a1 * c.a1 - 4.0 * c.a2;
    if disc < 0.0 {
        c.a2.max(0.0).sqrt()
    } else {
        let r = disc.sqrt();
        ((-c.a1 + r) / 2.0).abs().max(((-c.a1 - r) / 2.0).abs())
    }
}

/// Campioni perché la risposta libera di un biquad scenda di 60 dB.
pub fn settle_samples(c: &Biquad) -> usize {
    let r = pole_radius(c);
    if r <= 0.0 {
        2
    } else if r >= 1.0 {
        usize::MAX
    } else {
        ((1e-3f64).ln() / r.ln()).ceil() as usize + 2
    }
}

/// Più sezioni in serie.
#[derive(Clone, Debug, Default)]
pub struct Cascade {
    sections: Vec<Section>,
}

impl Cascade {
    pub fn new(coeffs: impl IntoIterator<Item = Biquad>) -> Self {
        Cascade {
            sections: coeffs.into_iter().map(Section::new).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.sections.is_empty()
    }

    pub fn len(&self) -> usize {
        self.sections.len()
    }

    /// Una sezione dopo l'altra su tutto il blocco (più veloce e identico al campione per campione).
    pub fn process(&mut self, buf: &mut [f64]) {
        for s in &mut self.sections {
            s.process(buf);
        }
    }

    pub fn reset(&mut self) {
        self.sections.iter_mut().for_each(Section::reset);
    }

    /// Tempo di assestamento (campioni): somma di quelli delle sezioni, limitata a `max`.
    pub fn settle(&self, max: usize) -> usize {
        self.sections
            .iter()
            .map(Section::settle)
            .fold(0usize, |a, b| a.saturating_add(b))
            .min(max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::filters::{Filter, Kind, peq_response};

    /// Risposta in frequenza misurata facendo passare un impulso e calcolando la DFT a `f`.
    fn measured_db(c: &mut Cascade, f: f64, fs: f64, n: usize) -> f64 {
        let mut x = vec![0.0; n];
        x[0] = 1.0;
        c.process(&mut x);
        let w = 2.0 * std::f64::consts::PI * f / fs;
        let (mut re, mut im) = (0.0, 0.0);
        for (k, v) in x.iter().enumerate() {
            re += v * (w * k as f64).cos();
            im -= v * (w * k as f64).sin();
        }
        10.0 * (re * re + im * im).log10()
    }

    #[test]
    fn risposta_uguale_al_progetto() {
        let fs = 48000.0;
        let fl = [
            Filter::peak(20.0, 10.0, -12.0),
            Filter::peak(1000.0, 2.0, 6.0),
            Filter {
                on: true,
                kind: Kind::HighShelf,
                f: 8000.0,
                q: act_core::Q_BUTTERWORTH,
                g: -3.0,
            },
            Filter {
                on: true,
                kind: Kind::HighPass,
                f: 15.0,
                q: act_core::Q_BUTTERWORTH,
                g: 0.0,
            },
        ];
        let freqs = [10.0, 20.0, 31.5, 100.0, 1000.0, 5000.0, 12000.0, 20000.0];
        let expect = peq_response(&fl, &freqs, fs);
        for (f, e) in freqs.iter().zip(expect) {
            let mut c = Cascade::new(fl.iter().map(|x| x.biquad(fs)));
            let m = measured_db(&mut c, *f, fs, 1 << 18);
            assert!((m - e).abs() < 1e-6, "{f} Hz: {m} contro {e}");
        }
    }

    #[test]
    fn rumore_numerico_trascurabile() {
        // campana stretta a 20 Hz: +12 dB e poi −12 dB devono ridare il segnale
        let fs = 48000.0;
        let up = Filter::peak(20.0, 10.0, 12.0).biquad(fs);
        let down = Filter::peak(20.0, 10.0, -12.0).biquad(fs);
        let mut c = Cascade::new([up, down]);
        let n = 96000;
        let x: Vec<f64> = (0..n)
            .map(|i| (i as f64 * 0.37).sin() * 0.5 + (i as f64 * 0.0026).sin() * 0.5)
            .collect();
        let mut y = x.clone();
        c.process(&mut y);
        // la coppia non è esattamente l'identità (campane matched), ma lo scarto è piccolissimo
        let err = x
            .iter()
            .zip(&y)
            .skip(48000)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        assert!(err < 1e-3, "{err}");
    }

    #[test]
    fn assestamento() {
        let fs = 48000.0;
        // campana che taglia −12 dB, Q 10 a 20 Hz: poli con Q·A = 5 (A = 10^(−12/40)),
        // costante di tempo Q·A/(π f) ≈ 80 ms, −60 dB in ≈ 6,9 costanti ≈ 0,55 s
        let tau = 10.0 * 10f64.powf(-12.0 / 40.0) / (std::f64::consts::PI * 20.0);
        let expect = 1e3f64.ln() * tau * fs;
        let s = settle_samples(&Filter::peak(20.0, 10.0, -12.0).biquad(fs)) as f64;
        assert!((s - expect).abs() < 0.03 * expect, "{s} contro {expect}");
        // quella che alza ha i poli meno smorzati: più lenta
        assert!(settle_samples(&Filter::peak(20.0, 10.0, 12.0).biquad(fs)) as f64 > 3.5 * expect);
        assert!(settle_samples(&Filter::peak(5000.0, 1.0, 3.0).biquad(fs)) < 200);
        assert_eq!(Cascade::default().settle(100), 0);
    }
}
