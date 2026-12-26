//! Risposta in frequenza dalla risposta all'impulso (`response` di calmath.js).

use crate::fft::{Complex64, pow2, rfft};
use crate::grid::grid;
use crate::round_usize;
use std::f64::consts::PI;

/// Risposta complessa sulla griglia a 1/48 di ottava.
#[derive(Clone, Debug, Default)]
pub struct Response {
    /// Modulo in dB (10·log10(re² + im²)).
    pub mag: Vec<f64>,
    pub re: Vec<f64>,
    pub im: Vec<f64>,
}

/// Risposta con una finestra di `win_ms` millisecondi che parte da `start` (in RoomCurve
/// è comune a tutti i canali di un punto, così la fase porta anche i ritardi relativi).
/// Finestra: salita a coseno di 1 ms, discesa a coseno sull'ultimo quarto.
/// La FFT è lunga almeno mezzo secondo; i valori sulla griglia sono interpolati
/// linearmente fra i due bin vicini (parte reale e immaginaria separate).
pub fn response(ir: &[f32], fs: f64, start: usize, win_ms: f64) -> Response {
    response_n(ir, fs, start, win_ms, 0)
}

/// Come [`response`], con la FFT lunga almeno `min_n` campioni (più zeri in coda: i valori fra
/// un bin e l'altro sono più giusti vicino a picchi stretti).
pub fn response_n(ir: &[f32], fs: f64, start: usize, win_ms: f64, min_n: usize) -> Response {
    let l = ir.len().saturating_sub(start).min(round_usize(fs * win_ms / 1000.0));
    let n = pow2((l as f64).max(fs / 2.0).max(min_n as f64));
    let fade_in = round_usize(fs * 0.001);
    let fade_out = round_usize(l as f64 * 0.25);
    let tail = l as i64 - fade_out as i64;
    let x: Vec<f64> = (0..l)
        .map(|i| {
            let mut w = 1.0;
            if i < fade_in {
                w = 0.5 - 0.5 * (PI * i as f64 / fade_in as f64).cos();
            }
            if i as i64 > tail {
                w = 0.5 + 0.5 * (PI * (i as i64 - tail) as f64 / fade_out as f64).cos();
            }
            ir[start + i] as f64 * w
        })
        .collect();
    let (re, im) = on_grid(&rfft(&x, n), n, fs);
    let mag = re
        .iter()
        .zip(&im)
        .map(|(a, b)| 10.0 * (a * a + b * b + 1e-24).log10())
        .collect();
    Response { mag, re, im }
}

/// Valori sulla griglia dello spettro di un segnale reale lungo `n` (bin 0..=n/2):
/// interpolazione lineare fra i due bin vicini, parte reale e immaginaria separate,
/// come in calmath.js. Sopra n/2 si usa la simmetria del segnale reale.
pub(crate) fn on_grid(spec: &[Complex64], n: usize, fs: f64) -> (Vec<f64>, Vec<f64>) {
    let bin = |k: usize| -> Complex64 {
        if k <= n / 2 {
            spec[k]
        } else if k < n {
            spec[n - k].conj()
        } else {
            Complex64::new(f64::NAN, f64::NAN)
        }
    };
    let g = grid();
    let (mut re, mut im) = (Vec::with_capacity(g.len()), Vec::with_capacity(g.len()));
    for &f in g {
        let xk = f * n as f64 / fs;
        let i0 = xk.floor();
        let t = xk - i0;
        let (c0, c1) = (bin(i0 as usize), bin(i0 as usize + 1));
        re.push(c0.re * (1.0 - t) + c1.re * t);
        im.push(c0.im * (1.0 - t) + c1.im * t);
    }
    (re, im)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sweep::{F1, F2, deconvolve, make_sweep};
    use crate::{fft::convolve, onset};

    #[test]
    fn impulso_piatto() {
        let fs = 48000.0;
        let mut ir = vec![0f32; 48000];
        ir[1096] = 0.5; // 2 ms dopo l'inizio della finestra, fuori dalla salita
        let r = response(&ir, fs, 1000, 300.0);
        for (i, &m) in r.mag.iter().enumerate() {
            assert!((m + 6.0206).abs() < 1e-3, "{} Hz: {m} dB", grid()[i]);
        }
        // fase lineare di un ritardo di 96 campioni: -2π·f·96/fs (a 1 kHz)
        let k = grid().iter().position(|&f| f >= 1000.0).unwrap();
        let ph = r.im[k].atan2(r.re[k]);
        let att = -2.0 * PI * grid()[k] * 96.0 / fs;
        let d = (ph - att).rem_euclid(2.0 * PI);
        assert!(d < 0.02 || d > 2.0 * PI - 0.02, "fase {ph} contro {att}");
    }

    #[test]
    fn misura_completa_sintetica() {
        // sweep -> "stanza" (ritardo 7 ms, -6 dB) + silenzio iniziale -> deconvoluzione -> risposta
        let fs = 48000.0;
        let sw = make_sweep(fs, 3.0, F1, F2);
        let mut room = vec![0f32; 400];
        room[336] = 0.5;
        let mut rec = vec![0f32; 4800]; // 100 ms prima dello sweep, come PRE in RoomCurve
        rec.extend(convolve(&sw, &room, Some(sw.len() + 48000)));
        let ir = deconvolve(&rec, &sw, fs, F1, F2);
        let o = onset(&ir, fs);
        assert_eq!(o.peak, 4800 + 336);
        let r = response(&ir, fs, o.onset - 96, 300.0);
        // Sotto i 300 Hz la risposta esce un poco bassa (fino a -0,22 dB): il taglio netto a
        // 18 Hz della deconvoluzione lascia una coda lunga che la finestra di 300 ms tronca.
        // Sopra i 18,7 kHz la dissolvenza finale dello sweep abbassa lo spettro e la
        // regolarizzazione si fa sentire (-0,09 dB a 20 kHz). È il comportamento di
        // RoomCurve, qui solo misurato.
        for (i, &f) in grid().iter().enumerate() {
            let e = r.mag[i] + 6.0206;
            let tol = if f > 15000.0 {
                0.1
            } else if f >= 1000.0 {
                0.015
            } else {
                0.25
            };
            assert!(e.abs() < tol, "{f} Hz: scarto {e} dB");
        }
    }
}
