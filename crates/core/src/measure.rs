//! Misura con lo sweep: piano dei tempi e analisi della registrazione.
//!
//! Come la misura di un punto in RoomCurve (calui.js, misura di un punto e `chData`): un solo
//! sweep per canale, uno dopo l'altro, registrati in un'unica registrazione con lo stesso
//! riferimento di tempo. Così le risposte dei canali di un punto si possono confrontare anche in
//! fase (allineamento del sub, incroci) e gli arrivi danno i ritardi.
//!
//! Qui niente audio: chi suona e registra (l'engine) usa [`Plan`] per sapere quando parte ogni
//! sweep e passa la registrazione ad [`analyze`]. Riproduzione e registrazione devono partire
//! dallo stesso campione (l'engine lo garantisce facendo entrambe nello stesso ciclo di PipeWire):
//! il campione 0 della registrazione è il campione 0 della riproduzione.

use crate::cal::{MicCal, cal_db};
use crate::compute::ChannelMeas;
use crate::fft::{irfft, pow2, rfft};
use crate::grid::grid;
use crate::ir::{Onset, onset, snr_db};
use crate::response::{response, response_n};
use crate::round_usize;
use crate::smooth::smooth;
use crate::sweep::{F1, F2, deconvolve, deconvolve_act, make_sweep};
use std::f64::consts::PI;

/// Durata dello sweep (s), come RoomCurve (`SWEEP_T`).
pub const SWEEP_T: f64 = 3.0;
/// Silenzio dopo ogni sweep (s): coda della stanza e del sistema (`GAP`).
pub const GAP: f64 = 1.6;
/// Registrazione presa prima dell'inizio di ogni sweep (s) (`PRE`).
pub const PRE: f64 = 0.1;
/// Lunghezza della risposta all'impulso salvata (ms) (`IR_MS`).
pub const IR_MS: f64 = 400.0;
/// Finestra della risposta in frequenza (ms), come `response` di RoomCurve.
pub const WINDOW_MS: f64 = 300.0;
/// Silenzio prima del primo sweep (s): lascia assestare i collegamenti e dà il rumore di fondo.
pub const LEAD: f64 = 0.5;
/// Silenzio dopo l'ultimo silenzio di coda (s), come RoomCurve (+0,3 s alla fine).
pub const TAIL: f64 = 0.3;
/// Sotto questo rapporto segnale/rumore (dB) la misura è da rifare (RoomCurve: 25).
pub const SNR_LOW: f64 = 25.0;
/// Campione considerato saturato (RoomCurve: 0,98) e quanti ne servono per avvisare (10).
pub const CLIP: f32 = 0.98;
const CLIP_COUNT: usize = 10;
/// Arrivo più tardo credibile dall'inizio dello sweep (s): latenza della scheda più distanza.
/// Oltre (o prima dell'inizio) il picco è rumore, non la cassa.
pub const MAX_ARRIVAL: f64 = 1.0;

/// Finestra lunga nei bassi (metodo ACT): fra questi limiti (s, dall'inizio della finestra comune).
pub const LF_WIN_MIN: f64 = 0.5;
pub const LF_WIN_MAX: f64 = 2.0;
/// Sotto `LF_LO` (Hz) conta solo la finestra lunga, sopra `LF_HI` solo quella di 300 ms; in mezzo
/// si passa dall'una all'altra con una rampa a coseno (in ottave).
pub const LF_LO: f64 = 150.0;
pub const LF_HI: f64 = 300.0;

/// Metodo di analisi della registrazione.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    /// Come RoomCurve: deconvoluzione con gradino ai limiti dello sweep, finestra di 300 ms a
    /// tutte le frequenze, nessun rumore per frequenza. Per i confronti.
    RoomCurve,
    /// ACT: deconvoluzione con limite di banda a fase minima ([`deconvolve_act`]: niente errore
    /// di −0,2 dB fra 30 e 200 Hz); nei bassi finestra lunga fin dove il decadimento della stanza
    /// arriva vicino al rumore (i modi lunghi non sono troncati: un modo a 60 Hz con T60 di
    /// 0,65 s con 300 ms si legge 0,6 dB più basso); rumore di fondo per frequenza.
    #[default]
    Act,
    /// Non è uno sweep: rumore marrone col microfono in movimento ([`crate::noise`]). Nei file dei
    /// punti dice da dove viene la misura; [`analyze`] lo tratta come [`Method::Act`].
    Noise,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Method::RoomCurve => "roomcurve",
            Method::Act => "act",
            Method::Noise => "rumore",
        }
    }

    pub fn parse(s: &str) -> Option<Method> {
        match s {
            "roomcurve" => Some(Method::RoomCurve),
            "act" => Some(Method::Act),
            "rumore" => Some(Method::Noise),
            _ => None,
        }
    }
}

/// Tempi di una misura con `channels` sweep in fila.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub fs: f64,
    pub channels: usize,
    pub sweep_t: f64,
    pub gap: f64,
    pub lead: f64,
}

impl Plan {
    pub fn new(fs: f64, channels: usize) -> Plan {
        Plan {
            fs,
            channels,
            sweep_t: SWEEP_T,
            gap: GAP,
            lead: LEAD,
        }
    }

    /// Lo sweep (ampiezza di picco 1).
    pub fn sweep(&self) -> Vec<f32> {
        make_sweep(self.fs, self.sweep_t, F1, F2)
    }

    /// Campione in cui parte lo sweep del canale `i` (0..channels).
    pub fn start(&self, i: usize) -> usize {
        round_usize(self.fs * (self.lead + i as f64 * (self.sweep_t + self.gap)))
    }

