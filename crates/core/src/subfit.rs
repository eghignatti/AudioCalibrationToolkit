//! Regolazione di un sub con DSP proprio («impianto ibrido», `docs/metodo.md`).
//!
//! Le casse suonano a gamma intera; il sub riceve una copia dello stesso segnale attraverso un DSP
//! che ha guadagno, ritardo, polarità e filtri propri. ACT misura due giri negli stessi punti:
//! **solo casse** (`A`) e **solo sub** (`B`, con il DSP in uno stato noto, di solito «neutro»).
//! Le due misure, riportate allo stesso riferimento di tempo, si sommano: con regolazioni nuove
//! del DSP la risposta prevista è `A + B · H_nuovo / H_misura`. Qui si cercano le regolazioni (fra
//! quelle che il DSP permette, [`SubCaps`]) che rendono la somma più facile da correggere per l'EQ
//! globale:
//!
//! 1. ricerca larga con un costo rapido, per canale (FL, FR) e per la somma mono (i bassi della
//!    musica sono quasi tutti mono): dispersione fra i punti (l'EQ non la corregge) più lo scarto
//!    medio dalla piatta al livello delle casse, con i buchi che pesano più dei picchi (un taglio
//!    corregge un picco, un buco no);
//! 2. ritocco dei migliori sui passi del DSP;
//! 3. per i migliori, l'autoPEQ di ACT sulla somma prevista: vince chi lascia lo scarto più basso
//!    dopo la correzione con l'EQ più leggera.
//!
//! I filtri del DSP sono modellati come prototipi analogici (Butterworth, Bessel normalizzato a
//! −3 dB, Linkwitz-Riley): sotto 300 Hz a 48 kHz la differenza dalla versione digitale è
//! trascurabile. La normalizzazione dei Bessel del DSP non è documentata: la misura di verifica dopo
//! aver applicato le regolazioni lo dice.

use crate::autoeq::{EqOpts, EqPoint, auto_eq};
use crate::compute::ChannelMeas;
use crate::fft::Complex64 as C;
use crate::grid::grid;
use crate::measure::PointFile;
use crate::target::Target;
use crate::{t, tr};
use std::f64::consts::PI;

// ------------------------------------------------------------------ filtri del DSP

/// Famiglia di un filtro di incrocio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum XoFamily {
    Butterworth,
    Bessel,
    LinkwitzRiley,
}

impl XoFamily {
    pub fn short(self) -> &'static str {
        match self {
            XoFamily::Butterworth => "BW",
            XoFamily::Bessel => "BL",
            XoFamily::LinkwitzRiley => "LR",
        }
    }
}

/// Filtro di incrocio (passa-basso o passa-alto): famiglia, ordine (1–4) e frequenza.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XoFilter {
    pub family: XoFamily,
    pub order: u8,
    pub fc: f64,
}

/// Sezione del prototipo passa-basso normalizzato (taglio a 1 rad/s).
#[derive(Clone, Copy)]
enum Sec {
    First(f64),
    Second(f64, f64),
}

fn sections(fam: XoFamily, order: u8) -> Option<Vec<Sec>> {
    use Sec::*;
    use XoFamily::*;
    Some(match (fam, order) {
        (Butterworth, 1) | (Bessel, 1) => vec![First(1.0)],
        (Butterworth, 2) => vec![Second(1.0, std::f64::consts::FRAC_1_SQRT_2)],
        (Butterworth, 3) => vec![First(1.0), Second(1.0, 1.0)],
        (Butterworth, 4) => vec![Second(1.0, 0.541_196_1), Second(1.0, 1.306_563)],
        // Bessel normalizzati a −3 dB (tabelle classiche dei filtri attivi)
        (Bessel, 2) => vec![Second(1.2736, 0.5773)],
        (Bessel, 3) => vec![First(1.3270), Second(1.4524, 0.6910)],
        (Bessel, 4) => vec![Second(1.4192, 0.5219), Second(1.5912, 0.8055)],
        (LinkwitzRiley, 2) => vec![Second(1.0, 0.5)],
        (LinkwitzRiley, 4) => vec![
            Second(1.0, std::f64::consts::FRAC_1_SQRT_2),
            Second(1.0, std::f64::consts::FRAC_1_SQRT_2),
        ],
        _ => return None,
    })
}

impl XoFilter {
    /// None se la combinazione non esiste (Linkwitz-Riley solo di ordine 2 e 4).
    pub fn new(family: XoFamily, order: u8, fc: f64) -> Option<XoFilter> {
        sections(family, order)?;
        Some(XoFilter { family, order, fc })
    }

    /// Es. "LR-24 80.6 Hz".
    pub fn name(&self) -> String {
        format!("{}-{} {:.1} Hz", self.family.short(), self.order as u32 * 6, self.fc)
    }

    pub fn lowpass(&self, f: f64) -> C {
        let s = C::new(0.0, f / self.fc);
        let mut h = C::new(1.0, 0.0);
        for sec in sections(self.family, self.order).unwrap_or_default() {
            h *= match sec {
                Sec::First(w) => C::new(w, 0.0) / (s + w),
                Sec::Second(w, q) => C::new(w * w, 0.0) / (s * s + s * (w / q) + w * w),
            };
        }
        h
    }

    /// Passa-alto: trasformazione s → 1/s del passa-basso.
    pub fn highpass(&self, f: f64) -> C {
        let s = C::new(0.0, f / self.fc);
        let mut h = C::new(1.0, 0.0);
        for sec in sections(self.family, self.order).unwrap_or_default() {
            h *= match sec {
                Sec::First(w) => s / (s + 1.0 / w),
                Sec::Second(w, q) => {
                    let w = 1.0 / w;
                    s * s / (s * s + s * (w / q) + w * w)
                }
            };
        }
        h
    }
}

/// Regolazioni del DSP del sub che ACT considera (le PEQ restano come sono e si annullano fra
/// misura e proposta).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubState {
    pub gain_db: f64,
    pub delay_ms: f64,
    pub invert: bool,
    /// Passa-basso (None = escluso).
    pub lpf: Option<XoFilter>,
    /// Passa-alto (protezione dal subsonico; None = escluso). Non si cambia.
    pub hpf: Option<XoFilter>,
}

