//! Ritardo con frazione di campione.
//!
//! Parte intera con una linea di ritardo circolare; frazione con un passa-tutto di Thiran del
//! 2° ordine (T. I. Laakso, V. Välimäki, M. Karjalainen, U. K. Laine, "Splitting the unit
//! delay", IEEE Signal Processing Magazine 13(1), 1996; lo stesso schema di CamillaDSP). Il
//! passa-tutto non tocca il modulo; il ritardo di gruppo è esatto alle basse frequenze e si
//! scosta solo vicino a Nyquist, dove fra casse diverse non conta. Il Thiran di ordine 2 è
//! stabile e preciso con ritardo D fra 1,1 e 2,1 campioni: per questo ogni ritardo ha 2
//! campioni in più fissi ([`BASE`]), uguali per tutti i canali.

use crate::biquad::{Section, settle_samples};
use act_core::filters::Biquad;

/// Ritardo fisso aggiunto a ogni linea (campioni), per tenere la frazione fra 1,1 e 2,1.
pub const BASE: usize = 2;

/// Linea di ritardo.
#[derive(Clone, Debug)]
pub struct Delay {
    buf: Vec<f64>,
    mask: usize,
    pos: usize,
    n: usize,
    frac: Option<Section>,
    /// Ritardo totale (campioni).
    total: f64,
}

/// Coefficienti del passa-tutto di Thiran del 2° ordine per un ritardo `d` (campioni).
pub fn thiran2(d: f64) -> Biquad {
    let a1 = -2.0 * (d - 2.0) / (d + 1.0);
    let a2 = (d - 1.0) * (d - 2.0) / ((d + 1.0) * (d + 2.0));
    Biquad {
        b0: a2,
        b1: a1,
        b2: 1.0,
        a1,
        a2,
    }
}

impl Delay {
    /// Ritardo di `samples` campioni (più [`BASE`]); `fractional` falso arrotonda al campione.
    /// `max` è il ritardo più lungo che la linea dovrà mai avere (alloca qui, non dopo).
    pub fn new(samples: f64, fractional: bool, max: usize) -> Self {
        let t = samples.max(0.0);
        let (n, frac) = if fractional {
            let fl = t.floor();
            let f = t - fl;
            if f < 0.1 {
                (
                    fl as usize,
                    if f > 0.0 {
                        Some(Section::new(thiran2(f + 2.0)))
                    } else {
                        None
                    },
                )
            } else {
                (fl as usize + 1, Some(Section::new(thiran2(f + 1.0))))
            }
        } else {
            (t.round() as usize + BASE, None)
        };
        // senza frazione (o frazione nulla) il Thiran con D = 2 è un ritardo di 2 campioni
        let n = if fractional && frac.is_none() { n + BASE } else { n };
        let len = (n.max(max + BASE + 1) + 1).next_power_of_two();
        let total = if fractional { t + BASE as f64 } else { n as f64 };
        Delay {
            buf: vec![0.0; len],
            mask: len - 1,
            pos: 0,
            n,
            frac,
            total,
        }
    }

    /// Ritardo totale (campioni, compreso [`BASE`]).
    pub fn total(&self) -> f64 {
        self.total
    }

    pub fn process(&mut self, buf: &mut [f64]) {
        if self.n > 0 {
            for v in buf.iter_mut() {
                self.buf[self.pos] = *v;
                *v = self.buf[(self.pos + self.buf.len() - self.n) & self.mask];
                self.pos = (self.pos + 1) & self.mask;
            }
        }
        if let Some(s) = &mut self.frac {
            s.process(buf);
        }
    }

    pub fn reset(&mut self) {
        self.buf.iter_mut().for_each(|v| *v = 0.0);
        if let Some(s) = &mut self.frac {
            s.reset();
        }
    }

    /// Campioni perché la linea sia "a regime" (piena e passa-tutto assestato).
    pub fn settle(&self) -> usize {
        self.n + 1 + self.frac.as_ref().map_or(0, |s| settle_samples(s.coefficients()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_delay_at(d: &mut Delay, f: f64, fs: f64) -> f64 {
        let n = 1 << 14;
        let mut x = vec![0.0; n];
        x[0] = 1.0;
        d.process(&mut x);
        let phase = |f: f64| {
            let w = 2.0 * std::f64::consts::PI * f / fs;
            let (mut re, mut im) = (0.0, 0.0);
            for (k, v) in x.iter().enumerate() {
                re += v * (w * k as f64).cos();
                im -= v * (w * k as f64).sin();
            }
            im.atan2(re)
        };
        let df = 1.0;
        let mut dp = phase(f + df) - phase(f - df);
        while dp > std::f64::consts::PI {
            dp -= 2.0 * std::f64::consts::PI;
        }
        while dp < -std::f64::consts::PI {
            dp += 2.0 * std::f64::consts::PI;
        }
        -dp / (2.0 * std::f64::consts::PI * 2.0 * df) * fs
    }

    #[test]
    fn ritardi_interi_e_frazionari() {
        let fs = 48000.0;
        for t in [0.0, 0.05, 0.3, 0.5, 0.97, 1.0, 7.25, 100.5, 480.0] {
            let mut d = Delay::new(t, true, 1000);
            assert!((d.total() - (t + BASE as f64)).abs() < 1e-9, "{t}: {}", d.total());
            for f in [50.0, 1000.0, 5000.0] {
                let g = group_delay_at(&mut d, f, fs);
                assert!((g - (t + BASE as f64)).abs() < 0.01, "{t} campioni a {f} Hz: {g}");
                d.reset();
            }
        }
        // arrotondato al campione
        let mut d = Delay::new(7.4, false, 100);
        let mut x = vec![0.0; 16];
        x[0] = 1.0;
        d.process(&mut x);
        assert_eq!(x.iter().position(|v| *v == 1.0), Some(7 + BASE));
    }

    #[test]
    fn modulo_piatto() {
        // il passa-tutto non cambia il modulo
        let mut d = Delay::new(3.37, true, 10);
        let n = 4096;
        let mut x = vec![0.0; n];
        x[0] = 1.0;
        d.process(&mut x);
        let spec = act_core::fft::rfft(&x, n);
        for c in &spec[1..n / 2] {
            assert!((c.norm() - 1.0).abs() < 1e-9);
        }
    }
}
