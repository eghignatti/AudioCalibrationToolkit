//! Analisi della risposta all'impulso: picco, inizio, rapporto segnale/rumore.

use crate::round_usize;

/// Indice e valore assoluto del campione più grande in `from..to` (`peakIndex`).
/// Se sono tutti zero restituisce `(from, 0)`.
pub fn peak_index(ir: &[f32], from: usize, to: usize) -> (usize, f64) {
    let mut m = 0.0;
    let mut k = from;
    for (i, v) in ir.iter().enumerate().take(to.min(ir.len())).skip(from) {
        let a = v.abs() as f64;
        if a > m {
            m = a;
            k = i;
        }
    }
    (k, m)
}

/// Inizio del suono diretto (`onset`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onset {
    /// Primo campione, al massimo 10 ms prima del picco, che supera il 20% del picco.
    pub onset: usize,
    /// Indice del picco.
    pub peak: usize,
    /// Valore assoluto del picco.
    pub amp: f64,
}

/// Inizio del suono diretto: risale dal picco fino a 10 ms indietro e prende il primo
/// campione che supera il 20% del picco.
pub fn onset(ir: &[f32], fs: f64) -> Onset {
    let (k, m) = peak_index(ir, 0, ir.len());
    let lim = k.saturating_sub(round_usize(fs * 0.01));
    let mut o = k;
    for i in (lim..=k).rev() {
        if (ir[i].abs() as f64) > m * 0.2 {
            o = i;
        }
    }
    Onset {
        onset: o,
        peak: k,
        amp: m,
    }
}

/// Rapporto segnale/rumore in dB come in RoomCurve (calui.js): picco contro il valore
/// efficace della coda da 600 a 900 ms dopo il picco.
pub fn snr_db(ir: &[f32], o: &Onset, fs: f64) -> f64 {
    let len = ir.len();
    if len == 0 {
        return f64::NEG_INFINITY;
    }
    let a = (len - 1).min(o.peak + round_usize(fs * 0.6));
    let b = len.min(o.peak + round_usize(fs * 0.9));
    let (mut n, mut cnt) = (0.0, 0usize);
    for &v in ir.iter().take(b).skip(a) {
        n += v as f64 * v as f64;
        cnt += 1;
    }
    20.0 * (o.amp / (n / cnt.max(1) as f64 + 1e-30).sqrt()).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picco_e_inizio() {
        let fs = 48000.0;
        let mut ir = vec![0f32; 1000];
        ir[500] = -1.0;
        ir[495] = 0.3; // sopra il 20%: è l'inizio
        ir[480] = 0.1; // sotto
        let o = onset(&ir, fs);
        assert_eq!(
            o,
            Onset {
                onset: 495,
                peak: 500,
                amp: 1.0
            }
        );
        assert_eq!(peak_index(&ir, 0, 499), (495, 0.30000001192092896));
    }

    #[test]
    fn inizio_non_oltre_10_ms() {
        let fs = 1000.0; // 10 ms = 10 campioni
        let mut ir = vec![0f32; 100];
        ir[50] = 1.0;
        ir[38] = 0.5; // 12 campioni prima: fuori
        ir[41] = 0.5; // 9 prima: dentro
        assert_eq!(onset(&ir, fs).onset, 41);
    }

    #[test]
    fn snr() {
        let fs = 1000.0;
        let mut ir = vec![0.001f32; 2000];
        ir[100] = 1.0;
        let o = onset(&ir, fs);
        assert!((snr_db(&ir, &o, fs) - 60.0).abs() < 1e-3);
    }
}