impl SubState {
    /// Risposta della parte regolabile del DSP alla frequenza `f`.
    pub fn response(&self, f: f64) -> C {
        let ph = -2.0 * PI * f * self.delay_ms / 1000.0;
        let g = 10f64.powf(self.gain_db / 20.0) * if self.invert { -1.0 } else { 1.0 };
        let mut h = C::from_polar(g, ph);
        if let Some(l) = self.lpf {
            h *= l.lowpass(f);
        }
        if let Some(l) = self.hpf {
            h *= l.highpass(f);
        }
        h
    }
}

// ------------------------------------------------------------------ possibilità del DSP

/// Cosa permette il DSP (o il sub con le manopole).
#[derive(Clone, Debug, PartialEq)]
pub struct SubCaps {
    pub name: String,
    /// Passa-basso disponibili (famiglia, ordine).
    pub filters: Vec<(XoFamily, u8)>,
    /// Frequenze possibili del taglio, in ordine; vuoto = continue in `freq_range`.
    pub freqs: Vec<f64>,
    pub freq_range: (f64, f64),
    /// Passo del ritardo (ms; 0 = continuo) e massimo (0 = niente ritardo regolabile).
    pub delay_step_ms: f64,
    pub delay_max_ms: f64,
    /// Passo e limiti del guadagno (dB).
    pub gain_step_db: f64,
    pub gain_range: (f64, f64),
    /// Polarità invertibile.
    pub polarity: bool,
}

const ALL_FILTERS: [(XoFamily, u8); 10] = [
    (XoFamily::Butterworth, 1),
    (XoFamily::Bessel, 1),
    (XoFamily::Butterworth, 2),
    (XoFamily::Bessel, 2),
    (XoFamily::LinkwitzRiley, 2),
    (XoFamily::Butterworth, 3),
    (XoFamily::Bessel, 3),
    (XoFamily::Butterworth, 4),
    (XoFamily::Bessel, 4),
    (XoFamily::LinkwitzRiley, 4),
];

impl SubCaps {
    /// the t.racks DSP 4x4 Mini / Mini Pro: 301 frequenze da 19,7 Hz a 20,16 kHz, ritardo in
    /// campioni a 48 kHz, guadagno a 0,1 dB (sopra −20 dB), 10 tipi di taglio.
    pub fn tracks_4x4() -> SubCaps {
        SubCaps {
            name: "the t.racks DSP 4x4 Mini / Mini Pro".into(),
            filters: ALL_FILTERS.to_vec(),
            freqs: (0..=300)
                .map(|i| 19.70 * (20160.0f64 / 19.70).powf(i as f64 / 300.0))
                .collect(),
            freq_range: (19.7, 20160.0),
            delay_step_ms: 1.0 / 48.0,
            delay_max_ms: 680.0,
            gain_step_db: 0.1,
            gain_range: (-20.0, 12.0),
            polarity: true,
        }
    }

    /// DSP qualsiasi, valori continui (si regolano a mano).
    pub fn generic() -> SubCaps {
        SubCaps {
            name: tr!("DSP generico", "generic DSP").into(),
            filters: ALL_FILTERS.to_vec(),
            freqs: Vec::new(),
            freq_range: (20.0, 300.0),
            delay_step_ms: 0.01,
            delay_max_ms: 100.0,
            gain_step_db: 0.1,
            gain_range: (-30.0, 15.0),
            polarity: true,
        }
    }

    /// Sub con le manopole: taglio (si suppone LR-24) e guadagno continui, polarità, niente
    /// ritardo.
    pub fn knobs() -> SubCaps {
        SubCaps {
            name: tr!("sub con manopole", "sub with knobs").into(),
            filters: vec![(XoFamily::LinkwitzRiley, 4)],
            freqs: Vec::new(),
            freq_range: (40.0, 200.0),
            delay_step_ms: 0.0,
            delay_max_ms: 0.0,
            gain_step_db: 0.5,
            gain_range: (-20.0, 12.0),
            polarity: true,
        }
    }

    fn snap_delay(&self, ms: f64) -> f64 {
        let ms = ms.clamp(0.0, self.delay_max_ms);
        if self.delay_step_ms > 0.0 {
            (ms / self.delay_step_ms).round() * self.delay_step_ms
        } else {
            ms
        }
    }

    fn snap_gain(&self, db: f64) -> f64 {
        let db = db.clamp(self.gain_range.0, self.gain_range.1);
        if self.gain_step_db > 0.0 {
            (db / self.gain_step_db).round() * self.gain_step_db
        } else {
            db
        }
    }

    /// Frequenze di taglio da provare in `range` (quelle del DSP, o una griglia fitta).
    fn freq_list(&self, range: (f64, f64)) -> Vec<f64> {
        let lo = range.0.max(self.freq_range.0);
        let hi = range.1.min(self.freq_range.1);
        if self.freqs.is_empty() {
            let n = ((hi / lo).log2() * 24.0).ceil().max(1.0) as usize;
            (0..=n).map(|i| lo * (hi / lo).powf(i as f64 / n as f64)).collect()
        } else {
            self.freqs.iter().copied().filter(|f| (lo..=hi).contains(f)).collect()
        }
    }
}

// ------------------------------------------------------------------ ingresso

/// Casse sole e sub solo in un punto, per un canale: risposte complesse sulla griglia, con lo
/// stesso riferimento di tempo.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub mains: Vec<C>,
    pub sub: Vec<C>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubFitInput {
    /// Canali (es. FL, FR).
    pub channels: Vec<String>,
    /// Per punto (il primo è il principale), per canale.
    pub points: Vec<Vec<Option<Pair>>>,
    /// Stato del DSP durante il giro «solo sub».
    pub measured: SubState,
    /// Stato del DSP prima (es. regolato a orecchio), da confrontare; None se non serve.
    pub current: Option<SubState>,
}

/// Risposta complessa di una misura riportata all'inizio della sua risposta all'impulso (stesso
/// istante rispetto allo sweep in tutte le misure fatte con lo stesso piano): modulo da `mag`
/// (calibrazione compresa), fase da `re`/`im` spostata di `t0` campioni.
pub fn absolute(m: &ChannelMeas, t0: usize, fs: f64) -> Vec<C> {
    grid()
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let ph = m.im[i].atan2(m.re[i]) - 2.0 * PI * f * t0 as f64 / fs;
            C::from_polar(10f64.powf(m.mag[i] / 20.0), ph)
        })
        .collect()
}

