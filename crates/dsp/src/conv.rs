//! Convoluzione con una risposta all'impulso lunga (FIR), a partizioni uniformi.
//!
//! Metodo "uniformly partitioned overlap-save" (UPOLS) con linea di ritardo nel dominio della
//! frequenza: la risposta si divide in P parti di B campioni, ognuna trasformata con FFT di
//! 2B; a ogni blocco di B campioni d'ingresso si fa una FFT, P prodotti complessi sommati e una
//! FFT inversa (F. Wefers, *Partitioned convolution algorithms for real-time auralization*,
//! Logos 2015; F. Wefers, M. Vorländer, DAFx 2011; schema usato anche da CamillaDSP e
//! BruteFIR). Tutto in `f64`. Latenza: B campioni (l'ingresso si raccoglie a blocchi interi,
//! così il chiamante può usare blocchi di qualsiasi lunghezza). Il risultato è la convoluzione
//! esatta a meno degli arrotondamenti (≈ 1e-15 del segnale).

use realfft::num_complex::Complex64;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

pub struct Convolver {
    b: usize,
    fwd: Arc<dyn RealToComplex<f64>>,
    inv: Arc<dyn ComplexToReal<f64>>,
    /// Spettri delle parti della risposta (già scalati per l'FFT inversa).
    h: Vec<Vec<Complex64>>,
    /// Spettri degli ultimi P blocchi d'ingresso (anello).
    fdl: Vec<Vec<Complex64>>,
    head: usize,
    /// Ultimi 2B campioni d'ingresso.
    frame: Vec<f64>,
    acc: Vec<Complex64>,
    time: Vec<f64>,
    scratch_f: Vec<Complex64>,
    scratch_i: Vec<Complex64>,
    inbuf: Vec<f64>,
    outbuf: Vec<f64>,
    pos: usize,
    len: usize,
}

impl Convolver {
    /// `ir`: risposta all'impulso; `block`: lunghezza delle partizioni (latenza), potenza di 2.
    pub fn new(ir: &[f32], block: usize) -> Self {
        let b = block.max(16).next_power_of_two();
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(2 * b);
        let inv = planner.plan_fft_inverse(2 * b);
        let p = ir.len().div_ceil(b).max(1);
        let mut scratch_f = fwd.make_scratch_vec();
        let scale = 1.0 / (2 * b) as f64;
        let mut tmp = vec![0.0; 2 * b];
        let h = (0..p)
            .map(|k| {
                tmp.iter_mut().for_each(|v| *v = 0.0);
                for (i, v) in ir.iter().skip(k * b).take(b).enumerate() {
                    tmp[i] = *v as f64 * scale;
                }
                let mut spec = fwd.make_output_vec();
                fwd.process_with_scratch(&mut tmp, &mut spec, &mut scratch_f).unwrap();
                spec
            })
            .collect();
        let scratch_i = inv.make_scratch_vec();
        Convolver {
            b,
            fdl: vec![vec![Complex64::new(0.0, 0.0); b + 1]; p],
            head: 0,
            frame: vec![0.0; 2 * b],
            acc: vec![Complex64::new(0.0, 0.0); b + 1],
            time: vec![0.0; 2 * b],
            scratch_f,
            scratch_i,
            inbuf: vec![0.0; b],
            outbuf: vec![0.0; b],
            pos: 0,
            len: ir.len(),
            h,
            fwd,
            inv,
        }
    }

    /// Latenza (campioni).
    pub fn latency(&self) -> usize {
        self.b
    }

    pub fn process(&mut self, buf: &mut [f64]) {
        for v in buf.iter_mut() {
            self.inbuf[self.pos] = *v;
            *v = self.outbuf[self.pos];
            self.pos += 1;
            if self.pos == self.b {
                self.pos = 0;
                self.block();
            }
        }
    }

    fn block(&mut self) {
        let b = self.b;
        // finestra degli ultimi 2B campioni
        self.frame.copy_within(b.., 0);
        self.frame[b..].copy_from_slice(&self.inbuf);
        self.time.copy_from_slice(&self.frame);
        let p = self.h.len();
        self.head = (self.head + p - 1) % p;
        self.fwd
            .process_with_scratch(&mut self.time, &mut self.fdl[self.head], &mut self.scratch_f)
            .unwrap();
        self.acc.iter_mut().for_each(|c| *c = Complex64::new(0.0, 0.0));
        for (k, hk) in self.h.iter().enumerate() {
            let x = &self.fdl[(self.head + k) % p];
            for ((a, h), x) in self.acc.iter_mut().zip(hk).zip(x) {
                *a += h * x;
            }
        }
        // FFT inversa reale: parte immaginaria di DC e Nyquist nulla
        self.acc[0].im = 0.0;
        self.acc[b].im = 0.0;
        self.inv
            .process_with_scratch(&mut self.acc, &mut self.time, &mut self.scratch_i)
            .unwrap();
        // overlap-save: valida la seconda metà
        self.outbuf.copy_from_slice(&self.time[b..]);
    }

    pub fn reset(&mut self) {
        self.fdl
            .iter_mut()
            .for_each(|s| s.iter_mut().for_each(|c| *c = Complex64::new(0.0, 0.0)));
        self.frame.iter_mut().for_each(|v| *v = 0.0);
        self.inbuf.iter_mut().for_each(|v| *v = 0.0);
        self.outbuf.iter_mut().for_each(|v| *v = 0.0);
        self.pos = 0;
    }

    /// Campioni perché sia a regime (latenza più lunghezza della risposta).
    pub fn settle(&self) -> usize {
        self.b + self.len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uguale_alla_convoluzione_diretta() {
        let ir: Vec<f32> = (0..3000)
            .map(|i| (i as f32 * 0.013).sin() * (-(i as f32) / 700.0).exp())
            .collect();
        let x: Vec<f64> = (0..20000).map(|i| ((i * 7919) % 1000) as f64 / 500.0 - 1.0).collect();
        let mut direct = vec![0.0; x.len()];
        for (n, d) in direct.iter_mut().enumerate() {
            for (k, h) in ir.iter().enumerate().take(n + 1) {
                *d += *h as f64 * x[n - k];
            }
        }
        for block in [64, 256, 1024] {
            let mut c = Convolver::new(&ir, block);
            let mut y = x.clone();
            // blocchi del chiamante di lunghezze irregolari
            let mut i = 0;
            let mut step = 1;
            while i < y.len() {
                let e = (i + step).min(y.len());
                c.process(&mut y[i..e]);
                i = e;
                step = step * 3 % 1031 + 1;
            }
            let l = c.latency();
            let err = (0..x.len() - l)
                .map(|n| (y[n + l] - direct[n]).abs())
                .fold(0.0, f64::max);
            assert!(err < 1e-12, "blocco {block}: {err}");
        }
    }

    #[test]
    fn impulso_unitario() {
        let mut c = Convolver::new(&[1.0], 128);
        let mut y: Vec<f64> = (0..1000).map(|i| i as f64).collect();
        c.process(&mut y);
        for (n, v) in y.iter().enumerate().skip(128) {
            assert!((v - (n - 128) as f64).abs() < 1e-9);
        }
    }
}
