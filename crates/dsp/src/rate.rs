//! La stessa configurazione a un'altra frequenza di campionamento.
//!
//! I biquad si ridisegnano dai loro parametri (li calcola [`crate::Core::new`] alla frequenza
//! della configurazione); i ritardi sono in millisecondi. Restano da adattare le risposte
//! all'impulso, ricampionate qui, e i filtri che cadono oltre il limite di Nyquist.

use crate::graph::GraphConfig;

/// Mezza larghezza del nucleo (zeri del sinc per lato).
const HALF: f64 = 48.0;
/// Finestra di Kaiser: circa −100 dB fuori banda.
const BETA: f64 = 10.0;
/// Banda passante rispetto al Nyquist più basso dei due.
const BAND: f64 = 0.94;

fn bessel_i0(x: f64) -> f64 {
    let (mut s, mut t, mut k) = (1.0, 1.0, 1.0);
    while t > s * 1e-17 {
        t *= (x / 2.0 / k) * (x / 2.0 / k);
        s += t;
        k += 1.0;
    }
    s
}

/// Anticipo (campioni alla frequenza `to`) che [`resample_ir`] mette prima della risposta: serve a
/// non tagliare la prima metà del nucleo di una risposta che parte di colpo.
pub fn lead(from: f64, to: f64) -> usize {
    (HALF * (to / from).max(1.0)).ceil() as usize
}

/// Risposta all'impulso da `from` a `to` Hz, con la stessa risposta in frequenza e [`lead`]
/// campioni di ritardo in più.
pub fn resample_ir(ir: &[f32], from: f64, to: f64) -> Vec<f32> {
    let r = to / from;
    // taglio rispetto al Nyquist di partenza
    let c = r.min(1.0) * BAND;
    let half = HALF / r.min(1.0);
    let lead = lead(from, to) as f64;
    let n = (ir.len() as f64 * r + 2.0 * lead).ceil() as usize;
    let i0 = bessel_i0(BETA);
    (0..n)
        .map(|i| {
            let t = (i as f64 - lead) / r;
            let a = (t - half).ceil().max(0.0) as usize;
            let b = ((t + half).floor() + 1.0).clamp(0.0, ir.len() as f64) as usize;
            let s: f64 = (a..b.max(a))
                .map(|k| {
                    let x = t - k as f64;
                    let p = std::f64::consts::PI * c * x;
                    let sinc = if p.abs() < 1e-9 { 1.0 } else { p.sin() / p };
                    let w = bessel_i0(BETA * (1.0 - (x / half).powi(2)).max(0.0).sqrt()) / i0;
                    ir[k] as f64 * c * sinc * w
                })
                .sum();
            // guadagno: la somma dei campioni (la risposta a 0 Hz) resta la stessa
            (s / r) as f32
        })
        .collect()
}

impl GraphConfig {
    /// La configurazione alla frequenza `fs`. Con risposte all'impulso i canali che non ne hanno
    /// ricevono lo stesso ritardo in più di quelli che ce l'hanno ([`lead`]).
    pub fn at_rate(&self, fs: f64) -> GraphConfig {
        let mut c = self.clone();
        if fs == self.fs {
            return c;
        }
        c.fs = fs;
        let any = self.channels.iter().any(|c| c.fir.is_some());
        for ch in &mut c.channels {
            match &ch.fir {
                Some(h) => ch.fir = Some(resample_ir(h, self.fs, fs)),
                None if any => ch.delay_ms += lead(self.fs, fs) as f64 / fs * 1000.0,
                None => {}
            }
            // oltre 0,49 fs un biquad non si può disegnare, e lì non c'è segnale
            ch.filters.retain(|f| f.f < 0.49 * fs);
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::filters::{Filter, peq_response};

    fn dft(h: &[f32], f: f64, fs: f64) -> (f64, f64) {
        let w = 2.0 * std::f64::consts::PI * f / fs;
        h.iter().enumerate().fold((0.0, 0.0), |(re, im), (k, v)| {
            let (s, c) = (w * k as f64).sin_cos();
            (re + *v as f64 * c, im - *v as f64 * s)
        })
    }

    #[test]
    fn fir_ricampionato_stessa_risposta() {
        // risposta che parte di colpo, con un modo a 80 Hz e uno a 5 kHz
        let from = 48000.0;
        let ir: Vec<f32> = (0..4000)
            .map(|i| {
                let t = i as f64 / from;
                let m = |f: f64, d: f64| (2.0 * std::f64::consts::PI * f * t).cos() * (-t / d).exp();
                ((i == 0) as u8 as f64 + 0.01 * m(80.0, 0.01) + 0.05 * m(5000.0, 0.001)) as f32
            })
            .collect();
        for to in [44100.0, 88200.0, 96000.0, 192000.0] {
            let h = resample_ir(&ir, from, to);
            let l = lead(from, to) as f64 / to;
            for f in [20.0, 80.0, 1000.0, 5000.0, 12000.0, 18000.0] {
                let (a, b) = (dft(&ir, f, from), dft(&h, f, to));
                // si toglie il ritardo dell'anticipo e si confronta il numero complesso
                let (s, c) = (2.0 * std::f64::consts::PI * f * l).sin_cos();
                let b = (b.0 * c - b.1 * s, b.0 * s + b.1 * c);
                let e = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() / (a.0 * a.0 + a.1 * a.1).sqrt();
                assert!(e < 2e-3, "{to} Hz, {f} Hz: errore {e}");
            }
        }
    }

    #[test]
    fn configurazione_a_un_altra_frequenza() {
        let mut c = GraphConfig::passthrough(48000.0, 2);
        c.channels[0].filters = vec![Filter::peak(100.0, 5.0, -8.0), Filter::peak(22000.0, 1.0, 3.0)];
        assert_eq!(c.at_rate(48000.0), c);
        let d = c.at_rate(44100.0);
        assert_eq!(
            (d.fs, d.channels[0].filters.len(), d.channels[1].delay_ms),
            (44100.0, 1, 0.0)
        );
        c.channels[1].fir = Some(vec![1.0]);
        let d = c.at_rate(96000.0);
        assert!((d.channels[0].delay_ms - 1.0).abs() < 1e-9 && d.channels[1].fir.as_ref().unwrap().len() > 96);
    }

    #[test]
    fn campane_uguali_a_tutte_le_frequenze() {
        // campane come quelle dell'autoPEQ di ACT, fino a 16 kHz
        let g = act_core::grid();
        // ultima colonna: scarto ammesso (dB); vicino a Nyquist i 48 kHz piegano un po' la campana
        for (f, q, db, max) in [
            (40.0, 10.0, -12.0, 0.01),
            (1000.0, 2.0, 3.0, 0.05),
            (8000.0, 2.0, -5.0, 0.3),
            (15000.0, 1.5, -4.0, 0.6),
        ] {
            let r48 = peq_response(&[Filter::peak(f, q, db)], g, 48000.0);
            for fs in [44100.0, 96000.0, 192000.0] {
                let r = peq_response(&[Filter::peak(f, q, db)], g, fs);
                let d = g.iter().zip(&r48).zip(&r).filter(|((x, _), _)| **x <= 16000.0);
                let worst = d.map(|((_, a), b)| (a - b).abs()).fold(0.0, f64::max);
                println!("campana a {f} Hz, da 48000 a {fs}: scarto {worst:.3} dB");
                assert!(worst < max, "{f} Hz a {fs}: {worst} dB");
            }
        }
    }
}
