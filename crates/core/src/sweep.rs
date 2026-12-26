//! Sweep esponenziale e deconvoluzione (`makeSweep`, `deconvolve` di calmath.js).

use crate::fft::{Complex64, irfft, pow2, rfft};
use crate::round_usize;
use std::f64::consts::PI;

/// Frequenza iniziale predefinita dello sweep (Hz).
pub const F1: f64 = 18.0;
/// Frequenza finale predefinita dello sweep (Hz).
pub const F2: f64 = 21000.0;

/// Sweep esponenziale (seno a frequenza che cresce in modo esponenziale) da `f1` a `f2`
/// Hz in `t` secondi, con dissolvenza a coseno di 20 ms all'inizio e 50 ms alla fine.
/// Ampiezza di picco 1. Calcolo in f64, campioni salvati in f32 come in RoomCurve.
pub fn make_sweep(fs: f64, t: f64, f1: f64, f2: f64) -> Vec<f32> {
    let n = round_usize(fs * t);
    let l = t / (f2 / f1).ln();
    let mut x: Vec<f32> = (0..n)
        .map(|i| {
            let ti = i as f64 / fs;
            (2.0 * PI * f1 * l * ((ti / l).exp() - 1.0)).sin() as f32
        })
        .collect();
    let fi = round_usize(fs * 0.02).min(n);
    let fo = round_usize(fs * 0.05).min(n);
    for (i, v) in x.iter_mut().enumerate().take(fi) {
        *v = (*v as f64 * (0.5 - 0.5 * (PI * i as f64 / fi as f64).cos())) as f32;
    }
    for i in 0..fo {
        let j = n - 1 - i;
        x[j] = (x[j] as f64 * (0.5 - 0.5 * (PI * i as f64 / fo as f64).cos())) as f32;
    }
    x
}

/// Risposta all'impulso da una registrazione dello sweep: divisione degli spettri
/// (registrazione / sweep) con regolarizzazione. Fuori da `f1`–`f2` la regolarizzazione
/// è forte (1e-2 della potenza massima dello sweep), dentro è debole (1e-6).
/// Restituisce tanti campioni quanti la registrazione; l'istante 0 corrisponde
/// all'inizio della registrazione.
pub fn deconvolve(rec: &[f32], sweep: &[f32], fs: f64, f1: f64, f2: f64) -> Vec<f32> {
    let n = pow2((rec.len() + sweep.len()) as f64);
    let r: Vec<f64> = rec.iter().map(|&v| v as f64).collect();
    let s: Vec<f64> = sweep.iter().map(|&v| v as f64).collect();
    let fr = rfft(&r, n);
    let fsw = rfft(&s, n);
    let max_p = fsw.iter().map(|c| c.norm_sqr()).fold(0.0, f64::max);
    let mut h: Vec<Complex64> = fr
        .iter()
        .zip(&fsw)
        .enumerate()
        .map(|(k, (x, sw))| {
            let fk = k as f64 * fs / n as f64;
            let p = sw.norm_sqr();
            let eps = max_p * if fk < f1 || fk > f2 { 1e-2 } else { 1e-6 };
            x * sw.conj() / (p + eps)
        })
        .collect();
    let y = irfft(&mut h, n);
    y.iter().take(rec.len().min(n)).map(|&v| v as f32).collect()
}

/// Risposta all'impulso dallo sweep, metodo di ACT. Come [`deconvolve`] (divisione con
/// regolarizzazione), con due differenze:
/// - la regolarizzazione passa da debole a forte con una rampa a coseno in ottave (mezza
///   ottava sotto `f1`, un quarto sopra `f2`) invece che con un gradino;
/// - il limite di banda che ne risulta è reso **a fase minima**. Con la divisione regolarizzata
///   la risposta è quella vera moltiplicata per un passa-banda reale (a fase zero): il suo
///   passa-alto a ~18 Hz oscilla per decine di ms anche *prima* dell'impulso, la finestra che
///   parte 2 ms prima dell'arrivo taglia quella parte, e il modulo esce ~0,2 dB più basso fra
///   30 e 200 Hz. A fase minima il passa-banda è causale: nessuna oscillazione prima, modulo
///   giusto. La fase vicino ai limiti di banda cambia, ma uguale per tutti i canali misurati
///   con lo stesso sweep (non sposta gli allineamenti fra canali).
pub fn deconvolve_act(rec: &[f32], sweep: &[f32], fs: f64, f1: f64, f2: f64) -> Vec<f32> {
    let n = pow2((rec.len() + sweep.len()) as f64);
    let r: Vec<f64> = rec.iter().map(|&v| v as f64).collect();
    let s: Vec<f64> = sweep.iter().map(|&v| v as f64).collect();
    let fr = rfft(&r, n);
    let fsw = rfft(&s, n);
    let max_p = fsw.iter().map(|c| c.norm_sqr()).fold(0.0, f64::max);
    let (lo0, hi1) = (f1 / 2f64.sqrt(), f2 * 2f64.powf(0.25));
    let mut band = Vec::with_capacity(fsw.len());
    let mut h: Vec<Complex64> = fr
        .iter()
        .zip(&fsw)
        .enumerate()
        .map(|(k, (x, sw))| {
            let fk = k as f64 * fs / n as f64;
            // 1 = fuori banda (regolarizzazione forte), 0 = dentro (debole)
            let out = if fk <= lo0 {
                1.0
            } else if fk < f1 {
                0.5 + 0.5 * (PI * (fk / lo0).log2() / (f1 / lo0).log2()).cos()
            } else if fk <= f2 {
                0.0
            } else if fk < hi1 {
                0.5 - 0.5 * (PI * (fk / f2).log2() / (hi1 / f2).log2()).cos()
            } else {
                1.0
            };
            let p = sw.norm_sqr();
            let eps = max_p * (1e-6 + (1e-2 - 1e-6) * out);
            band.push(p / (p + eps));
            x * sw.conj() / (p + eps)
        })
        .collect();
    // fase minima del passa-banda |B| (metodo del cepstro) e rotazione della risposta
    let phase = min_phase(&band, n);
    for (v, ph) in h.iter_mut().zip(phase) {
        *v *= Complex64::from_polar(1.0, ph);
    }
    let y = irfft(&mut h, n);
    y.iter().take(rec.len().min(n)).map(|&v| v as f32).collect()
}