    /// Lunghezza della riproduzione e della registrazione (campioni).
    pub fn len(&self) -> usize {
        self.start(self.channels) + round_usize(self.fs * TAIL)
    }

    pub fn is_empty(&self) -> bool {
        self.channels == 0
    }

    /// Durata (s).
    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.fs
    }
}

/// Un canale misurato, prima di passare a [`ChannelMeas`].
#[derive(Clone, Debug)]
pub struct Raw {
    /// Risposta all'impulso completa: il campione 0 è `PRE` secondi prima dell'inizio dello sweep.
    pub ir: Vec<f32>,
    pub onset: Onset,
    pub snr: f64,
    /// Arrivo del suono diretto dall'inizio dello sweep (s): comprende la latenza di uscita e di
    /// ingresso della scheda, uguale per tutti i canali.
    pub arrival: f64,
    /// C'è un suono diretto credibile (vedi [`MeasWarning::NoSignal`]).
    pub valid: bool,
    /// Finestra usata nei bassi (s; 300 ms con il metodo di RoomCurve).
    pub lf_window: f64,
}

/// Risultato della misura di un punto.
#[derive(Clone, Debug)]
pub struct PointMeas {
    /// Un elemento per sweep, nell'ordine del piano.
    pub channels: Vec<ChannelMeas>,
    pub raw: Vec<Raw>,
    /// Inizio della finestra comune nelle risposte all'impulso (campioni): 2 ms prima del primo
    /// arrivo fra i canali (`t0` di RoomCurve).
    pub t0: usize,
    /// Picco della registrazione (dBFS).
    pub peak_dbfs: f64,
    /// Valore efficace del rumore di fondo prima del primo sweep (dBFS).
    pub noise_dbfs: f64,
    pub warnings: Vec<MeasWarning>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MeasWarning {
    /// Più di 10 campioni sopra 0,98: abbassare il volume.
    Clipped { samples: usize },
    /// Rapporto segnale/rumore basso sullo sweep `index`.
    WeakSignal { index: usize, snr: f64 },
    /// Nessun suono diretto credibile sullo sweep `index` (cassa spenta o scollegata, microfono
    /// sbagliato): il picco della risposta cade fuori da 0…[`MAX_ARRIVAL`].
    NoSignal { index: usize },
}

fn dbfs(x: f64) -> f64 {
    20.0 * (x + 1e-30).log10()
}

/// Analizza la registrazione di un punto. `gains_db[i]` è il livello a cui è stato suonato lo
/// sweep `i` (dB, ≤ 0): si toglie, così le risposte sono quelle del sistema. `cal` è la
/// calibrazione del microfono (nessuna = 0 dB).
///
/// Come RoomCurve: per ogni sweep si prende la registrazione da `PRE` prima del suo inizio fino a
/// `sweep_t + gap` dopo, si deconvolve, si trovano inizio e rapporto segnale/rumore; la finestra
/// della risposta parte per tutti i canali dallo stesso campione `t0`, così la fase porta anche i
/// ritardi relativi. `re`/`im` sono moltiplicati per 1000 come in RoomCurve (che li salva con
/// tre decimali): la scala è la stessa per tutti i canali, `mag` resta in dB veri.
/// Con [`Method::Act`] cambiano deconvoluzione e finestra nei bassi, e c'è il rumore per
/// frequenza (vedi [`Method`]).
pub fn analyze(rec: &[f32], plan: &Plan, gains_db: &[f64], cal: Option<&MicCal>, method: Method) -> PointMeas {
    analyze_t0(rec, plan, gains_db, cal, method, None)
}

/// Come [`analyze`], con l'inizio della finestra comune al più a `t0_max` (campioni dall'inizio
/// della risposta all'impulso di ogni sweep). Serve quando l'inizio rilevato non è affidabile, come
/// per un sub da solo (suono senza fronte netto): si usa l'inizio di un'altra misura fatta nello
/// stesso punto con lo stesso piano, per esempio quella delle casse.
pub fn analyze_t0(
    rec: &[f32],
    plan: &Plan,
    gains_db: &[f64],
    cal: Option<&MicCal>,
    method: Method,
    t0_max: Option<usize>,
) -> PointMeas {
    let fs = plan.fs;
    let sweep = plan.sweep();
    let pre = round_usize(PRE * fs);
    let span = round_usize((plan.sweep_t + plan.gap) * fs);
    let mut warnings = Vec::new();
    let clipped = rec.iter().filter(|v| v.abs() > CLIP).count();
    if clipped > CLIP_COUNT {
        warnings.push(MeasWarning::Clipped { samples: clipped });
    }
    let peak = rec.iter().fold(0f32, |m, v| m.max(v.abs())) as f64;
    let first = plan.start(0).min(rec.len());
    let noise = (rec[..first].iter().map(|&v| v as f64 * v as f64).sum::<f64>() / first.max(1) as f64).sqrt();

    let mut raw: Vec<Raw> = (0..plan.channels)
        .map(|i| {
            let sf = plan.start(i);
            let a = sf.saturating_sub(pre).min(rec.len());
            let b = (sf + span).min(rec.len());
            let ir = match method {
                Method::RoomCurve => deconvolve(&rec[a..b], &sweep, fs, F1, F2),
                Method::Act | Method::Noise => deconvolve_act(&rec[a..b], &sweep, fs, F1, F2),
            };
            let o = onset(&ir, fs);
            let snr = snr_db(&ir, &o, fs);
            let arrival = (o.onset as f64 + a as f64 - sf as f64) / fs;
            // il segnale c'è se il picco cade dove può cadere una cassa (l'inizio, con segnale
            // debole, può finire nel rumore qualche ms prima)
            let peak_at = (o.peak as f64 + a as f64 - sf as f64) / fs;
            let valid = o.amp > 0.0 && (0.0..=MAX_ARRIVAL).contains(&peak_at);
            if !valid {
                warnings.push(MeasWarning::NoSignal { index: i });
            } else if snr < SNR_LOW {
                warnings.push(MeasWarning::WeakSignal { index: i, snr });
            }
            Raw {
                arrival,
                valid,
                ir,
                onset: o,
                snr,
                lf_window: WINDOW_MS / 1000.0,
            }
        })
        .collect();

    // un canale senza segnale non sposta la finestra comune (il suo "arrivo" è rumore: la finestra
    // degli altri partirebbe troppo presto e prenderebbe le oscillazioni prima dell'impulso)
    let first_onset = raw.iter().filter(|r| r.valid).map(|r| r.onset.onset).min().unwrap_or(0);
    let t0 = first_onset.saturating_sub(round_usize(fs * 0.002));
    let t0 = t0_max.map_or(t0, |m| t0.min(m));
    let cal_grid: Vec<f64> = grid().iter().map(|&f| cal_db(cal, f)).collect();
    let channels = raw
        .iter_mut()
        .enumerate()
        .map(|(i, r)| {
            let gk = gains_db.get(i).copied().unwrap_or(0.0);
            let (res, noise) = match method {
                Method::RoomCurve => (response(&r.ir, fs, t0, WINDOW_MS), Vec::new()),
                Method::Act | Method::Noise => {
                    let (res, noise, w) = act_response(&r.ir, plan, pre, t0, r.onset.peak);
                    r.lf_window = w;
                    (res, noise)
                }
            };
            let sc = 10f64.powf(-gk / 20.0) * 1e3;
            let a = r.onset.onset.saturating_sub(round_usize(fs * 0.02));
            let b = (a + round_usize(fs * IR_MS / 1000.0)).min(r.ir.len());
            let g = 10f64.powf(-gk / 20.0);
            ChannelMeas {
                mag: res.mag.iter().zip(&cal_grid).map(|(m, c)| m - gk - c).collect(),
                re: res.re.iter().map(|v| v * sc).collect(),
                im: res.im.iter().map(|v| v * sc).collect(),
                arrival: r.valid.then_some(r.arrival),
                snr: r.snr,
                ir: Some(r.ir[a..b].iter().map(|&v| (v as f64 * g) as f32).collect()),
                noise: noise.iter().zip(&cal_grid).map(|(m, c)| m - gk - c).collect(),
            }
        })
        .collect();
    PointMeas {
        channels,
        raw,
        t0,
        peak_dbfs: dbfs(peak),
        noise_dbfs: dbfs(noise),
        warnings,
    }
}

/// Peso della finestra lunga alla frequenza `f`: 1 fino a `LF_LO`, 0 da `LF_HI`.
fn lf_weight(f: f64) -> f64 {
    if f <= LF_LO {
        1.0
    } else if f >= LF_HI {
        0.0
    } else {
        0.5 + 0.5 * (PI * (f / LF_LO).log2() / (LF_HI / LF_LO).log2()).cos()
    }
}

/// Risposta (metodo ACT), rumore sulla griglia (dB, non scalato) e finestra usata nei bassi (s).
///
/// Zone di solo rumore nella risposta all'impulso di uno sweep (ritardi dall'inizio dello
/// sweep): ogni frequenza f è suonata all'istante L·ln(f/F1), e la registrazione finisce
/// `sweep_t + gap` dopo l'inizio. Fino a `gap` di ritardo tutte le frequenze sono registrate
/// interamente; sotto 300 Hz (suonati nel primo 1,2 s) fino a `sweep_t + gap − 1,2 s`. Le
/// armoniche di distorsione cadono a ritardi negativi. Quindi: rumore per gli alti fra 1,0 s e
/// `gap`, per i bassi fra 2,4 s e `sweep_t + gap − 1,25 s` (con il piano di RoomCurve 2,4–3,35 s).
fn act_response(
    ir: &[f32],
    plan: &Plan,
    pre: usize,
    t0: usize,
    peak: usize,
) -> (crate::response::Response, Vec<f64>, f64) {
    let fs = plan.fs;
    let at = |s: f64| (pre + round_usize(s.max(0.0) * fs)).min(ir.len());
    let hf_noise = (at(1.0), at(plan.gap - 0.05));
    let lf_end = at(plan.sweep_t + plan.gap - 1.25);
    let lf_noise = (at(2.4).min(lf_end), lf_end);
    let lf_noise = if lf_noise.1 - lf_noise.0 >= round_usize(0.2 * fs) {
        lf_noise
    } else {
        hf_noise
    };
    let max_w = (LF_WIN_MAX.min((lf_noise.0.saturating_sub(t0)) as f64 / fs - 0.05)).max(WINDOW_MS / 1000.0);
    let w = lf_window(ir, fs, t0, peak, lf_noise).min(max_w);
    let short = response(ir, fs, t0, WINDOW_MS);
    // finestra lunga: FFT 4 volte più lunga (i modi stretti cadono fra un bin e l'altro)
    let long = response_n(ir, fs, t0, w * 1000.0, 4 * round_usize(w * fs));
    let g = grid();
    let mut res = short.clone();
    for (k, &f) in g.iter().enumerate() {
        let a = lf_weight(f);
        res.re[k] = a * long.re[k] + (1.0 - a) * short.re[k];
        res.im[k] = a * long.im[k] + (1.0 - a) * short.im[k];
        res.mag[k] = 10.0 * (res.re[k] * res.re[k] + res.im[k] * res.im[k] + 1e-24).log10();
    }
    // rumore: stessa finestra (forma e lunghezza) applicata a una zona di solo rumore
    let noise_db = |(s, e): (usize, usize), win_s: f64| -> Option<Vec<f64>> {
        let len = (e.saturating_sub(s)) as f64 / fs;
        if len < 0.1 {
            return None;
        }
        let n = response(ir, fs, s, len * 1000.0);
        let scale = 10.0 * (win_s / len).log10();
        Some(smooth(&n.mag, 3.0).iter().map(|m| m + scale).collect())
    };
    let noise = match (noise_db(hf_noise, WINDOW_MS / 1000.0), noise_db(lf_noise, w)) {
        (Some(h), Some(l)) => g
            .iter()
            .enumerate()
            .map(|(k, &f)| {
                let a = lf_weight(f);
                10.0 * (a * 10f64.powf(l[k] / 10.0) + (1.0 - a) * 10f64.powf(h[k] / 10.0)).log10()
            })
            .collect(),
        (Some(h), None) => h,
        (None, Some(l)) => l,
        (None, None) => Vec::new(),
    };
    (res, noise, w)
}

/// Lunghezza della finestra nei bassi (s dall'inizio `t0`): l'energia sotto ~250 Hz (media su
/// 50 ms) dopo il picco scende a 10 dB sopra il rumore (misurato in `noise`) all'istante t; la
/// finestra è 1,25·t + 0,1 s, così la discesa della finestra (l'ultimo quarto) cade già dentro
/// il rumore. Fra `LF_WIN_MIN` e `LF_WIN_MAX`.
fn lf_window(ir: &[f32], fs: f64, t0: usize, peak: usize, noise: (usize, usize)) -> f64 {
    let n = pow2(ir.len() as f64);
    let x: Vec<f64> = ir.iter().map(|&v| v as f64).collect();
    let mut sp = rfft(&x, n);
    for (k, v) in sp.iter_mut().enumerate() {
        let f = k as f64 * fs / n as f64;
        let w = if f <= 200.0 {
            1.0
        } else if f >= 300.0 {
            0.0
        } else {
            0.5 + 0.5 * (PI * (f - 200.0) / 100.0).cos()
        };
        *v *= w;
    }
    let y = irfft(&mut sp, n);
    let e: Vec<f64> = y[..ir.len()].iter().map(|v| v * v).collect();
    let (ns, ne) = noise;
    if ne <= ns || peak >= ns {
        return LF_WIN_MIN;
    }
    let nl = e[ns..ne].iter().sum::<f64>() / (ne - ns) as f64;
    let m = round_usize(fs * 0.05).max(1);
    let mut sum: f64 = e[peak..(peak + m).min(e.len())].iter().sum();
    let mut cross = ns;
    for i in peak..ns.saturating_sub(m) {
        if sum / (m as f64) < 10.0 * nl {
            cross = i;
            break;
        }
        sum += e[i + m] - e[i];
    }
    let t = cross.saturating_sub(t0) as f64 / fs;
    (1.25 * t + 0.1).clamp(LF_WIN_MIN, LF_WIN_MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fft::convolve;
    use crate::filters::{Filter, Kind, peq_response};

    /// Registrazione finta: per ogni canale la sua "stanza" (IR) applicata allo sweep suonato a
    /// `gains_db`, più una latenza comune e un po' di rumore.
    pub(super) fn simulate(plan: &Plan, rooms: &[Vec<f32>], gains_db: &[f64], latency: usize, noise: f32) -> Vec<f32> {
        let sw = plan.sweep();
        let mut rec = vec![0f32; plan.len()];
        for (i, room) in rooms.iter().enumerate() {
            let g = 10f32.powf(gains_db[i] as f32 / 20.0);
            let y = convolve(&sw, room, None);
            let s = plan.start(i) + latency;
            for (j, v) in y.iter().enumerate() {
                if let Some(r) = rec.get_mut(s + j) {
                    *r += v * g;
                }
            }
        }
        // rumore pseudo-casuale riproducibile
        let mut st = 12345u32;
        for v in rec.iter_mut() {
            st = st.wrapping_mul(1664525).wrapping_add(1013904223);
            *v += noise * ((st >> 8) as f32 / (1u32 << 24) as f32 - 0.5);
        }
        rec
    }

    /// IR di una serie di biquad (stato TDF-II), lunga `n`, con ritardo `d` e guadagno `g`.
    fn room(filters: &[Filter], fs: f64, d: usize, g: f64, n: usize) -> Vec<f32> {
        let mut x = vec![0f64; n];
        if d < n {
            x[d] = g;
        }
        for f in filters {
            let c = f.biquad(fs);
            let (mut s1, mut s2) = (0.0, 0.0);
            for v in x.iter_mut() {
                let y = c.b0 * *v + s1;
                s1 = c.b1 * *v - c.a1 * y + s2;
                s2 = c.b2 * *v - c.a2 * y;
                *v = y;
            }
        }
        x.iter().map(|&v| v as f32).collect()
    }

    #[test]
    fn piano_dei_tempi() {
        let p = Plan::new(48000.0, 2);
        assert_eq!(p.start(0), 24000);
        assert_eq!(p.start(1), 24000 + 220800);
        assert_eq!(p.len(), 24000 + 2 * 220800 + 14400);
        assert!((p.duration() - 9.999).abs() < 0.01);
    }

    #[test]
    fn misura_sintetica_di_due_casse() {
        let fs = 48000.0;
        let plan = Plan::new(fs, 2);
        let hp = Filter {
            kind: Kind::HighPass,
            ..Filter::peak(45.0, crate::Q_BUTTERWORTH, 0.0)
        };
        let fl = vec![Filter::peak(120.0, 4.0, -6.0), hp];
        let fr = vec![Filter::peak(2000.0, 1.0, 5.0)];
        // FR arriva 1,5 ms dopo FL; la latenza della scheda è di 600 campioni
        let rooms = [room(&fl, fs, 100, 0.5, 9600), room(&fr, fs, 172, 0.5, 9600)];
        let gains = [-12.0, -20.0];
        let rec = simulate(&plan, &rooms, &gains, 600, 1e-5);
        let g = grid();
        for method in [Method::RoomCurve, Method::Act] {
            let m = analyze(&rec, &plan, &gains, None, method);
            assert!(m.warnings.is_empty(), "{:?}", m.warnings);
            assert!(m.channels.iter().all(|c| c.snr > 60.0));
            // arrivi: latenza + ritardo della stanza (il passa-alto sposta di poco l'inizio)
            let a = [m.channels[0].arrival.unwrap(), m.channels[1].arrival.unwrap()];
            assert!((a[0] * fs - 700.0).abs() <= 2.0, "{}", a[0] * fs);
            assert!((a[1] * fs - 772.0).abs() <= 1.0, "{}", a[1] * fs);
            // risposta = filtri + guadagno della stanza (−6 dB), tolto il livello dello sweep
            for (k, f) in [&fl, &fr].iter().enumerate() {
                let want = peq_response(f, g, fs);
                let (mut low, mut high): (f64, f64) = (0.0, 0.0);
                for (j, &hz) in g.iter().enumerate() {
                    let d = (m.channels[k].mag[j] - (want[j] + 20.0 * 0.5f64.log10())).abs();
                    if (25.0..300.0).contains(&hz) {
                        low = low.max(d);
                    } else if (300.0..18000.0).contains(&hz) {
                        high = high.max(d);
                    }
                }
                // sotto 300 Hz il metodo di RoomCurve (finestra di 300 ms, deconvoluzione con
                // gradino a 18 Hz) toglie fino a qualche decimo di dB; quello di ACT no
                let lim = if method == Method::Act { 0.03 } else { 0.5 };
                assert!(
                    low < lim && high < 0.1,
                    "{method:?}, canale {k}: scarto {low} dB sotto 300 Hz, {high} sopra"
                );
                if method == Method::Act {
                    // rumore per frequenza: bianco a −100 dBFS, sweep a −12/−20: S/R ben sopra 40 dB
                    let c = &m.channels[k];
                    assert_eq!(c.noise.len(), g.len());
                    let worst = g
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| (30.0..16000.0).contains(*f))
                        .map(|(j, _)| c.mag[j] - c.noise[j])
                        .fold(f64::INFINITY, f64::min);
                    assert!(worst > 40.0, "S/R per frequenza {worst} dB");
                    assert!((LF_WIN_MIN..=LF_WIN_MAX).contains(&m.raw[k].lf_window));
                } else {
                    assert!(m.channels[k].noise.is_empty());
                }
            }
        }
        let m = analyze(&rec, &plan, &gains, None, Method::RoomCurve);
        // IR salvata: 400 ms da 20 ms prima dell'inizio, alla scala del sistema
        let ir = m.channels[0].ir.as_ref().unwrap();
        assert_eq!(ir.len(), 19200);
        let pk = ir.iter().fold(0f32, |x, v| x.max(v.abs()));
        let pk0 = m.raw[0].onset.amp as f32 * 10f32.powf(12.0 / 20.0);
        assert!((pk / pk0 - 1.0).abs() < 1e-6);
        // fase: FR è in ritardo di 72 campioni rispetto a FL alla stessa finestra
        let j = g.iter().position(|&f| f >= 1000.0).unwrap();
        let ph = |c: &ChannelMeas| c.im[j].atan2(c.re[j]);
        let want = -2.0 * std::f64::consts::PI * g[j] * 72.0 / fs;
        let hfr = fr[0].biquad(fs).h(g[j], fs);
        let hfl: crate::fft::Complex64 = fl.iter().map(|f| f.biquad(fs).h(g[j], fs)).product();
        let d = (ph(&m.channels[1]) - ph(&m.channels[0]) - want - hfr.arg() + hfl.arg())
            .rem_euclid(2.0 * std::f64::consts::PI);
        let d = if d > std::f64::consts::PI {
            d - 2.0 * std::f64::consts::PI
        } else {
            d
        };
        assert!(d.abs() < 0.02, "fase relativa sbagliata di {d} rad");
    }

    #[test]
    fn canale_muto_non_sposta_la_finestra() {
        let fs = 48000.0;
        let plan = Plan::new(fs, 2);
        let f = [Filter::peak(1000.0, 2.0, 6.0)];
        let rooms = [room(&f, fs, 100, 0.5, 4800), vec![0f32; 10]];
        let rec = simulate(&plan, &rooms, &[-20.0, -20.0], 500, 0.0);
        let m = analyze(&rec, &plan, &[-20.0, -20.0], None, Method::Act);
        assert_eq!(m.warnings, vec![MeasWarning::NoSignal { index: 1 }]);
        assert!(m.channels[1].arrival.is_none() && m.channels[0].arrival.is_some());
        assert_eq!(m.t0, m.raw[0].onset.onset - 96);
        let g = grid();
        let want = peq_response(&f, g, fs);
        let worst = g
            .iter()
            .enumerate()
            .filter(|(_, hz)| (300.0..18000.0).contains(*hz))
            .map(|(j, _)| (m.channels[0].mag[j] - want[j] - 20.0 * 0.5f64.log10()).abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.1, "{worst}");
    }

    #[test]
    fn saturazione_e_segnale_debole() {
        let fs = 48000.0;
        let plan = Plan::new(fs, 1);
        let r = room(&[], fs, 50, 1.0, 1000);
        let rec = simulate(&plan, std::slice::from_ref(&r), &[0.0], 300, 0.0)
            .iter()
            .map(|v| (v * 1.5).clamp(-1.0, 1.0))
            .collect::<Vec<_>>();
        let m = analyze(&rec, &plan, &[0.0], None, Method::Act);
        assert!(matches!(m.warnings[0], MeasWarning::Clipped { .. }));
        let rec = simulate(&plan, &[r], &[-95.0], 300, 0.05);
        let m = analyze(&rec, &plan, &[-95.0], None, Method::Act);
        // senza segnale il picco cade nel rumore: il rapporto di RoomCurve qui dà circa 32 dB,
        // lo scarta il controllo sull'arrivo
        assert!(
            m.warnings.contains(&MeasWarning::NoSignal { index: 0 }),
            "{:?}",
            m.warnings
        );
        let rec = simulate(&plan, &[room(&[], fs, 50, 1.0, 1000)], &[-50.0], 300, 0.05);
        let m = analyze(&rec, &plan, &[-50.0], None, Method::Act);
        assert!(
            m.warnings
                .iter()
                .any(|w| matches!(w, MeasWarning::WeakSignal { index: 0, .. })),
            "{:?}",
            m.warnings
        );
        assert!(m.noise_dbfs > -40.0 && m.noise_dbfs < -30.0, "{}", m.noise_dbfs);
    }
}

/// Un punto misurato, come si salva su file (`punto.json`): quello che serve a `compute` più
/// le informazioni sulla misura. Formato JSON di ACT, versione 1:
///
/// ```text
/// { "act": "punto", "versione": 1, "fs": 48000, "uscita": "casse", "ingresso": "microfono",
///   "livello_db": -20, "ora": 1766080000, "t0": 4700, "picco_dbfs": -22.5, "rumore_dbfs": -62,
///   "salti": 0, "canali": [ { "nome": "FL", "mag": [...], "re": [...], "im": [...],
///   "arrivo": 0.0329 | null, "snr": 70.1, "ir": "<float32 little endian in base64>" }, … ] }
/// ```
/// `mag`, `re`, `im` sono sulla griglia di [`grid`] (479 punti).
#[derive(Clone, Debug, PartialEq)]
pub struct PointFile {
    pub fs: f64,
    pub out: String,
    pub input: String,
    pub level_db: f64,
    /// Secondi dal 1970 (UTC).
    pub time: u64,
    pub t0: usize,
    pub peak_dbfs: f64,
    pub noise_dbfs: f64,
    /// Cicli persi durante la misura.
    pub glitches: u32,
    /// Nome del canale (posizione PipeWire, es. FL) e misura.
    pub channels: Vec<(String, ChannelMeas)>,
    /// Volume del nodo di uscita durante la misura, per canale (dB, 0 = 100 %); vuoto se non
    /// letto (nodo senza volume o file di una versione precedente).
    pub volume_db: Vec<(String, f64)>,
    /// Uscita silenziata durante la misura (`None` se non letto).
    pub mute: Option<bool>,
    /// Metodo di analisi (i file senza sono di RoomCurve, l'unico prima).
    pub method: Method,
}

impl PointFile {
    pub fn to_json(&self) -> String {
        use serde_json::{Value, json};
        let num = |x: f64| if x.is_finite() { json!(x) } else { Value::Null };
        let chans: Vec<Value> = self
            .channels
            .iter()
            .map(|(name, c)| {
                json!({
                    "nome": name,
                    "mag": c.mag,
                    "re": c.re,
                    "im": c.im,
                    "arrivo": c.arrival,
                    "snr": num(c.snr),
                    "ir": c.ir.as_deref().map(f32_to_b64),
                    "rumore": (!c.noise.is_empty()).then(|| c.noise.iter().map(|&x| num(x)).collect::<Vec<_>>()),
                })
            })
            .collect();
        let v = json!({
            "act": "punto",
            "versione": 1,
            "fs": self.fs,
            "uscita": self.out,
            "ingresso": self.input,
            "livello_db": self.level_db,
            "ora": self.time,
            "t0": self.t0,
            "picco_dbfs": num(self.peak_dbfs),
            "rumore_dbfs": num(self.noise_dbfs),
            "salti": self.glitches,
            "metodo": self.method.name(),
            "canali": chans,
        });
        let mut v = v;
        if !self.volume_db.is_empty() {
            let m: serde_json::Map<String, Value> = self.volume_db.iter().map(|(c, d)| (c.clone(), num(*d))).collect();
            v["volume_uscita_db"] = Value::Object(m);
        }
        if let Some(m) = self.mute {
            v["uscita_muta"] = json!(m);
        }
        serde_json::to_string(&v).expect("JSON valido")
    }