/// Ingresso dai punti dei due giri (numero del punto, file), accoppiati per numero e canale. Con
/// `difference` il secondo giro è «tutto acceso» (casse e sub, con il microfono fermo fra le due
/// misure di ogni punto) e il sub è la differenza fra le due risposte complesse.
pub fn input_from_points(
    mains: &[(usize, PointFile)],
    sub: &[(usize, PointFile)],
    difference: bool,
    measured: SubState,
    current: Option<SubState>,
) -> Result<SubFitInput, String> {
    let first = mains.first().ok_or(tr!(
        "nessun punto con le sole casse",
        "no points with the speakers only"
    ))?;
    let channels: Vec<String> = first.1.channels.iter().map(|(c, _)| c.clone()).collect();
    let mut points = Vec::new();
    for (k, a) in mains {
        let Some((_, b)) = sub.iter().find(|(j, _)| j == k) else {
            continue;
        };
        if a.fs != b.fs {
            return Err(t!(
                "punto {k}: frequenze di campionamento diverse",
                "point {k}: different sample rates"
            ));
        }
        let row: Vec<Option<Pair>> = channels
            .iter()
            .map(|c| {
                let ma = a.channels.iter().find(|(n, _)| n == c).map(|(_, m)| m)?;
                let mb = b.channels.iter().find(|(n, _)| n == c).map(|(_, m)| m)?;
                (ma.arrival.is_some() && mb.arrival.is_some()).then(|| {
                    let am = absolute(ma, a.t0, a.fs);
                    let mut sb = absolute(mb, b.t0, b.fs);
                    if difference {
                        sb.iter_mut().zip(&am).for_each(|(s, m)| *s -= m);
                    }
                    Pair { mains: am, sub: sb }
                })
            })
            .collect();
        if row.iter().any(Option::is_some) {
            points.push(row);
        }
    }
    if points.is_empty() {
        return Err(tr!(
            "nessun punto misurato in tutti e due i giri",
            "no point measured in both passes"
        )
        .into());
    }
    Ok(SubFitInput {
        channels,
        points,
        measured,
        current,
    })
}

// ------------------------------------------------------------------ opzioni e risultato

#[derive(Clone, Debug, PartialEq)]
pub struct SubFitOpts {
    pub fs: f64,
    /// Zona valutata (Hz).
    pub f_lo: f64,
    pub f_hi: f64,
    /// Banda del livello delle casse (la piatta è a questo livello).
    pub ref_band: (f64, f64),
    /// Tagli da provare (Hz).
    pub lpf_range: (f64, f64),
    /// Ritardo massimo da provare (ms).
    pub delay_max_ms: f64,
    /// Peso del punto principale.
    pub first_weight: f64,
    /// Peso dei picchi e dei buchi dello scarto medio (la dispersione pesa 1).
    pub peak_w: f64,
    pub dip_w: f64,
    /// Peso della cancellazione fra casse e sub (somma più debole delle parti: potenza sprecata,
    /// risultato che cambia molto spostandosi) nella ricerca larga, e nel punteggio finale.
    pub cancel_w: f64,
    pub cancel_score_w: f64,
    /// Quanto pesa l'EQ (dB efficaci) rispetto allo scarto dopo la correzione.
    pub eq_w: f64,
    /// Candidati valutati con l'autoPEQ.
    pub finalists: usize,
}

impl Default for SubFitOpts {
    fn default() -> Self {
        SubFitOpts {
            fs: 48000.0,
            f_lo: 25.0,
            f_hi: 300.0,
            ref_band: (500.0, 2000.0),
            lpf_range: (30.0, 160.0),
            delay_max_ms: 20.0,
            first_weight: 2.0,
            peak_w: 0.5,
            dip_w: 2.0,
            cancel_w: 1.0,
            cancel_score_w: 0.25,
            eq_w: 0.25,
            finalists: 8,
        }
    }
}

