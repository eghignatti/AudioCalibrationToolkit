//! FFT reale (realfft/rustfft) con le dimensioni di RoomCurve (potenze di 2).
//!
//! RoomCurve usa una radix-2 complessa scritta a mano; qui si usa la FFT reale, che dà
//! lo stesso risultato (a meno di errori di arrotondamento) in metà tempo.

use realfft::RealFftPlanner;
pub use realfft::num_complex::Complex64;

/// La più piccola potenza di 2 maggiore o uguale a `n` (`pow2` di calmath.js; minimo 1).
pub fn pow2(n: f64) -> usize {
    let mut p = 1usize;
    while (p as f64) < n {
        p <<= 1;
    }
    p
}

/// FFT di `x` riempito di zeri fino a `n`: restituisce i bin 0..=n/2.
pub fn rfft(x: &[f64], n: usize) -> Vec<Complex64> {
    let mut planner = RealFftPlanner::<f64>::new();
    let r2c = planner.plan_fft_forward(n);
    let mut inp = r2c.make_input_vec();
    let m = x.len().min(n);
    inp[..m].copy_from_slice(&x[..m]);
    let mut out = r2c.make_output_vec();
    r2c.process(&mut inp, &mut out).expect("dimensioni FFT");
    out
}

/// FFT inversa (normalizzata, come quella di calmath.js) dei bin 0..=n/2 di un segnale reale.
/// La parte immaginaria dei bin 0 e n/2 viene ignorata.
pub fn irfft(spec: &mut [Complex64], n: usize) -> Vec<f64> {
    let mut planner = RealFftPlanner::<f64>::new();
    let c2r = planner.plan_fft_inverse(n);
    spec[0].im = 0.0;
    if n % 2 == 0 {
        spec[n / 2].im = 0.0;
    }
    let mut out = c2r.make_output_vec();
    c2r.process(spec, &mut out).expect("dimensioni FFT");
    let k = 1.0 / n as f64;
    out.iter_mut().for_each(|v| *v *= k);
    out
}

/// Convoluzione veloce (`convolve` di calmath.js): `out_len` campioni
/// (`None` = lunghezza piena `a.len() + b.len() - 1`).
pub fn convolve(a: &[f32], b: &[f32], out_len: Option<usize>) -> Vec<f32> {
    let n_out = out_len.unwrap_or((a.len() + b.len()).saturating_sub(1));
    let n = pow2((a.len() + b.len()) as f64);
    let a64: Vec<f64> = a.iter().map(|&v| v as f64).collect();
    let b64: Vec<f64> = b.iter().map(|&v| v as f64).collect();
    let fa = rfft(&a64, n);
    let fb = rfft(&b64, n);
    let mut p: Vec<Complex64> = fa.iter().zip(&fb).map(|(x, y)| x * y).collect();
    let y = irfft(&mut p, n);
    y.iter().take(n_out.min(n)).map(|&v| v as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pow2_come_js() {
        assert_eq!(pow2(0.0), 1);
        assert_eq!(pow2(1.0), 1);
        assert_eq!(pow2(3.0), 4);
        assert_eq!(pow2(24000.0), 32768);
        assert_eq!(pow2(22050.5), 32768);
        assert_eq!(pow2(32768.0), 32768);
    }

    #[test]
    fn andata_e_ritorno() {
        let x: Vec<f64> = (0..100).map(|i| ((i * 7919) % 97) as f64 / 97.0 - 0.5).collect();
        let mut s = rfft(&x, 128);
        let y = irfft(&mut s, 128);
        for i in 0..128 {
            let e = if i < 100 { x[i] } else { 0.0 };
            assert!((y[i] - e).abs() < 1e-12);
        }
    }

    #[test]
    fn convoluzione_diretta() {
        let a = [1.0f32, 2.0, 3.0];
        let b = [0.0f32, 1.0, 0.5];
        let y = convolve(&a, &b, None);
        let e = [0.0, 1.0, 2.5, 4.0, 1.5];
        assert_eq!(y.len(), 5);
        for (u, v) in y.iter().zip(e) {
            assert!((u - v).abs() < 1e-6);
        }
    }
}