    pub fn from_json(text: &str) -> Result<PointFile, String> {
        use serde_json::Value;
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if v["act"] != "punto" {
            return Err("non è un punto misurato da ACT".into());
        }
        if v["versione"].as_u64() != Some(1) {
            return Err(format!("versione {} non conosciuta", v["versione"]));
        }
        let f = |x: &Value| x.as_f64().unwrap_or(f64::NAN);
        let arr = |x: &Value, k: &str| -> Result<Vec<f64>, String> {
            let a = x[k].as_array().ok_or(format!("manca {k}"))?;
            if a.len() != grid().len() {
                return Err(format!("{k}: {} punti invece di {}", a.len(), grid().len()));
            }
            Ok(a.iter().map(f).collect())
        };
        let mut channels = Vec::new();
        for c in v["canali"].as_array().ok_or("mancano i canali")? {
            let name = c["nome"].as_str().ok_or("canale senza nome")?.to_string();
            let ir = match c["ir"].as_str() {
                Some(s) => Some(b64_to_f32(s).ok_or("ir non valida")?),
                None => None,
            };
            channels.push((
                name,
                ChannelMeas {
                    mag: arr(c, "mag")?,
                    re: arr(c, "re")?,
                    im: arr(c, "im")?,
                    arrival: c["arrivo"].as_f64(),
                    snr: f(&c["snr"]),
                    ir,
                    noise: match c["rumore"].as_array() {
                        Some(_) => arr(c, "rumore")?,
                        None => Vec::new(),
                    },
                },
            ));
        }
        Ok(PointFile {
            fs: v["fs"].as_f64().ok_or("manca fs")?,
            out: v["uscita"].as_str().unwrap_or("").into(),
            input: v["ingresso"].as_str().unwrap_or("").into(),
            level_db: f(&v["livello_db"]),
            time: v["ora"].as_u64().unwrap_or(0),
            t0: v["t0"].as_u64().unwrap_or(0) as usize,
            peak_dbfs: f(&v["picco_dbfs"]),
            noise_dbfs: f(&v["rumore_dbfs"]),
            glitches: v["salti"].as_u64().unwrap_or(0) as u32,
            channels,
            volume_db: v["volume_uscita_db"]
                .as_object()
                .map(|m| m.iter().map(|(c, d)| (c.clone(), f(d))).collect())
                .unwrap_or_default(),
            mute: v["uscita_muta"].as_bool(),
            method: v["metodo"]
                .as_str()
                .and_then(Method::parse)
                .unwrap_or(Method::RoomCurve),
        })
    }

