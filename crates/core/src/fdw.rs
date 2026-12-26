//! Finestra che si accorcia salendo in frequenza (FDW, `fdwTime` e `fdwDelta` di calmath.js).
//!
//! 300 ms fino a 200 Hz (si vedono i modi della stanza), poi sempre meno fino a 8 cicli da
//! 3 kHz in su (minimo 2 ms): in alto conta il suono diretto della cassa, non le riflessioni
//! tardive. Il risultato è una differenza da sommare alla risposta a finestra lunga:
//! l'equilibrio generale (media su un'ottava) resta quello della risposta in stanza, così le
//! curve obiettivo valgono ancora; cambiano solo i dettagli (picchi e buchi).

use crate::fft::{pow2, rfft};
use crate::grid::grid;
use crate::response::on_grid;
use crate::smooth::smooth;
use crate::{peak_index, round_usize};
use std::f64::consts::PI;

/// Lunghezze delle finestre calcolate (ms); quelle intermedie si interpolano.
pub const FDW_T: [f64; 9] = [300.0, 160.0, 80.0, 40.0, 20.0, 10.0, 5.0, 3.0, 2.0];

/// Lunghezza della finestra (ms) alla frequenza `f`: 300 ms fino a 200 Hz, poi da 60 a 8
/// cicli (in modo logaritmico) fino a 3 kHz, 8 cicli sopra; fra 2 e 300 ms.
pub fn fdw_time(f: f64) -> f64 {
    if f <= 200.0 {
        return 300.0;
    }
    let cyc = if f >= 3000.0 {
        8.0
    } else {
        (60f64.ln() + (8f64.ln() - 60f64.ln()) * (f / 200.0).log2() / (3000f64 / 200.0).log2()).exp()
    };
    (cyc / f * 1000.0).clamp(2.0, 300.0)
}

/// Moduli (dB sulla griglia) della risposta con le finestre di [`FDW_T`], tutte dal picco − 1 ms.
fn windowed(ir: &[f32], fs: f64) -> Vec<Vec<f64>> {
    let (k, _) = peak_index(ir, 0, ir.len());
    let st = k.saturating_sub(round_usize(fs * 0.001));
    let fin = round_usize(fs * 0.0005);
    let n = pow2((round_usize(fs * 0.3) as f64).max(fs / 2.0));
    FDW_T
        .iter()
        .map(|&t| {
            let l = (ir.len() - st).min(round_usize(fs * t / 1000.0));
            let fo = round_usize(l as f64 * 0.5).max(1);
            let tail = l as i64 - fo as i64;
            let x: Vec<f64> = (0..l)
                .map(|i| {
                    let mut w = 1.0;
                    if i < fin {
                        w = 0.5 - 0.5 * (PI * i as f64 / fin as f64).cos();
                    }
                    if i as i64 > tail {
                        w *= 0.5 + 0.5 * (PI * (i as i64 - tail) as f64 / fo as f64).cos();
                    }
                    ir[st + i] as f64 * w
                })
                .collect();
            let (re, im) = on_grid(&rfft(&x, n), n, fs);
            re.iter()
                .zip(&im)
                .map(|(a, b)| 10.0 * (a * a + b * b + 1e-24).log10())
                .collect()
        })
        .collect()
}

/// Modulo con la finestra `time(f)` (ms) a ogni frequenza, interpolando fra le finestre calcolate.
fn pick(mags: &[Vec<f64>], time: impl Fn(f64) -> f64) -> Vec<f64> {
    let last = FDW_T.len() - 1;
    grid()
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let t = time(f);
            let mut j = 0;
            while j < last && FDW_T[j + 1] >= t {
                j += 1;
            }
            if j >= last || FDW_T[j] == t {
                return mags[j][i];
            }
            let u = (FDW_T[j] / t).ln() / (FDW_T[j] / FDW_T[j + 1]).ln();
            mags[j][i] * (1.0 - u) + mags[j + 1][i] * u
        })
        .collect()
}

/// Differenza (dB, sulla griglia) fra la risposta con finestra variabile e quella con
/// finestra di 300 ms, tolto a entrambe l'andamento smussato a un'ottava. Zero fino a 200 Hz.
/// `ir` è la risposta all'impulso completa (le finestre partono 1 ms prima del picco).
pub fn fdw_delta(ir: &[f32], fs: f64) -> Vec<f64> {
    let mags = windowed(ir, fs);
    let fd = pick(&mags, fdw_time);
    let lg = &mags[0];
    let (fd_s, lg_s) = (smooth(&fd, 1.0), smooth(lg, 1.0));
    grid()
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            if f <= 200.0 {
                0.0
            } else {
                (fd[i] - fd_s[i]) - (lg[i] - lg_s[i])
            }
        })
        .collect()
}