/// Fase (rad, bin 0..=n/2) del filtro a fase minima con modulo `mag` (lineare, bin 0..=n/2),
/// dal cepstro reale ripiegato.
fn min_phase(mag: &[f64], n: usize) -> Vec<f64> {
    let mut lg: Vec<Complex64> = mag.iter().map(|&m| Complex64::new(m.max(1e-12).ln(), 0.0)).collect();
    let mut c = irfft(&mut lg, n);
    for (k, v) in c.iter_mut().enumerate() {
        if k == 0 || k == n / 2 {
            continue;
        }
        *v = if k < n / 2 { 2.0 * *v } else { 0.0 };
    }
    rfft(&c, n).iter().map(|z| z.im).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fft::convolve;

    #[test]
    fn sweep_forma() {
        let fs = 48000.0;
        let x = make_sweep(fs, 3.0, F1, F2);
        assert_eq!(x.len(), 144000);
        assert_eq!(x[0], 0.0);
        assert!(x[x.len() - 1].abs() < 1e-3);
        let pk = x.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(pk <= 1.0 && pk > 0.999);
    }

    #[test]
    fn sweep_frequenza_istantanea() {
        // Contando i passaggi per lo zero in una finestra si ritrova f(t) = f1·e^(t/L).
        let fs = 48000.0;
        let t = 3.0;
        let x = make_sweep(fs, t, F1, F2);
        let l = t / (F2 / F1).ln();
        for &tc in &[0.5, 1.5, 2.5] {
            let c = (tc * fs) as usize;
            let w = 2400; // 50 ms
            let z = (c - w / 2..c + w / 2)
                .filter(|&i| (x[i] >= 0.0) != (x[i + 1] >= 0.0))
                .count();
            let f_mis = z as f64 / 2.0 / (w as f64 / fs);
            let f_att = F1 * (tc / l).exp();
            // il conteggio su una finestra dà la media della frequenza nella finestra
            assert!((f_mis / f_att - 1.0).abs() < 0.05, "t={tc}: {f_mis} contro {f_att}");
        }
    }

    #[test]
    fn deconvoluzione_ritrova_l_impulso() {
        let fs = 48000.0;
        let sw = make_sweep(fs, 1.0, F1, F2);
        // "stanza": diretto a 1000 campioni (0,5) e riflessione invertita a 1700 (-0,2)
        let mut room = vec![0f32; 2000];
        room[1000] = 0.5;
        room[1700] = -0.2;
        let rec = convolve(&sw, &room, Some(sw.len() + 6000));
        let ir = deconvolve(&rec, &sw, fs, F1, F2);
        assert_eq!(ir.len(), rec.len());
        let (k, m) = crate::peak_index(&ir, 0, ir.len());
        assert_eq!(k, 1000);
        // la risposta ricavata è limitata a 18 Hz – 21 kHz: il picco scende a circa
        // 0,5·(21000-18)/24000 = 0,437; il rapporto fra riflessione e diretto resta -0,4
        let att = 0.5 * (F2 - F1) / (fs / 2.0);
        assert!((m / att - 1.0).abs() < 0.06, "picco {m}, atteso circa {att}");
        let rapp = ir[1700] as f64 / ir[1000] as f64;
        assert!((rapp + 0.4).abs() < 0.01, "rapporto {rapp}");
        // lontano dagli impulsi resta quasi zero
        let resto = ir[3000..5000].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(resto < 1e-3, "residuo {resto}");
    }
}