    /// Volume (dB) del canale `name` durante la misura, se noto.
    pub fn volume_of(&self, name: &str) -> Option<f64> {
        self.volume_db
            .iter()
            .find(|(c, _)| c == name)
            .map(|(_, d)| *d)
            .filter(|d| d.is_finite())
    }

    /// Riporta le misure al volume di riferimento `reference` (dB per canale): a ogni canale
    /// con il volume noto qui e là si somma `riferimento − volume`. Il volume è un guadagno
    /// lineare, quindi la correzione è esatta. Restituisce i canali corretti e di quanto.
    pub fn compensate_volume(&mut self, reference: &[(String, f64)]) -> Vec<(String, f64)> {
        let mut done = Vec::new();
        let vols = self.volume_db.clone();
        for (name, c) in &mut self.channels {
            let (Some(have), Some(want)) = (
                vols.iter().find(|(n, _)| n == name).map(|v| v.1),
                reference.iter().find(|(n, _)| n == name).map(|v| v.1),
            ) else {
                continue;
            };
            let d = want - have;
            if !d.is_finite() || d.abs() < 1e-3 {
                continue;
            }
            let g = 10f64.powf(d / 20.0);
            c.mag.iter_mut().for_each(|m| *m += d);
            c.noise.iter_mut().for_each(|m| *m += d);
            c.re.iter_mut().for_each(|x| *x *= g);
            c.im.iter_mut().for_each(|x| *x *= g);
            if let Some(ir) = &mut c.ir {
                ir.iter_mut().for_each(|x| *x = (*x as f64 * g) as f32);
            }
            done.push((name.clone(), d));
        }
        for (n, v) in &mut self.volume_db {
            if let Some(r) = reference.iter().find(|(m, _)| m == n) {
                *v = r.1;
            }
        }
        done
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Campioni float 32 little endian in base64 (come `irEnc` di RoomCurve).
pub fn f32_to_b64(x: &[f32]) -> String {
    let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= ch.len() {
                s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// Contrario di [`f32_to_b64`]; `None` se il testo non è base64 di float 32.
pub fn b64_to_f32(s: &str) -> Option<Vec<f32>> {
    let mut bytes = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = B64.iter().position(|&b| b == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((acc >> bits & 0xff) as u8);
        }
    }
    if bytes.len() % 4 != 0 {
        return None;
    }
    Some(
        bytes
            .chunks(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect(),
    )
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn base64_avanti_e_indietro() {
        for n in 0..7 {
            let x: Vec<f32> = (0..n).map(|i| i as f32 * -0.37 + 1e-20).collect();
            assert_eq!(b64_to_f32(&f32_to_b64(&x)).unwrap(), x);
        }
        // stesso testo di btoa() sugli stessi byte (1.0f32 = 00 00 80 3f)
        assert_eq!(f32_to_b64(&[1.0]), "AACAPw==");
        assert!(b64_to_f32("AACA").is_none());
    }

    #[test]
    fn punto_su_file_e_ritorno() {
        let g = grid();
        let c = ChannelMeas {
            mag: g.iter().map(|f| f.log10()).collect(),
            re: g.iter().map(|f| f.sin()).collect(),
            im: g.iter().map(|f| f.cos()).collect(),
            arrival: Some(0.0329),
            snr: 70.25,
            ir: Some(vec![0.5, -0.25, 1e-7]),
            noise: g.iter().map(|f| -80.0 - f.log10()).collect(),
        };
        let mut d = c.clone();
        d.noise = Vec::new();
        d.arrival = None;
        d.ir = None;
        let p = PointFile {
            fs: 48000.0,
            out: "casse".into(),
            input: "microfono".into(),
            level_db: -20.0,
            time: 1_766_080_000,
            t0: 1234,
            peak_dbfs: -22.5,
            noise_dbfs: -62.0,
            glitches: 0,
            channels: vec![("FL".into(), c), ("FR".into(), d)],
            volume_db: vec![("FL".into(), -1.5), ("FR".into(), 0.0)],
            mute: Some(false),
            method: Method::Act,
        };
        let back = PointFile::from_json(&p.to_json()).unwrap();
        assert_eq!(back, p);
        assert!(PointFile::from_json("{\"act\":\"altro\"}").is_err());
        // file senza volume (versione precedente): campi vuoti
        let mut old: serde_json::Value = serde_json::from_str(&p.to_json()).unwrap();
        old.as_object_mut().unwrap().remove("volume_uscita_db");
        old.as_object_mut().unwrap().remove("uscita_muta");
        old.as_object_mut().unwrap().remove("metodo");
        let back = PointFile::from_json(&old.to_string()).unwrap();
        assert!(back.volume_db.is_empty() && back.mute.is_none() && back.volume_of("FL").is_none());
        assert_eq!(back.method, Method::RoomCurve);
    }

    /// Un modo stretto e lungo (campana +10 dB, Q 10 a 60 Hz: T60 ~0,65 s) e un impulso ideale:
    /// il metodo di ACT li legge giusti, quello di RoomCurve perde ~0,2 dB fra 30 e 200 Hz (limite
    /// di banda a fase zero tagliato dalla finestra) e ~0,6 dB sul picco del modo (finestra corta).
    #[test]
    fn bassi_giusti_con_il_metodo_di_act() {
        use super::tests::simulate;
        use crate::filters::{Filter, Kind, peq_response};
        let fs = 48000.0;
        let plan = Plan::new(fs, 1);
        let n = (fs * 2.0) as usize;
        let mut delta = vec![0f32; n];
        delta[240] = 1.0;
        let f = Filter {
            on: true,
            kind: Kind::Peaking,
            f: 60.0,
            q: 10.0,
            g: 10.0,
        };
        let bq = f.biquad(fs);
        let mut st = (0.0, 0.0, 0.0, 0.0);
        let mode: Vec<f32> = delta
            .iter()
            .map(|&x| {
                let x = x as f64;
                let y = bq.b0 * x + bq.b1 * st.0 + bq.b2 * st.1 - bq.a1 * st.2 - bq.a2 * st.3;
                st = (x, st.0, y, st.2);
                y as f32
            })
            .collect();
        let g = grid();
        let worst = |m: &PointMeas, exact: &[f64]| {
            g.iter()
                .enumerate()
                .filter(|(_, f)| (30.0..=200.0).contains(*f))
                .map(|(i, _)| (m.channels[0].mag[i] - exact[i]).abs())
                .fold(0.0, f64::max)
        };
        let at60 = g.iter().position(|&x| x >= 60.0).unwrap();
        for (room, exact) in [(&delta, vec![0.0; g.len()]), (&mode, peq_response(&[f], g, fs))] {
            let rec = simulate(&plan, std::slice::from_ref(room), &[0.0], 0, 1e-6);
            let act = analyze(&rec, &plan, &[0.0], None, Method::Act);
            let rc = analyze(&rec, &plan, &[0.0], None, Method::RoomCurve);
            assert!(worst(&act, &exact) < 0.05, "ACT: {}", worst(&act, &exact));
            assert!(worst(&rc, &exact) > 0.15, "RoomCurve: {}", worst(&rc, &exact));
            assert!((act.channels[0].mag[at60] - exact[at60]).abs() < 0.02);
            assert!(act.raw[0].lf_window > 1.0, "finestra {}", act.raw[0].lf_window);
        }
    }

    #[test]
    fn volume_compensato() {
        let g = grid();
        let c = ChannelMeas {
            mag: vec![-10.0; g.len()],
            re: vec![1.0; g.len()],
            im: vec![-2.0; g.len()],
            arrival: Some(0.01),
            snr: 60.0,
            ir: Some(vec![0.5, -0.25]),
            noise: Vec::new(),
        };
        let mut p = PointFile {
            fs: 48000.0,
            out: "x".into(),
            input: "y".into(),
            level_db: -20.0,
            time: 0,
            t0: 0,
            peak_dbfs: -30.0,
            noise_dbfs: -60.0,
            glitches: 0,
            channels: vec![("FL".into(), c.clone()), ("FR".into(), c)],
            volume_db: vec![("FL".into(), -6.0), ("FR".into(), 0.0)],
            mute: Some(false),
            method: Method::Act,
        };
        let done = p.compensate_volume(&[("FL".into(), 0.0), ("FR".into(), 0.0)]);
        assert_eq!(done, vec![("FL".to_string(), 6.0)]);
        let (fl, fr) = (&p.channels[0].1, &p.channels[1].1);
        assert!((fl.mag[0] - -4.0).abs() < 1e-12 && fr.mag[0] == -10.0);
        let g6 = 10f64.powf(0.3);
        assert!((fl.re[0] - g6).abs() < 1e-12 && (fl.im[0] + 2.0 * g6).abs() < 1e-12);
        assert!((fl.ir.as_ref().unwrap()[0] as f64 - 0.5 * g6).abs() < 1e-6);
        assert_eq!(p.volume_of("FL"), Some(0.0));
    }
}