/// Valutazione di uno stato del sub.
#[derive(Clone, Debug, PartialEq)]
pub struct Eval {
    /// Stato del DSP (None = sub spento).
    pub state: Option<SubState>,
    /// Costo della ricerca larga.
    pub cost: f64,
    /// Scarto efficace dalla piatta (al livello delle casse) nella zona, prima dell'EQ globale,
    /// media di FL e FR sui punti (dB).
    pub before_db: f64,
    /// Lo stesso dopo l'autoPEQ di ACT (dB), e l'ampiezza efficace dell'EQ nella zona (dB).
    pub after_db: f64,
    pub eq_db: f64,
    /// Scarto dopo l'EQ della somma mono (FL+FR insieme, ognuno con la sua EQ).
    pub mono_after_db: f64,
    /// Cancellazione efficace fra casse e sub nella zona (dB, media dei canali e dei punti; 0 =
    /// nessuna: le due parti non si tolgono mai potenza).
    pub cancel_db: f64,
    /// Punteggio finale (più basso = meglio).
    pub score: f64,
    /// Per canale (FL, FR, mono): media dei punti smussata (1/12 di ottava), in dB rispetto al
    /// livello delle casse, sulla griglia.
    pub curves: Vec<(String, Vec<f64>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SubWarning {
    /// Il sub arriva dopo le casse: anticipandolo di `ms` (impossibile col solo DSP del sub) lo
    /// scarto scenderebbe da `now` a `better` (costo della ricerca).
    SubLate { ms: f64, now: f64, better: f64 },
    /// Il guadagno proposto è di `db` più alto di quello della misura (attenzione al margine).
    Louder { db: f64 },
    /// La previsione sopra `hz` è poco affidabile: nel giro del sub il DSP attenuava lì più di
    /// 20 dB rispetto alla proposta (la misura è vicina al rumore). Rimisurare il sub con il
    /// passa-basso escluso.
    MeasuredFiltered { hz: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubFit {
    pub best: Eval,
    /// Altre soluzioni quasi equivalenti, in ordine.
    pub alternatives: Vec<Eval>,
    /// Sub spento, sub come nel giro di misura, sub come prima (se dato).
    pub mains_only: Eval,
    pub measured: Eval,
    pub current: Option<Eval>,
    pub warnings: Vec<SubWarning>,
    /// Livello delle casse per canale (dB) e punti usati.
    pub levels: Vec<(String, f64)>,
    pub n_points: usize,
}

// ------------------------------------------------------------------ calcolo

/// Mezza larghezza dello smussamento (punti della griglia a 1/48 di ottava): 1/12 di ottava.
const HW: usize = 2;

/// Cancellazione fra casse e sub (dB, 0 se la somma non è più debole delle parti in potenza):
/// `pab` = |A|² + |B|², `p` = |A + B|².
fn cancel_db(pab: f64, p: f64) -> f64 {
    (10.0 * ((pab + 1e-30) / (p + 1e-30)).log10()).max(0.0)
}

struct Track {
    name: String,
    /// Peso, casse, sub (sui punti della zona estesa).
    pts: Vec<(f64, Vec<C>, Vec<C>)>,
    lref: f64,
    /// Si valuta solo con FL/FR (l'EQ è per canale) o è la somma mono.
    mono: bool,
    /// Indice del canale nell'ingresso (None per la mono).
    ch: Option<usize>,
}

struct Prep<'a> {
    input: &'a SubFitInput,
    o: &'a SubFitOpts,
    /// Indici della griglia: zona estesa [e0, e1) e zona valutata [v0, v1) dentro.
    e0: usize,
    e1: usize,
    v0: usize,
    v1: usize,
    tracks: Vec<Track>,
    /// 1 / risposta del DSP nello stato della misura, sulla zona estesa.
    inv_meas: Vec<C>,
}

fn weights(n: usize, first: f64) -> Vec<f64> {
    (0..n).map(|i| if i == 0 { first } else { 1.0 }).collect()
}

impl<'a> Prep<'a> {
    fn new(input: &'a SubFitInput, o: &'a SubFitOpts) -> Result<Prep<'a>, String> {
        let g = grid();
        let idx = |f: f64| g.iter().position(|&x| x >= f).unwrap_or(g.len() - 1);
        let (v0, v1) = (idx(o.f_lo), idx(o.f_hi) + 1);
        let (e0, e1) = (v0.saturating_sub(HW), (v1 + HW).min(g.len()));
        let (r0, r1) = (idx(o.ref_band.0), idx(o.ref_band.1) + 1);
        let nch = input.channels.len();
        let level = |pts: &[(f64, &Vec<C>)]| {
            let (mut s, mut w) = (0.0, 0.0);
            for (wt, a) in pts {
                let p = a[r0..r1].iter().map(|z| z.norm_sqr()).sum::<f64>() / (r1 - r0) as f64;
                s += wt * p;
                w += wt;
            }
            10.0 * (s / w.max(1e-12)).log10()
        };
        let cut = |v: &Vec<C>| v[e0..e1].to_vec();
        let mut tracks = Vec::new();
        for c in 0..nch {
            let rows: Vec<&Pair> = input.points.iter().filter_map(|r| r[c].as_ref()).collect();
            if rows.is_empty() {
                continue;
            }
            let ws = weights(rows.len(), o.first_weight);
            let lref = level(&rows.iter().zip(&ws).map(|(p, &w)| (w, &p.mains)).collect::<Vec<_>>());
            tracks.push(Track {
                name: input.channels[c].clone(),
                pts: rows
                    .iter()
                    .zip(&ws)
                    .map(|(p, &w)| (w, cut(&p.mains), cut(&p.sub)))
                    .collect(),
                lref,
                mono: false,
                ch: Some(c),
            });
        }
        if tracks.is_empty() {
            return Err(tr!(
                "nessun canale misurato in tutti e due i giri",
                "no channel measured in both passes"
            )
            .into());
        }
        if nch >= 2 {
            let rows: Vec<(Vec<C>, Vec<C>)> = input
                .points
                .iter()
                .filter(|r| r.iter().all(Option::is_some))
                .map(|r| {
                    let sum = |f: &dyn Fn(&Pair) -> &Vec<C>| {
                        (0..g.len())
                            .map(|i| r.iter().flatten().map(|p| f(p)[i]).sum::<C>())
                            .collect::<Vec<C>>()
                    };
                    (sum(&|p| &p.mains), sum(&|p| &p.sub))
                })
                .collect();
            if !rows.is_empty() {
                let ws = weights(rows.len(), o.first_weight);
                let lref = level(&rows.iter().zip(&ws).map(|(p, &w)| (w, &p.0)).collect::<Vec<_>>());
                tracks.push(Track {
                    name: "mono".into(),
                    pts: rows.iter().zip(&ws).map(|(p, &w)| (w, cut(&p.0), cut(&p.1))).collect(),
                    lref,
                    mono: true,
                    ch: None,
                });
            }
        }
        let inv_meas = g[e0..e1].iter().map(|&f| 1.0 / input.measured.response(f)).collect();
        Ok(Prep {
            input,
            o,
            e0,
            e1,
            v0,
            v1,
            tracks,
            inv_meas,
        })
    }

    /// Rapporto nuovo/misura sulla zona estesa per uno stato.
    fn ratio(&self, st: &SubState) -> Vec<C> {
        grid()[self.e0..self.e1]
            .iter()
            .zip(&self.inv_meas)
            .map(|(&f, &im)| st.response(f) * im)
            .collect()
    }

    /// Costo della ricerca larga con il sub moltiplicato per `r` (zona estesa).
    fn cost(&self, r: &[C]) -> f64 {
        let n = self.e1 - self.e0;
        let (a, b) = (self.v0 - self.e0, self.v1 - self.e0);
        let mut p = vec![0.0; n];
        let mut pab = vec![0.0; n];
        let mut sw = vec![0.0; b - a];
        let mut sd = vec![0.0; b - a];
        let mut sd2 = vec![0.0; b - a];
        let mut total = 0.0;
        for t in &self.tracks {
            let mut canc = 0.0;
            sw.iter_mut().for_each(|x| *x = 0.0);
            sd.iter_mut().for_each(|x| *x = 0.0);
            sd2.iter_mut().for_each(|x| *x = 0.0);
            for (w, ma, sb) in &t.pts {
                for k in 0..n {
                    let s = sb[k] * r[k];
                    p[k] = (ma[k] + s).norm_sqr();
                    pab[k] = ma[k].norm_sqr() + s.norm_sqr();
                }
                for k in a..b {
                    let lo = k.saturating_sub(HW);
                    let hi = (k + HW + 1).min(n);
                    let ps = p[lo..hi].iter().sum::<f64>() / (hi - lo) as f64;
                    let d = 10.0 * (ps + 1e-30).log10() - t.lref;
                    let c = cancel_db(pab[lo..hi].iter().sum::<f64>(), ps * (hi - lo) as f64);
                    canc += w * c * c;
                    sw[k - a] += w;
                    sd[k - a] += w * d;
                    sd2[k - a] += w * d * d;
                }
            }
            let mut j = 0.0;
            for k in 0..b - a {
                let m = sd[k] / sw[k];
                let v = (sd2[k] / sw[k] - m * m).max(0.0);
                let phi = if m > 0.0 { self.o.peak_w } else { self.o.dip_w } * m * m;
                j += v + phi;
            }
            let sw_pts: f64 = t.pts.iter().map(|p| p.0).sum();
            total += (j + self.o.cancel_w * canc / sw_pts) / (b - a) as f64;
        }
        total
    }

    /// Guadagno migliore (assoluto, dB) per lo stato `st` (il suo guadagno è ignorato) e costo.
    fn best_gain(&self, st: &SubState, caps: &SubCaps) -> (f64, f64) {
        let base = SubState { gain_db: 0.0, ..*st };
        let u = self.ratio(&base);
        let eval = |g: f64| {
            let s = 10f64.powf(g / 20.0);
            let r: Vec<C> = u.iter().map(|z| z * s).collect();
            self.cost(&r)
        };
        let (lo, hi) = caps.gain_range;
        let mut best = (lo, f64::INFINITY);
        let mut g = lo;
        while g <= hi + 1e-9 {
            let c = eval(g);
            if c < best.1 {
                best = (g, c);
            }
            g += 2.0;
        }
        // sezione aurea intorno al migliore
        let (mut a, mut b) = ((best.0 - 2.0).max(lo), (best.0 + 2.0).min(hi));
        let r = 0.618_033_988_75;
        let (mut x1, mut x2) = (b - r * (b - a), a + r * (b - a));
        let (mut f1, mut f2) = (eval(x1), eval(x2));
        while b - a > 0.05 {
            if f1 < f2 {
                b = x2;
                x2 = x1;
                f2 = f1;
                x1 = b - r * (b - a);
                f1 = eval(x1);
            } else {
                a = x1;
                x1 = x2;
                f1 = f2;
                x2 = a + r * (b - a);
                f2 = eval(x2);
            }
        }
        let gs = caps.snap_gain(0.5 * (a + b));
        let cs = eval(gs);
        if cs < best.1 {
            (gs, cs)
        } else {
            (caps.snap_gain(best.0), eval(caps.snap_gain(best.0)))
        }
    }

    /// Cancellazione efficace (dB) di una traccia con il sub moltiplicato per `r` (zona estesa).
    fn cancel_rms(&self, t: &Track, r: &[C]) -> f64 {
        let n = self.e1 - self.e0;
        let (a, b) = (self.v0 - self.e0, self.v1 - self.e0);
        let (mut acc, mut sw) = (0.0, 0.0);
        for (w, ma, sb) in &t.pts {
            let p: Vec<f64> = (0..n).map(|k| (ma[k] + sb[k] * r[k]).norm_sqr()).collect();
            let pab: Vec<f64> = (0..n).map(|k| ma[k].norm_sqr() + (sb[k] * r[k]).norm_sqr()).collect();
            for k in a..b {
                let (lo, hi) = (k.saturating_sub(HW), (k + HW + 1).min(n));
                let c = cancel_db(pab[lo..hi].iter().sum(), p[lo..hi].iter().sum());
                acc += w * c * c;
            }
            sw += w;
        }
        (acc / (sw * (b - a) as f64).max(1e-12)).sqrt()
    }

    /// Valutazione completa: curve, scarti prima e dopo l'autoPEQ di ACT.
    fn full_eval(&self, st: Option<SubState>, cost: f64) -> Eval {
        let g = grid();
        let n = g.len();
        let o = self.o;
        let ratio_full: Vec<C> = match &st {
            Some(s) => g
                .iter()
                .map(|&f| s.response(f) / self.input.measured.response(f))
                .collect(),
            None => vec![C::new(0.0, 0.0); n],
        };
        let rms_zone = |v: &[f64], off: &[f64]| {
            let s: f64 = (self.v0..self.v1).map(|i| (v[i] - off[i]).powi(2)).sum();
            (s / (self.v1 - self.v0) as f64).sqrt()
        };
        let smooth12 = |db: &[f64]| crate::smooth::smooth(db, 12.0);
        let mut curves = Vec::new();
        let (mut before, mut after, mut eqs, mut nch) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        // EQ complessa per canale (per la somma mono)
        let mut eq_c: Vec<Option<Vec<C>>> = vec![None; self.input.channels.len()];
        let mut mono_after = 0.0;
        let r_zone = match &st {
            Some(s) => self.ratio(s),
            None => vec![C::new(0.0, 0.0); self.e1 - self.e0],
        };
        let mut canc = 0.0;
        for t in &self.tracks {
            if !t.mono {
                canc += self.cancel_rms(t, &r_zone);
            }
            // risposte previste sui punti (griglia intera)
            let rows: Vec<(f64, Vec<C>)> = if let Some(c) = t.ch {
                let ps: Vec<&Pair> = self.input.points.iter().filter_map(|r| r[c].as_ref()).collect();
                let ws = weights(ps.len(), o.first_weight);
                ps.iter()
                    .zip(ws)
                    .map(|(p, w)| (w, (0..n).map(|i| p.mains[i] + p.sub[i] * ratio_full[i]).collect()))
                    .collect()
            } else {
                let rs: Vec<&Vec<Option<Pair>>> = self
                    .input
                    .points
                    .iter()
                    .filter(|r| r.iter().all(Option::is_some))
                    .collect();
                let ws = weights(rs.len(), o.first_weight);
                rs.iter()
                    .zip(ws)
                    .map(|(r, w)| {
                        let v = (0..n)
                            .map(|i| {
                                r.iter()
                                    .enumerate()
                                    .map(|(c, p)| {
                                        let p = p.as_ref().unwrap();
                                        let z = p.mains[i] + p.sub[i] * ratio_full[i];
                                        z * eq_c[c].as_ref().map(|e| e[i]).unwrap_or(C::new(1.0, 0.0))
                                    })
                                    .sum::<C>()
                            })
                            .collect();
                        (w, v)
                    })
                    .collect()
            };
            let db: Vec<(f64, Vec<f64>)> = rows
                .iter()
                .map(|(w, v)| (*w, v.iter().map(|z| 10.0 * (z.norm_sqr() + 1e-30).log10()).collect()))
                .collect();
            let sw: f64 = db.iter().map(|(w, _)| w).sum();
            let mean: Vec<f64> = (0..n)
                .map(|i| 10.0 * (db.iter().map(|(w, d)| w * 10f64.powf(d[i] / 10.0)).sum::<f64>() / sw).log10())
                .collect();
            let flat = vec![t.lref; n];
            if t.mono {
                // la mono è già con le EQ dei canali
                let m = db
                    .iter()
                    .map(|(w, d)| w * rms_zone(&smooth12(d), &flat).powi(2))
                    .sum::<f64>()
                    / sw;
                mono_after = m.sqrt();
                curves.push((t.name.clone(), smooth12(&mean).iter().map(|v| v - t.lref).collect()));
                continue;
            }
            curves.push((t.name.clone(), smooth12(&mean).iter().map(|v| v - t.lref).collect()));
            let b = db
                .iter()
                .map(|(w, d)| w * rms_zone(&smooth12(d), &flat).powi(2))
                .sum::<f64>()
                / sw;
            // autoPEQ di ACT sulla somma prevista (piatta), poi scarto per punto
            let pts: Vec<EqPoint> = db
                .iter()
                .map(|(w, d)| EqPoint {
                    mag: d,
                    noise: &[],
                    weight: *w,
                })
                .collect();
            let eo = EqOpts {
                fs: o.fs,
                fmin: 20.0,
                fmax: 500.0,
                mic_calibrated: true,
                ..Default::default()
            };
            let ap = auto_eq(&pts, 0, &Target::preset("flat"), &eo);
            let eq_db = crate::filters::peq_response(&ap.filters, g, o.fs);
            let a = db
                .iter()
                .map(|(w, d)| {
                    let c: Vec<f64> = d.iter().zip(&eq_db).map(|(x, e)| x + e).collect();
                    w * rms_zone(&smooth12(&c), &ap.target).powi(2)
                })
                .sum::<f64>()
                / sw;
            let zero = vec![0.0; n];
            before += b.sqrt();
            after += a.sqrt();
            eqs += rms_zone(&eq_db, &zero);
            nch += 1.0;
            let bq: Vec<_> = ap.filters.iter().filter(|f| f.on).map(|f| f.biquad(o.fs)).collect();
            if let Some(c) = t.ch {
                eq_c[c] = Some(g.iter().map(|&f| bq.iter().map(|q| q.h(f, o.fs)).product()).collect());
            }
        }
        let nch = nch.max(1.0);
        let (before, after, eqs, canc) = (before / nch, after / nch, eqs / nch, canc / nch);
        let has_mono = self.tracks.iter().any(|t| t.mono);
        let score = if has_mono {
            (2.0 * after + mono_after) / 3.0
        } else {
            after
        } + o.eq_w * eqs
            + o.cancel_score_w * canc;
        Eval {
            state: st,
            cost,
            before_db: before,
            after_db: after,
            eq_db: eqs,
            mono_after_db: if has_mono { mono_after } else { f64::NAN },
            cancel_db: canc,
            score,
            curves,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cand {
    fi: usize,
    fc: f64,
    invert: bool,
    delay: f64,
    gain: f64,
    cost: f64,
}

impl Cand {
    fn state(&self, caps: &SubCaps, meas: &SubState) -> SubState {
        let (fam, ord) = caps.filters[self.fi];
        SubState {
            gain_db: self.gain,
            delay_ms: self.delay,
            invert: self.invert,
            lpf: XoFilter::new(fam, ord, self.fc),
            hpf: meas.hpf,
        }
    }
}

/// Tipi di taglio con la stessa risposta (al primo ordine Butterworth e Bessel coincidono).
fn class(caps: &SubCaps, fi: usize) -> (XoFamily, u8) {
    match caps.filters[fi] {
        (_, 1) => (XoFamily::Butterworth, 1),
        x => x,
    }
}

/// Cerca le regolazioni del sub. Vedi il modulo.
pub fn sub_fit(input: &SubFitInput, caps: &SubCaps, o: &SubFitOpts) -> Result<SubFit, String> {
    let prep = Prep::new(input, o)?;
    let meas = input.measured;
    let freqs = caps.freq_list(o.lpf_range);
    if freqs.is_empty() || caps.filters.is_empty() {
        return Err(tr!(
            "il DSP non ha tagli nella zona da provare",
            "the DSP has no crossover in the range to try"
        )
        .into());
    }
    let dmax = caps.delay_max_ms.min(o.delay_max_ms);
    // ritardi da provare; quelli negativi (sub anticipato: col solo DSP del sub non si può) servono
    // solo a dire se ritardare le casse aiuterebbe
    let mut delays: Vec<f64> = if dmax > 0.0 {
        (0..=(dmax / 0.5).round() as usize)
            .map(|i| caps.snap_delay(i as f64 * 0.5))
            .collect()
    } else {
        vec![meas.delay_ms]
    };
    delays.extend((1..=20).map(|i| -0.5 * i as f64));
    let pols: Vec<bool> = if caps.polarity {
        vec![false, true]
    } else {
        vec![meas.invert]
    };
    // frequenze grossolane (al massimo ~24)
    let step = (freqs.len() / 24).max(1);
    let coarse: Vec<f64> = freqs.iter().step_by(step).copied().collect();

    // 1. ricerca larga, un thread per tipo di taglio
    let mut all: Vec<Cand> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..caps.filters.len())
            .filter(|&fi| (0..fi).all(|j| class(caps, j) != class(caps, fi)))
            .map(|fi| {
                let (prep, coarse, delays, pols) = (&prep, &coarse, &delays, &pols);
                sc.spawn(move || {
                    let mut out = Vec::new();
                    for &fc in coarse {
                        for &inv in pols {
                            for &d in delays {
                                let mut c = Cand {
                                    fi,
                                    fc,
                                    invert: inv,
                                    delay: d,
                                    gain: 0.0,
                                    cost: 0.0,
                                };
                                let (g, j) = prep.best_gain(&c.state(caps, &meas), caps);
                                c.gain = g;
                                c.cost = j;
                                out.push(c);
                            }
                        }
                    }
                    out
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    all.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    let early = all.iter().find(|c| c.delay < 0.0).copied();
    all.retain(|c| c.delay >= 0.0);
    // i migliori, al massimo 4 per tipo e polarità
    let mut seeds: Vec<Cand> = Vec::new();
    for c in &all {
        if seeds.iter().filter(|s| s.fi == c.fi && s.invert == c.invert).count() < 4 {
            seeds.push(*c);
        }
        if seeds.len() >= 3 * o.finalists {
            break;
        }
    }

    // 2. ritocco sui passi del DSP
    let fidx = |fc: f64| freqs.iter().position(|&f| (f - fc).abs() < 1e-9).unwrap_or(0);
    let refine = |mut c: Cand| -> Cand {
        let try_c = |c: &Cand| {
            let mut c = *c;
            let (g, j) = prep.best_gain(&c.state(caps, &meas), caps);
            c.gain = g;
            c.cost = j;
            c
        };
        let mut dstep = if dmax > 0.0 {
            0.25f64.max(caps.delay_step_ms)
        } else {
            0.0
        };
        let mut fstep = 2usize;
        loop {
            let mut improved = false;
            let i = fidx(c.fc);
            for di in [-(fstep as isize), fstep as isize] {
                let j = i as isize + di;
                if j >= 0 && (j as usize) < freqs.len() {
                    let t = try_c(&Cand {
                        fc: freqs[j as usize],
                        ..c
                    });
                    if t.cost < c.cost - 1e-9 {
                        c = t;
                        improved = true;
                    }
                }
            }
            if dstep > 0.0 {
                for dd in [-dstep, dstep] {
                    let d = caps.snap_delay((c.delay + dd).min(dmax));
                    if (d - c.delay).abs() > 1e-12 {
                        let t = try_c(&Cand { delay: d, ..c });
                        if t.cost < c.cost - 1e-9 {
                            c = t;
                            improved = true;
                        }
                    }
                }
            }
            if !improved {
                let fine_d = dstep <= caps.delay_step_ms.max(0.01) + 1e-12 || dstep == 0.0;
                if fstep > 1 {
                    fstep = 1;
                } else if !fine_d {
                    dstep = (dstep / 2.0).max(caps.delay_step_ms.max(0.01));
                } else {
                    break;
                }
            }
        }
        c
    };
    let mut refined: Vec<Cand> = std::thread::scope(|sc| {
        let hs: Vec<_> = seeds.iter().map(|&s| sc.spawn(move || refine(s))).collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    refined.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    // uno per tipo di taglio e polarità: le alternative sono scelte diverse, non ritocchi
    let mut kept: Vec<Cand> = Vec::new();
    for c in refined {
        if !kept
            .iter()
            .any(|k| class(caps, k.fi) == class(caps, c.fi) && k.invert == c.invert)
        {
            kept.push(c);
        }
    }
    let mut refined = kept;
    refined.truncate(o.finalists);

    // 3. autoPEQ di ACT sui finalisti
    let mut evals: Vec<Eval> = std::thread::scope(|sc| {
        let hs: Vec<_> = refined
            .iter()
            .map(|c| {
                let (prep, st) = (&prep, c.state(caps, &meas));
                sc.spawn(move || prep.full_eval(Some(st), c.cost))
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    evals.sort_by(|a, b| a.score.total_cmp(&b.score));
    let best = evals.first().cloned().ok_or(tr!("nessuna soluzione", "no solution"))?;
    let zero = vec![C::new(0.0, 0.0); prep.e1 - prep.e0];
    let mains_only = prep.full_eval(None, prep.cost(&zero));
    let one = vec![C::new(1.0, 0.0); prep.e1 - prep.e0];
    let measured = prep.full_eval(Some(meas), prep.cost(&one));
    let current = input
        .current
        .map(|s| prep.full_eval(Some(s), prep.cost(&prep.ratio(&s))));

    // avvisi
    let mut warnings = Vec::new();
    let bs = best.state.unwrap_or(meas);
    // il sub vorrebbe arrivare prima? (anticipi provati nella ricerca larga)
    if let Some(e) = early {
        let now = all.first().map_or(best.cost, |c| c.cost);
        if e.cost < 0.7 * now && now - e.cost > 0.05 {
            warnings.push(SubWarning::SubLate {
                ms: -e.delay,
                now,
                better: e.cost,
            });
        }
    }
    {
        let k = 10f64.powf((bs.gain_db - meas.gain_db) / 20.0);
        let g = grid();
        let r = prep.ratio(&bs);
        if let Some(i) = (prep.v0..prep.v1).find(|&i| r[i - prep.e0].norm() > 10.0 * k) {
            warnings.push(SubWarning::MeasuredFiltered { hz: g[i] });
        }
    }
    if bs.gain_db > meas.gain_db + 6.0 {
        warnings.push(SubWarning::Louder {
            db: bs.gain_db - meas.gain_db,
        });
    }
    let levels = prep.tracks.iter().map(|t| (t.name.clone(), t.lref)).collect();
    Ok(SubFit {
        best,
        alternatives: evals.into_iter().skip(1).collect(),
        mains_only,
        measured,
        current,
        warnings,
        levels,
        n_points: input.points.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ritardo puro (ms) come risposta complessa.
    fn delay(f: f64, ms: f64) -> C {
        C::from_polar(1.0, -2.0 * PI * f * ms / 1000.0)
    }

    #[test]
    fn filtri_di_incrocio() {
        let g = |z: C| 20.0 * z.norm().log10();
        for &(fam, ord) in &ALL_FILTERS {
            let x = XoFilter::new(fam, ord, 100.0).unwrap();
            assert!(g(x.lowpass(1.0)).abs() < 0.01, "{}", x.name());
            assert!(g(x.highpass(10000.0)).abs() < 0.01, "{}", x.name());
            // −3 dB al taglio (Butterworth e Bessel), −6 dB i Linkwitz-Riley
            let at = g(x.lowpass(100.0));
            let want = if fam == XoFamily::LinkwitzRiley { -6.02 } else { -3.01 };
            assert!((at - want).abs() < 0.1, "{} {at}", x.name());
            assert!((g(x.highpass(100.0)) - want).abs() < 0.1, "{}", x.name());
            // pendenza: un'ottava sopra/sotto e due decadi lontano
            let slope = g(x.lowpass(10000.0)) - g(x.lowpass(1000.0));
            assert!((slope + 20.0 * ord as f64).abs() < 0.5, "{} {slope}", x.name());
        }
        // LR-24: passa-basso + passa-alto = passa-tutto (modulo 1 dappertutto)
        let lr = XoFilter::new(XoFamily::LinkwitzRiley, 4, 80.0).unwrap();
        for f in [20.0, 50.0, 80.0, 120.0, 400.0] {
            assert!(((lr.lowpass(f) + lr.highpass(f)).norm() - 1.0).abs() < 1e-9);
        }
        assert!(XoFilter::new(XoFamily::LinkwitzRiley, 3, 80.0).is_none());
    }

    /// Stanza finta: casse con passa-alto acustico LR-24 a `xo` Hz e ritardo `dm`, sub piatto con
    /// ritardo `ds` (polarità `inv`), punti con piccole differenze di livello e di tempo.
    fn room(xo: f64, dm: f64, ds: f64, inv: bool, modes: bool) -> SubFitInput {
        let hp = XoFilter::new(XoFamily::LinkwitzRiley, 4, xo).unwrap();
        let mut points = Vec::new();
        for p in 0..5 {
            let jit = p as f64 * 0.05;
            let row = (0..2)
                .map(|c| {
                    let lvl = 1.0 + 0.03 * c as f64;
                    let mains = grid()
                        .iter()
                        .map(|&f| {
                            let mut z = hp.highpass(f) * delay(f, dm + jit) * lvl;
                            if modes {
                                // modo a 63 Hz che cambia fra i punti
                                let m = C::new(1.0, 0.0)
                                    + 0.8 * (1.0 + 0.2 * p as f64) / C::new(1.0, 8.0 * (f / 63.0 - 63.0 / f));
                                z *= m;
                            }
                            z
                        })
                        .collect();
                    let sub = grid()
                        .iter()
                        .map(|&f| {
                            // nella stanza con il modo anche un passa-basso acustico del sub
                            let roll = if modes {
                                XoFilter::new(XoFamily::Butterworth, 2, 400.0).unwrap().lowpass(f)
                            } else {
                                C::new(1.0, 0.0)
                            };
                            delay(f, ds + jit) * roll * if inv { -1.0 } else { 1.0 }
                        })
                        .collect();
                    Some(Pair { mains, sub })
                })
                .collect();
            points.push(row);
        }
        SubFitInput {
            channels: vec!["FL".into(), "FR".into()],
            points,
            measured: SubState {
                gain_db: 0.0,
                delay_ms: 0.0,
                invert: false,
                lpf: None,
                hpf: None,
            },
            current: None,
        }
    }

    #[test]
    fn ritrova_un_incrocio_noto() {
        // sub 2 ms prima delle casse: serve LR-24 al taglio delle casse, +2 ms, 0 dB
        let caps = SubCaps::tracks_4x4();
        let xo = caps.freqs[caps.freqs.iter().position(|&f| f > 80.0).unwrap()];
        let r = sub_fit(&room(xo, 5.0, 3.0, false, false), &caps, &SubFitOpts::default()).unwrap();
        let s = r.best.state.unwrap();
        let l = s.lpf.unwrap();
        eprintln!(
            "{} ritardo {:.3} guadagno {:.1} inv {} punteggio {:.3}",
            l.name(),
            s.delay_ms,
            s.gain_db,
            s.invert,
            r.best.score
        );
        assert_eq!((l.family, l.order, s.invert), (XoFamily::LinkwitzRiley, 4, false));
        assert!((l.fc / xo - 1.0).abs() < 0.05, "{}", l.fc);
        assert!((s.delay_ms - 2.0).abs() < 0.15, "{}", s.delay_ms);
        assert!(s.gain_db.abs() < 0.5, "{}", s.gain_db);
        assert!(
            r.best.before_db < 0.6 && r.best.before_db < r.mains_only.before_db / 4.0,
            "{:?}",
            (r.best.before_db, r.mains_only.before_db)
        );
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    }

    #[test]
    fn polarita_invertita_e_sub_in_ritardo() {
        let caps = SubCaps::tracks_4x4();
        let xo = caps.freqs[caps.freqs.iter().position(|&f| f > 80.0).unwrap()];
        // sub collegato al contrario: la proposta lo rimette dritto
        let r = sub_fit(&room(xo, 5.0, 3.0, true, false), &caps, &SubFitOpts::default()).unwrap();
        let s = r.best.state.unwrap();
        assert!(s.invert, "{s:?}");
        assert!((s.delay_ms - 2.0).abs() < 0.15, "{}", s.delay_ms);
        // sub 3 ms dopo le casse: non si può anticipare, avviso
        let r = sub_fit(&room(xo, 2.0, 5.0, false, false), &caps, &SubFitOpts::default()).unwrap();
        eprintln!(
            "{:?} costo {:.4} prima {:.3} dopo {:.3} {:?}",
            r.best.state, r.best.cost, r.best.before_db, r.best.after_db, r.warnings
        );
        assert!(
            r.warnings
                .iter()
                .any(|w| matches!(w, SubWarning::SubLate { ms, .. } if (ms - 3.0).abs() < 1.5)),
            "{:?}",
            r.warnings
        );
        assert!(r.best.score < r.mains_only.score);
    }

    #[test]
    fn stanza_con_un_modo() {
        // un modo delle casse a 63 Hz che cambia fra i punti: deve comunque migliorare dopo l'EQ
        let caps = SubCaps::tracks_4x4();
        let r = sub_fit(&room(70.0, 4.0, 3.0, false, true), &caps, &SubFitOpts::default()).unwrap();
        eprintln!(
            "migliore {:?}: prima {:.2} dopo {:.2} eq {:.2} mono {:.2}; solo casse prima {:.2} dopo {:.2}",
            r.best.state.unwrap().lpf.map(|l| l.name()),
            r.best.before_db,
            r.best.after_db,
            r.best.eq_db,
            r.best.mono_after_db,
            r.mains_only.before_db,
            r.mains_only.after_db
        );
        assert!(r.best.after_db < r.mains_only.after_db);
        assert!(r.best.score <= r.measured.score);
        assert!(r.curves_ok());
    }

    impl SubFit {
        fn curves_ok(&self) -> bool {
            self.best.curves.len() == 3
                && self
                    .best
                    .curves
                    .iter()
                    .all(|(_, v)| v.len() == grid().len() && v.iter().all(|x| x.is_finite()))
        }
    }

    #[test]
    fn riferimento_di_tempo_assoluto() {
        // la stessa risposta (ritardo puro di 7 ms) analizzata con t0 diversi torna uguale
        let fs = 48000.0;
        let mk = |t0: usize| {
            let g = grid();
            let z: Vec<C> = g
                .iter()
                .map(|&f| delay(f, 7.0) * delay(f, -(t0 as f64) / fs * 1000.0))
                .collect();
            ChannelMeas {
                mag: z.iter().map(|z| 20.0 * z.norm().log10()).collect(),
                re: z.iter().map(|z| z.re * 1000.0).collect(),
                im: z.iter().map(|z| z.im * 1000.0).collect(),
                arrival: Some(0.007),
                snr: 60.0,
                ir: None,
                noise: Vec::new(),
            }
        };
        let a = absolute(&mk(4700), 4700, fs);
        let b = absolute(&mk(5321), 5321, fs);
        for (x, y) in a.iter().zip(&b) {
            assert!((x - y).norm() < 1e-9);
        }
    }
}