/// Cicli della finestra del "suono diretto" (ACT): 8 come la FDW di RoomCurve sopra i 3 kHz, ma a
/// tutte le frequenze. A 1 kHz 8 ms, a 500 Hz 16 ms: dentro c'è il suono diretto con le primissime
/// riflessioni (scrivania, console), fuori quelle delle pareti e la coda della stanza.
pub const DIRECT_CYCLES: f64 = 8.0;

/// Lunghezza (ms) della finestra del suono diretto: [`DIRECT_CYCLES`] cicli, fra 2 e 300 ms.
pub fn direct_time(f: f64) -> f64 {
    (DIRECT_CYCLES / f * 1000.0).clamp(2.0, 300.0)
}

/// Suono diretto e risposta in stanza (300 ms) dalla stessa risposta all'impulso (dB sulla
/// griglia). La differenza fra le due non dipende dalla calibrazione del microfono né dal livello.
pub struct DirectRoom {
    pub direct: Vec<f64>,
    pub room: Vec<f64>,
}

pub fn direct_and_room(ir: &[f32], fs: f64) -> DirectRoom {
    let mut mags = windowed(ir, fs);
    let direct = pick(&mags, direct_time);
    DirectRoom {
        direct,
        room: mags.swap_remove(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempi() {
        assert_eq!(fdw_time(100.0), 300.0);
        assert_eq!(fdw_time(200.0), 300.0);
        // a 200 Hz in su: 60 cicli = 300 ms; a 3 kHz: 8 cicli = 2,67 ms
        assert!((fdw_time(200.0001) - 300.0).abs() < 1e-3);
        assert!((fdw_time(3000.0) - 8.0 / 3.0).abs() < 1e-12);
        // a metà strada in ottave fra 200 Hz e 3 kHz: sqrt(60·8) cicli
        let fm = 200.0 * 15f64.sqrt();
        assert!((fdw_time(fm) - 480f64.sqrt() / fm * 1000.0).abs() < 1e-9);
        assert_eq!(fdw_time(10000.0), 2.0); // non meno di 2 ms
        let f: Vec<f64> = (0..50).map(|i| 200.0 * 15f64.powf(i as f64 / 49.0)).collect();
        assert!(f.windows(2).all(|w| fdw_time(w[1]) <= fdw_time(w[0])));
    }

    #[test]
    fn impulso_senza_riflessioni_non_cambia() {
        // un impulso solo ha la stessa risposta con qualsiasi finestra: differenza nulla
        let fs = 48000.0;
        let mut ir = vec![0f32; 24000];
        ir[2000] = 1.0;
        let d = fdw_delta(&ir, fs);
        assert!(
            d.iter().all(|v| v.abs() < 1e-6),
            "massimo {}",
            d.iter().fold(0f64, |a, v| a.max(v.abs()))
        );
    }

    #[test]
    fn riflessione_tardiva_tolta_in_alto() {
        // diretto + riflessione dopo 5 ms: a finestra lunga pettine di ±6 dB; sopra i 3 kHz
        // (finestra 2-3 ms) la riflessione è fuori e la differenza annulla il pettine
        let fs = 48000.0;
        let mut ir = vec![0f32; 24000];
        ir[2000] = 1.0;
        ir[2240] = 0.5;
        let lg = crate::response(&ir, fs, 1900, 300.0).mag;
        let d = fdw_delta(&ir, fs);
        let g = grid();
        let (mut before, mut after) = (0f64, 0f64);
        for i in 0..g.len() {
            if g[i] > 4000.0 && g[i] < 16000.0 {
                before = before.max(lg[i]);
                after = after.max((lg[i] + d[i]).abs());
            }
        }
        // il pettine va da +3,5 a -6 dB; dopo la correzione resta entro circa 1 dB dalla media
        assert!(before > 3.0, "pettine {before}");
        assert!(after < 1.5, "dopo {after}");
    }

    #[test]
    fn suono_diretto_senza_la_riflessione() {
        // diretto + riflessione dopo 12 ms: in stanza pettine anche a 1-2 kHz, nel diretto
        // (8 cicli = 8 ms a 1 kHz, meno sopra) la riflessione è fuori dalla finestra
        let fs = 48000.0;
        let mut ir = vec![0f32; 24000];
        ir[2000] = 1.0;
        ir[2000 + 576] = 0.5;
        let d = direct_and_room(&ir, fs);
        let g = grid();
        let (mut room, mut direct) = (0f64, 0f64);
        for (i, f) in g.iter().enumerate() {
            if *f > 1200.0 && *f < 16000.0 {
                room = room.max(d.room[i].abs());
                direct = direct.max(d.direct[i].abs());
            }
        }
        assert!(room > 3.0, "stanza {room}");
        assert!(direct < 0.5, "diretto {direct}");
    }
}
