//! Calcolo della correzione da un insieme di misure (`compute()` di calui.js, modo PEQ).
//!
//! Dalle misure di tutti i punti d'ascolto e dalle impostazioni ricava, per ogni canale:
//! livello, ritardo, polarità (sub), EQ parametrica automatica e le curve per i grafici;
//! in più l'allineamento del sub, gli incroci consigliati e gli avvisi (polarità, alti molto
//! diversi fra le casse). Passi:
//! 1. curve obiettivo dei gruppi ("automatica" calcolata dalle misure);
//! 2. media dei punti di ogni canale (FDW se c'è la risposta all'impulso; il punto principale
//!    pesa `first_weight` e di più negli alti), smussata a 1/3 di ottava;
//! 3. livelli rispetto all'obiettivo e ritardi dagli arrivi nel punto principale;
//! 4. allineamento del sub con le casse frontali (e il centrale) su tutti i punti;
//! 5. EQ di ogni canale (o di L e R insieme, `link_lr`), con l'intensità scelta;
//! 6. incroci consigliati e scelti, polarità, avvisi.
//!
//! Non portati (fuori dal campo deciso per ora): FIR e fase mista, sub in più e casse di
//! supporto dei bassi (`bassSupport`, bassi MIMO).

use crate::align::{
    PolarityFlag, ReIm, SubAlign, SubAlignOpts, SubPair, XoPair, XoScore, align_sub_multi, arrival_delays,
    channel_level, choose_xover, polarity_check, recommend_xover,
};
use crate::autoeq::{EqOpts, EqPoint, auto_eq, auto_eq_on, mean_curve};
use crate::fdw::{direct_and_room, fdw_delta};
use crate::filters::{Filter, peq_response};
use crate::grid::grid;
use crate::js_round;
use crate::layout::{BassManagement, Ch, Crossover, Group, Layout, MAX_CH};
use crate::peq::{AutoPeq, AutoPeqOpts, Intensity, auto_peq, soften};
use crate::smooth::{average_w, band_mean, smooth, smooth_hf, spread};
use crate::target::{Target, auto_target};

/// Misura di un canale in un punto.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChannelMeas {
    /// Modulo (dB sulla griglia), già corretto con la calibrazione del microfono se c'è.
    pub mag: Vec<f64>,
    /// Risposta complessa sulla griglia (serve all'allineamento del sub e agli incroci): nello
    /// stesso punto tutti i canali devono avere lo stesso riferimento di tempo.
    pub re: Vec<f64>,
    pub im: Vec<f64>,
    /// Arrivo del suono diretto (s) rispetto all'inizio della riproduzione; `None` senza
    /// riferimento di tempo (allora niente ritardi).
    pub arrival: Option<f64>,
    /// Rapporto segnale/rumore (dB).
    pub snr: f64,
    /// Risposta all'impulso (per la finestra variabile e la polarità), se c'è.
    pub ir: Option<Vec<f32>>,
    /// Rumore di fondo sulla griglia (dB, stessa scala di `mag`: stessa finestra, stesso
    /// guadagno e calibrazione tolti), smussato a 1/3 di ottava; vuoto se non noto. `mag − noise`
    /// è il rapporto segnale/rumore per frequenza.
    pub noise: Vec<f64>,
}

/// Misure di un punto d'ascolto, per canale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Position {
    pub ch: [Option<ChannelMeas>; MAX_CH],
}

impl Position {
    pub fn get(&self, c: Ch) -> Option<&ChannelMeas> {
        self.ch[c.index()].as_ref()
    }
    pub fn set(&mut self, c: Ch, m: ChannelMeas) {
        self.ch[c.index()] = Some(m);
    }
}

/// Curva obiettivo di un gruppo.
#[derive(Clone, Debug, PartialEq)]
pub enum Curve {
    /// Calcolata dalle misure ([`auto_target`]; per il sub l'inizio di "auto" e 0 dB in alto).
    Auto,
    Fixed(Target),
}

/// Impostazioni di un gruppo di casse.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupSettings {
    pub curve: Curve,
    /// Limiti della correzione impostati a mano (Hz); se ce n'è uno, la zona è fissa.
    pub lo: Option<f64>,
    pub hi: Option<f64>,
}

impl Default for GroupSettings {
    fn default() -> Self {
        GroupSettings {
            curve: Curve::Fixed(Target::preset(crate::target::DEFAULT_ID)),
            lo: None,
            hi: None,
        }
    }
}

/// Come si calcola l'EQ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EqMethod {
    /// autoPEQ di RoomCurve ([`auto_peq`]), per i confronti.
    RoomCurve,
    /// autoPEQ di ACT ([`auto_eq`]): ottimizzazione congiunta con pesi e vincoli.
    #[default]
    Act,
    /// Gemello di Drizza ([`crate::drizza`]): 16 bande fisse 25 Hz–18 kHz, correzione verso la
    /// media delle bande, quantità ([`Settings::drizza_amount`]), guadagno automatico; niente
    /// livelli né ritardi fra i canali. Con `link_lr` un profilo unico per tutte le casse
    /// ("stereo linked"), altrimenti uno per cassa ("dual mono"). Il sub non si corregge.
    Drizza,
}

impl EqMethod {
    /// Nome nei file e nelle opzioni.
    pub fn id(self) -> &'static str {
        match self {
            EqMethod::RoomCurve => "roomcurve",
            EqMethod::Act => "act",
            EqMethod::Drizza => "drizza",
        }
    }

    pub fn parse(s: &str) -> Option<EqMethod> {
        [EqMethod::Act, EqMethod::RoomCurve, EqMethod::Drizza]
            .into_iter()
            .find(|m| m.id() == s)
    }
}

/// Impostazioni del calcolo (la parte `calib` della configurazione di RoomCurve).
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub layout: Layout,
    pub fs: f64,
    pub bm: BassManagement,
    /// Gruppi con impostazioni proprie; quelli assenti: curva di partenza (piatta), zona libera.
    pub groups: Vec<(Group, GroupSettings)>,
    /// Stessa curva (quella dei frontali) per tutte le casse principali (`same`).
    pub same_for_mains: bool,
    /// Peso del punto principale (il primo) nella media.
    pub first_weight: f64,
    /// Finestra variabile (FDW) dove c'è la risposta all'impulso.
    pub fdw: bool,
    pub intensity: Intensity,
    /// Aumento e taglio massimi dell'EQ (dB).
    pub max_boost: f64,
    pub max_cut: f64,
    /// Livello del sub sopra le casse (dB; +10 come il canale LFE, vedi
    /// [`BassManagement::sub_gain_db`]).
    pub sub_offset: f64,
    /// Stessi filtri per L e R (`linkLR`).
    pub link_lr: bool,
    /// Solo con l'EQ di ACT e `link_lr` spento: stessi filtri per L e R sopra questa frequenza
    /// (Hz), filtri propri sotto (i modi della stanza sono diversi per ogni cassa, l'immagine
    /// stereo vuole L e R uguali dove la fase fra i due conta). Predefinito 300 Hz.
    pub link_above: Option<f64>,
    /// Ritocco a mano del sub: ritardo in più (ms) e polarità invertita rispetto al calcolo.
    pub sub_nudge_ms: f64,
    pub sub_flip: bool,
    /// Canali esclusi dal calcolo.
    pub exclude: Vec<Ch>,
    /// Metodo dell'EQ.
    pub eq: EqMethod,
    /// Le misure hanno la calibrazione del microfono (con l'EQ di ACT: senza, niente aumenti
    /// sopra 8 kHz e correzione fino a 16 kHz).
    pub mic_calibrated: bool,
    /// Curva riferita al suono diretto: sopra la transizione ([`DIRECT_FROM`]–[`DIRECT_TO`] Hz)
    /// la curva obiettivo vale per il suono diretto della cassa (finestra di
    /// [`crate::fdw::DIRECT_CYCLES`] cicli), non per la risposta in stanza. In pratica alla curva
    /// si somma la differenza stanza − diretto misurata (andamento a un'ottava, media dei punti e
    /// dei canali del gruppo); sotto la transizione resta la curva in stanza. Serve la risposta
    /// all'impulso; senza, avviso e curva in stanza.
    pub direct: bool,
    /// Quantità della correzione di Drizza (% mostrato, 0–150; 100 predefinito).
    pub drizza_amount: f64,
    /// Campane per canale, al massimo (12 come RoomCurve). Con L e R uguali sopra `link_above`
    /// le comuni sono al massimo la metà e contano nel totale di ogni canale.
    pub max_filters: usize,
}

/// Valore di una curva della griglia (1/48 di ottava da 20 Hz) alla frequenza `f`, interpolato in
/// ottave.
fn on_grid_at(v: &[f64], f: f64) -> f64 {
    let x = (48.0 * (f / 20.0).log2()).clamp(0.0, (v.len() - 1) as f64);
    let i = (x.floor() as usize).min(v.len() - 2);
    let t = x - i as f64;
    v[i] * (1.0 - t) + v[i + 1] * t
}

/// Sostituisce l'EQ delle casse con quella di Drizza (vedi [`EqMethod::Drizza`]). Potenza alla
/// frequenza di una sonda = media in potenza dei punti (pesi uguali: il microfono di Drizza si
/// muove in modo uniforme), risposta misurata rispetto all'obiettivo del canale (con la piatta è
/// esattamente Drizza; con le altre curve la correzione va verso la curva).
fn drizza_twin(channels: &mut [ChannelResult], pts: &[&Position], s: &Settings) {
    use crate::drizza;
    let fs = s.fs;
    let power = |r: &ChannelResult, f: f64| -> f64 {
        let t = on_grid_at(&r.target, f);
        let ms: Vec<&ChannelMeas> = pts.iter().filter_map(|p| p.get(r.ch)).collect();
        ms.iter()
            .map(|m| 10f64.powf((on_grid_at(&m.mag, f) - t) / 10.0))
            .sum::<f64>()
            / ms.len().max(1) as f64
    };
    let mains: Vec<usize> = (0..channels.len()).filter(|&i| !channels[i].ch.is_sub()).collect();
    let twins: Vec<drizza::Channel> = if s.link_lr {
        // le casse suonano insieme (rumori indipendenti): somma delle potenze
        let all: Vec<&ChannelResult> = mains.iter().map(|&i| &channels[i]).collect();
        let t = drizza::Channel::new(|f| all.iter().map(|r| power(r, f)).sum::<f64>() / all.len() as f64, fs);
        vec![t; mains.len()]
    } else {
        mains
            .iter()
            .map(|&i| drizza::Channel::new(|f| power(&channels[i], f), fs))
            .collect()
    };
    let scale = drizza::amount_scale(s.drizza_amount);
    let top = drizza::effective_high(fs);
    let g = grid();
    for (&i, t) in mains.iter().zip(&twins) {
        let r = &mut channels[i];
        r.filters = drizza::filters(&t.gains, scale, fs);
        r.trim_db = t.auto_gain_db * scale;
        r.delay_ms = 0.0;
        r.dist_cm = None;
        r.invert = false;
        r.linked = s.link_lr;
        let eq = peq_response(&r.filters, g, fs);
        r.predicted = r.smoothed.iter().zip(&eq).map(|(a, e)| a + e).collect();
        // obiettivo al livello medio della risposta corretta nella zona (Drizza porta ogni banda
        // alla media delle bande)
        let (mut d, mut n) = (0.0, 0.0f64);
        for (k, &f) in g.iter().enumerate() {
            if (drizza::LOW_HZ..=top).contains(&f) {
                d += r.predicted[k] - r.target[k];
                n += 1.0;
            }
        }
        let off = d / n.max(1.0);
        r.target.iter_mut().for_each(|x| *x += off);
        r.range = (drizza::LOW_HZ, top);
    }
    for r in channels.iter_mut().filter(|r| r.ch.is_sub()) {
        r.filters.clear();
        r.predicted = r.smoothed.clone();
    }
}

/// Transizione della curva riferita al suono diretto (Hz): sotto [`DIRECT_FROM`] in stanza, sopra
/// [`DIRECT_TO`] sul suono diretto, raccordo in ottave. La differenza stanza − diretto vale 0 nella
/// banda [`DIRECT_TO`]·(0,8…1,26), così il livello resta quello della curva in stanza.
pub const DIRECT_FROM: f64 = 200.0;
pub const DIRECT_TO: f64 = 500.0;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            layout: Layout::Stereo,
            fs: 48000.0,
            bm: BassManagement {
                on: true,
                ..Default::default()
            },
            groups: Vec::new(),
            same_for_mains: true,
            first_weight: 2.0,
            fdw: true,
            intensity: Intensity::Normal,
            max_boost: 3.0,
            max_cut: 12.0,
            max_filters: 12,
            sub_offset: 10.0,
            link_lr: false,
            link_above: Some(300.0),
            sub_nudge_ms: 0.0,
            sub_flip: false,
            exclude: Vec::new(),
            eq: EqMethod::Act,
            mic_calibrated: false,
            direct: false,
            drizza_amount: crate::drizza::DEFAULT_AMOUNT,
        }
    }
}

impl Settings {
    /// Casse principali dell'impianto, tolte quelle escluse (anche se non misurate: `chans()`).
    fn mains(&self) -> Vec<Ch> {
        self.layout
            .channels()
            .iter()
            .copied()
            .filter(|k| !k.is_sub() && !self.exclude.contains(k))
            .collect()
    }

    pub fn group(&self, g: Group) -> GroupSettings {
        self.groups
            .iter()
            .find(|(x, _)| *x == g)
            .map(|(_, s)| s.clone())
            .unwrap_or_default()
    }

    /// Gruppo della curva di un canale (`tg`): con `same_for_mains` i frontali per tutte le
    /// casse principali.
    pub fn curve_group(&self, c: Ch) -> Group {
        if self.same_for_mains && !c.is_sub() {
            Group::Front
        } else {
            c.group()
        }
    }

    /// Zona di correzione (`rangeFor`): limiti a mano del gruppo del canale, altrimenti dagli
    /// incroci.
    fn range_for(&self, c: Ch) -> (f64, f64, bool) {
        let o = self.group(c.group());
        let mains = self.mains();
        if o.lo.is_some() || o.hi.is_some() {
            let (dlo, dhi) = if c.is_sub() {
                (15.0, self.bm.sub_top(&mains, self.layout))
            } else {
                (20.0, 20000.0)
            };
            return (o.lo.unwrap_or(dlo), o.hi.unwrap_or(dhi), true);
        }
        let (lo, hi) = self.bm.eq_range(c, &mains, self.layout);
        (lo, hi, false)
    }
}

/// Risultato di un canale.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelResult {
    pub ch: Ch,
    /// Correzione di livello (dB, al decimo).
    pub trim_db: f64,
    /// Ritardo (ms, al centesimo).
    pub delay_ms: f64,
    /// Distanza in più rispetto alla cassa più lontana (cm; negativa = più vicina).
    pub dist_cm: Option<f64>,
    /// Polarità invertita (solo il sub, dall'allineamento).
    pub invert: bool,
    /// Campane dell'EQ.
    pub filters: Vec<Filter>,
    /// Media dei punti smussata a 1/12 di ottava (per i grafici).
    pub meas: Vec<f64>,
    /// Minimo e massimo fra i punti (1/6 di ottava), se i punti sono più di uno.
    pub spread: Option<(Vec<f64>, Vec<f64>)>,
    /// Obiettivo al livello della misura, misura smussata e prevista con l'EQ.
    pub target: Vec<f64>,
    pub smoothed: Vec<f64>,
    pub predicted: Vec<f64>,
    /// Zona corretta (Hz).
    pub range: (f64, f64),
    /// Rapporto segnale/rumore peggiore fra i punti (dB).
    pub snr: f64,
    /// Gruppo della curva usata.
    pub group: Group,
    /// EQ calcolata su L e R insieme.
    pub linked: bool,
    /// Con la curva riferita al suono diretto: suono diretto stimato (media dei punti, 1/6 di
    /// ottava), allo stesso livello di `smoothed` fra 500 e 2000 Hz; vale sopra [`DIRECT_FROM`].
    pub direct: Option<Vec<f64>>,
}

impl ChannelResult {
    /// Correzione dell'EQ (dB sulla griglia).
    pub fn correction(&self) -> Vec<f64> {
        self.predicted.iter().zip(&self.smoothed).map(|(p, s)| p - s).collect()
    }
}

/// Avviso per l'utente.
#[derive(Clone, Debug, PartialEq)]
pub enum Warning {
    /// Sopra i 3 kHz la cassa è più bassa delle altre di circa `db` dB (tweeter, cavi,
    /// impostazioni): l'EQ può alzarla al massimo di `max_boost`.
    HighsLow { ch: Ch, db: f64 },
    /// Sopra i 3 kHz la cassa è più alta delle altre di circa `db` dB.
    HighsHigh { ch: Ch, db: f64 },
    /// Cassa che sembra collegata al contrario.
    Polarity(PolarityFlag),
    /// Curva riferita al suono diretto chiesta, ma senza risposte all'impulso per questo gruppo:
    /// usata la curva in stanza.
    NoDirect(Group),
}

/// Risultato del calcolo.
#[derive(Clone, Debug, PartialEq)]
pub struct Calibration {
    pub channels: Vec<ChannelResult>,
    /// Allineamento del sub (ritardo relativo ai frontali, già con il ritocco a mano).
    pub sub: Option<SubAlign>,
    /// Incrocio consigliato per gruppo, con la valutazione se c'è il sub.
    pub xover: Vec<(Group, f64, Option<XoScore>)>,
    pub polarity: Vec<PolarityFlag>,
    pub warnings: Vec<Warning>,
    /// Curve obiettivo usate (anche quelle automatiche, calcolate).
    pub targets: Vec<(Group, Target)>,
}

impl Calibration {
    pub fn channel(&self, c: Ch) -> Option<&ChannelResult> {
        self.channels.iter().find(|r| r.ch == c)
    }
}

/// Calcola la correzione (vedi la descrizione del modulo). `None` senza misure.
pub fn compute(positions: &[Option<Position>], s: &Settings) -> Option<Calibration> {
    let fs = s.fs;
    let present = || {
        positions
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().map(|p| (i, p)))
    };
    let chs: Vec<Ch> = s
        .layout
        .channels()
        .iter()
        .copied()
        .filter(|c| !s.exclude.contains(c) && present().any(|(_, p)| p.get(*c).is_some()))
        .collect();
    if chs.is_empty() {
        return None;
    }
    let w_of = |i: usize| if i == 0 { s.first_weight } else { 1.0 };

    // 1) curve obiettivo dei gruppi
    let mut targets: Vec<(Group, Target)> = Vec::new();
    for g in Group::ALL {
        let gs = s.group(g);
        let t = match gs.curve {
            Curve::Fixed(t) => t,
            Curve::Auto if g == Group::Sub => {
                let mut p: Vec<(f64, f64)> = Target::preset("auto").pts().iter().take(6).copied().collect();
                p.push((20000.0, 0.0));
                Target::new(p)
            }
            Curve::Auto => {
                let ks: Vec<Ch> = if g == Group::Front && s.same_for_mains {
                    chs.iter().copied().filter(|k| !k.is_sub()).collect()
                } else {
                    chs.iter().copied().filter(|k| k.group() == g).collect()
                };
                let rows: Vec<&[f64]> = present()
                    .flat_map(|(_, p)| {
                        ks.iter()
                            .filter(|k| !k.is_sub())
                            .filter_map(|k| p.get(*k))
                            .map(|m| &m.mag[..])
                    })
                    .collect();
                auto_target(&rows)
            }
        };
        targets.push((g, t));
    }
    // 1b) curva riferita al suono diretto
    let mut direct: [Option<Vec<f64>>; MAX_CH] = Default::default();
    let mut warnings: Vec<Warning> = Vec::new();
    if s.direct {
        let n = grid().len();
        // per canale: media pesata (dB) di stanza − diretto (a un'ottava) e del diretto
        let mut diff: [Option<Vec<f64>>; MAX_CH] = Default::default();
        for &k in chs.iter().filter(|k| !k.is_sub()) {
            let (mut dd, mut dx, mut wsum) = (vec![0.0; n], vec![0.0; n], 0.0);
            for (i, p) in present() {
                let Some(ir) = p.get(k).and_then(|m| m.ir.as_ref()) else {
                    continue;
                };
                let x = direct_and_room(ir, fs);
                let (rs, ds) = (smooth(&x.room, 1.0), smooth(&x.direct, 1.0));
                let w = w_of(i);
                for j in 0..n {
                    dd[j] += w * (rs[j] - ds[j]);
                    dx[j] += w * x.direct[j];
                }
                wsum += w;
            }
            if wsum > 0.0 {
                diff[k.index()] = Some(dd.iter().map(|v| v / wsum).collect());
                direct[k.index()] = Some(smooth(&dx.iter().map(|v| v / wsum).collect::<Vec<_>>(), 6.0));
            }
        }
        let g = grid();
        for (grp, t) in targets.iter_mut() {
            if *grp == Group::Sub {
                continue;
            }
            let ks: Vec<Ch> = chs
                .iter()
                .copied()
                .filter(|k| !k.is_sub() && s.curve_group(*k) == *grp)
                .collect();
            if ks.is_empty() {
                continue;
            }
            let ds: Vec<&Vec<f64>> = ks.iter().filter_map(|k| diff[k.index()].as_ref()).collect();
            if ds.is_empty() {
                warnings.push(Warning::NoDirect(*grp));
                continue;
            }
            let d: Vec<f64> = (0..n)
                .map(|j| ds.iter().map(|v| v[j]).sum::<f64>() / ds.len() as f64)
                .collect();
            let anchor = band_mean(&d, DIRECT_TO * 0.8, DIRECT_TO * 1.26);
            let base = t.on_grid();
            let pts: Vec<(f64, f64)> = g
                .iter()
                .enumerate()
                .map(|(j, &f)| {
                    let w = ((f / DIRECT_FROM).log2() / (DIRECT_TO / DIRECT_FROM).log2()).clamp(0.0, 1.0);
                    (f, base[j] + w * (d[j] - anchor))
                })
                .collect();
            *t = Target::new(pts);
        }
    }
    let tg = |c: Ch| -> &Target {
        let g = s.curve_group(c);
        &targets.iter().find(|(x, _)| *x == g).unwrap().1
    };

    // 2) medie
    let mut avg: [Vec<f64>; MAX_CH] = Default::default();
    let mut sm: [Vec<f64>; MAX_CH] = Default::default();
    for &k in &chs {
        let mut list: Vec<Vec<f64>> = Vec::new();
        let mut w = Vec::new();
        let mut main = usize::MAX;
        for (i, p) in present() {
            if let Some(m) = p.get(k) {
                if i == 0 {
                    main = list.len();
                }
                list.push(if k.is_sub() {
                    m.mag.clone()
                } else {
                    fdw_mag(m, fs, s.fdw)
                });
                w.push(w_of(i));
            }
        }
        let refs: Vec<&[f64]> = list.iter().map(|v| &v[..]).collect();
        avg[k.index()] = average_w(&refs, &w, main);
        sm[k.index()] = smooth(&avg[k.index()], 3.0);
    }

    // 3) livelli e ritardi
    let lvl = |k: Ch| channel_level(&sm[k.index()], tg(k), k.is_sub());
    let mains: Vec<Ch> = chs.iter().copied().filter(|k| !k.is_sub()).collect();
    let reference = mains.iter().map(|&k| lvl(k)).sum::<f64>() / mains.len().max(1) as f64;
    let p0 = present().next().map(|(_, p)| p).unwrap();
    let arrivals: Vec<Option<f64>> = chs.iter().map(|&k| p0.get(k).and_then(|m| m.arrival)).collect();
    let is_main: Vec<bool> = chs.iter().map(|k| !k.is_sub()).collect();
    let (d, dist) = arrival_delays(&arrivals, &is_main);
    let mut delay = [0.0; MAX_CH];
    let mut dist_cm: [Option<f64>; MAX_CH] = [None; MAX_CH];
    for (j, &k) in chs.iter().enumerate() {
        delay[k.index()] = d[j];
        dist_cm[k.index()] = dist[j];
    }

    // 4) sub con le casse frontali (e il centrale), su tutti i punti
    let mut sub: Option<SubAlign> = None;
    if chs.contains(&Ch::Lfe) && p0.get(Ch::Lfe).is_some() && p0.get(Ch::L).is_some() {
        let (xover, bass_management) = match s.bm.xover_for(Ch::L, s.layout) {
            Crossover::Hz(x) => (x, true),
            Crossover::Large => (90.0, false),
        };
        let mut list = Vec::new();
        for (i, p) in present() {
            let Some(sb) = p.get(Ch::Lfe) else { continue };
            for k in [Ch::L, Ch::R, Ch::C] {
                if let (Some(m), true) = (p.get(k), chs.contains(&k)) {
                    list.push(SubPair {
                        main: ReIm::new(&m.re, &m.im),
                        sub: ReIm::new(&sb.re, &sb.im),
                        w: w_of(i),
                        shift_ms: delay[k.index()] - delay[0],
                    });
                }
            }
        }
        let mut r = align_sub_multi(
            &list,
            &SubAlignOpts {
                fs,
                xover,
                bass_management,
            },
        );
        r.delay_ms += s.sub_nudge_ms;
        r.invert ^= s.sub_flip;
        delay[Ch::Lfe.index()] = delay[0] + r.delay_ms;
        let mn = chs.iter().map(|k| delay[k.index()]).fold(f64::INFINITY, f64::min);
        if mn < 0.0 {
            for k in &chs {
                delay[k.index()] -= mn;
            }
        }
        sub = Some(r);
    }

    // 5) EQ
    let it = s.intensity;
    let sub_top = s.bm.sub_top(&s.mains(), s.layout);
    let peq_opts = |c: Ch, is_sub: bool| {
        let (fmin, fmax, fixed) = s.range_for(c);
        AutoPeqOpts {
            fs,
            // con Drizza le campane le mette drizza_twin: qui servono solo curva e obiettivo
            max_filters: if s.eq == EqMethod::Drizza { 0 } else { s.max_filters },
            max_boost: s.max_boost + it.extra_boost(),
            max_cut: s.max_cut + it.extra_cut(),
            is_sub,
            fmin,
            fmax,
            fixed_range: fixed,
            sub_max: sub_top,
            tol: 1.0,
        }
    };
    let eq_opts = |c: Ch, is_sub: bool| {
        let (fmin, fmax, fixed) = s.range_for(c);
        EqOpts {
            fs,
            max_filters: s.max_filters,
            max_boost: s.max_boost + it.extra_boost(),
            max_cut: s.max_cut + it.extra_cut(),
            is_sub,
            fmin,
            fmax,
            fixed_range: fixed,
            sub_max: sub_top,
            mic_calibrated: s.mic_calibrated,
            ..Default::default()
        }
    };
    // punti di un canale per l'EQ di ACT (con la FDW, come la media), spostati di `shift` dB
    let eq_data = |k: Ch, shift: f64| -> EqData {
        let (mut mags, mut noises, mut w, mut main) = (Vec::new(), Vec::new(), Vec::new(), 0);
        for (i, p) in present() {
            if let Some(m) = p.get(k) {
                if i == 0 {
                    main = mags.len();
                }
                let mut v = if k.is_sub() {
                    m.mag.clone()
                } else {
                    fdw_mag(m, fs, s.fdw)
                };
                if it.k() < 1.0 && !k.is_sub() {
                    v = soften(&v, tg(k), it.k());
                }
                v.iter_mut().for_each(|x| *x += shift);
                mags.push(v);
                noises.push(m.noise.iter().map(|x| x + shift).collect());
                w.push(w_of(i));
            }
        }
        (mags, noises, w, main)
    };
    // con l'EQ di ACT le campane possono spostare il livello medio
    // nella banda dei livelli: il livello del canale ne tiene conto
    let eq_shift = |f: &[Filter], is_sub: bool| {
        if s.eq != EqMethod::Act || f.is_empty() {
            return 0.0;
        }
        let e = peq_response(f, grid(), fs);
        if is_sub {
            band_mean(&e, 35.0, 80.0)
        } else {
            band_mean(&e, 500.0, 2000.0)
        }
    };
    let snr_of = |k: Ch| {
        present()
            .filter_map(|(_, p)| p.get(k))
            .map(|m| m.snr)
            .fold(f64::INFINITY, f64::min)
    };
    let spread_of = |k: Ch| {
        let l: Vec<&[f64]> = present().filter_map(|(_, p)| p.get(k)).map(|m| &m.mag[..]).collect();
        (l.len() > 1).then(|| spread(&l, 6.0))
    };
    let link = s.link_lr && chs.contains(&Ch::L) && chs.contains(&Ch::R);
    let mut link_res: Option<AutoPeq> = None;
    // L e R uguali sopra `link_above`: campane comuni (al massimo metà di `max_filters`) calcolate su
    // tutti i punti dei due canali, solo sopra la frequenza; poi per canale le sue sotto, fino al
    // totale `max_filters`. Su una
    // stanza vera (9 punti), rispetto ai canali separati: scarto nei punti lasciati fuori 2,19/2,34 → 2,06/2,32 dB,
    // fase fra le EQ di L e R sopra 1 kHz al massimo 2° invece di 11°.
    let half_link = s
        .link_above
        .filter(|_| !link && s.eq == EqMethod::Act && chs.contains(&Ch::L) && chs.contains(&Ch::R));
    let shared: Option<(AutoPeq, Vec<f64>)> = half_link.map(|x| {
        let (l0, l1) = (lvl(Ch::L), lvl(Ch::R));
        let mid = (l0 + l1) / 2.0;
        let (dl, dr) = (eq_data(Ch::L, mid - l0), eq_data(Ch::R, mid - l1));
        let mut pts = eq_points(&dl);
        pts.extend(eq_points(&dr));
        let mut o = eq_opts(Ch::L, false);
        o.fmin = o.fmin.max(x);
        o.max_filters /= 2;
        let r = auto_eq(&pts, dl.3, tg(Ch::L), &o);
        let curve = peq_response(&r.filters, grid(), fs);
        (r, curve)
    });
    let mut channels = Vec::new();
    for &k in &chs {
        let ki = k.index();
        if link && (k == Ch::L || k == Ch::R) {
            let t0 = tg(Ch::L);
            if link_res.is_none() && s.eq == EqMethod::Act {
                // stessi filtri: tutti i punti di L e R insieme, portati allo stesso livello
                let (l0, l1) = (lvl(Ch::L), lvl(Ch::R));
                let mid = (l0 + l1) / 2.0;
                let (dl, dr) = (eq_data(Ch::L, mid - l0), eq_data(Ch::R, mid - l1));
                let mut pts = eq_points(&dl);
                pts.extend(eq_points(&dr));
                link_res = Some(auto_eq(&pts, dl.3, t0, &eq_opts(Ch::L, false)));
            }
            if link_res.is_none() {
                let (l0, l1) = (lvl(Ch::L), lvl(Ch::R));
                let mut lr: Vec<f64> = avg[0]
                    .iter()
                    .zip(&avg[1])
                    .map(|(a, b)| ((a - l0) + (b - l1)) / 2.0 + (l0 + l1) / 2.0)
                    .collect();
                if it.k() < 1.0 {
                    lr = soften(&lr, t0, it.k());
                }
                link_res = Some(auto_peq(&lr, t0, &peq_opts(Ch::L, false)));
            }
            let lres = link_res.as_ref().unwrap();
            let own = if it.k() < 1.0 {
                soften(&avg[ki], t0, it.k())
            } else {
                avg[ki].clone()
            };
            let smk = if s.eq == EqMethod::Act {
                let d = eq_data(k, 0.0);
                mean_curve(&eq_points(&d), d.3).0
            } else {
                smooth_hf(&own, 6.0)
            };
            let dd = band_mean(&smk, 300.0, 2000.0) - band_mean(&lres.smoothed, 300.0, 2000.0);
            let predicted = smk
                .iter()
                .zip(lres.predicted.iter().zip(&lres.smoothed))
                .map(|(a, (p, q))| a + p - q)
                .collect();
            let dk = align_direct(&direct[ki], &smk);
            channels.push(ChannelResult {
                ch: k,
                trim_db: js_round((reference - lvl(k) - eq_shift(&lres.filters, false)).clamp(-15.0, 15.0) * 10.0)
                    / 10.0,
                delay_ms: js_round(delay[ki] * 100.0) / 100.0,
                dist_cm: dist_cm[ki],
                invert: false,
                filters: lres.filters.clone(),
                meas: smooth(&avg[ki], 12.0),
                spread: spread_of(k),
                target: lres.target.iter().map(|v| v + dd).collect(),
                smoothed: smk,
                predicted,
                range: lres.range,
                snr: snr_of(k),
                group: s.curve_group(k),
                linked: true,
                direct: dk,
            });
            continue;
        }
        let is_sub = k.is_sub();
        let base = if is_sub { reference + s.sub_offset } else { reference };
        let trim = (base - lvl(k)).clamp(-15.0, 15.0);
        let res = if let (Some((sh, curve)), Some(x), Ch::L | Ch::R) = (&shared, half_link, k) {
            let d = eq_data(k, 0.0);
            let mut o = eq_opts(k, false);
            o.max_filters = o.max_filters.saturating_sub(sh.filters.len());
            let mut r = auto_eq_on(&eq_points(&d), d.3, tg(k), &o, Some(curve), Some(x));
            let mut f = sh.filters.clone();
            f.append(&mut r.filters);
            r.filters = f;
            r
        } else if s.eq == EqMethod::Act {
            let d = eq_data(k, 0.0);
            auto_eq(&eq_points(&d), d.3, tg(k), &eq_opts(k, is_sub))
        } else {
            if it.k() < 1.0 && !is_sub {
                avg[ki] = soften(&avg[ki], tg(k), it.k());
            }
            auto_peq(&avg[ki], tg(k), &peq_opts(k, is_sub))
        };
        let dk = align_direct(&direct[ki], &res.smoothed);
        channels.push(ChannelResult {
            ch: k,
            trim_db: js_round((trim - eq_shift(&res.filters, is_sub)).clamp(-15.0, 15.0) * 10.0) / 10.0,
            delay_ms: js_round(delay[ki] * 100.0) / 100.0,
            dist_cm: dist_cm[ki],
            invert: is_sub && sub.is_some_and(|x| x.invert),
            filters: res.filters,
            meas: smooth(&avg[ki], 12.0),
            spread: spread_of(k),
            target: res.target,
            smoothed: res.smoothed,
            predicted: res.predicted,
            range: res.range,
            snr: snr_of(k),
            group: s.curve_group(k),
            linked: false,
            direct: dk,
        });
    }

    // 5b) gemello di Drizza: al posto dell'EQ di ACT le 16 bande di Drizza, senza livelli né ritardi
    if s.eq == EqMethod::Drizza {
        let pts: Vec<&Position> = present().map(|(_, p)| p).collect();
        drizza_twin(&mut channels, &pts, s);
    }

    // 6) incroci: consigliato dove la cassa scende di 6 dB, poi scelto sulla somma con il sub
    let mut xover: Vec<(Group, f64, Option<XoScore>)> = Vec::new();
    for &k in &mains {
        let rec = recommend_xover(&sm[k.index()]);
        match xover.iter_mut().find(|x| x.0 == k.group()) {
            Some(x) => x.1 = x.1.max(rec),
            None => xover.push((k.group(), rec, None)),
        }
    }
    if chs.contains(&Ch::Lfe) && s.layout != Layout::Stereo {
        let inv = sub.is_some_and(|x| x.invert);
        for x in xover.iter_mut() {
            let ks2: Vec<Ch> = mains.iter().copied().filter(|k| k.group() == x.0).collect();
            let mut list = Vec::new();
            for (i, p) in present() {
                let Some(sb) = p.get(Ch::Lfe) else { continue };
                for &k in &ks2 {
                    if let Some(m) = p.get(k) {
                        list.push(XoPair {
                            main: ReIm::new(&m.re, &m.im),
                            sub: ReIm::new(&sb.re, &sb.im),
                            w: w_of(i),
                            main_ms: delay[k.index()],
                            sub_ms: delay[Ch::Lfe.index()],
                        });
                    }
                }
            }
            if list.is_empty() {
                continue;
            }
            if let Some((f, sc)) = choose_xover(&list, x.1, fs, inv) {
                x.1 = f;
                x.2 = Some(sc);
            }
        }
    }

    // polarità e avvisi
    let pos_irs: Vec<Vec<(usize, &[f32])>> = present()
        .map(|(_, p)| {
            mains
                .iter()
                .filter_map(|&k| p.get(k).and_then(|m| m.ir.as_deref()).map(|ir| (k.index(), ir)))
                .collect()
        })
        .collect();
    let polarity = polarity_check(&pos_irs, fs);
    if mains.len() >= 3 {
        let d: Vec<f64> = mains
            .iter()
            .map(|k| band_mean(&sm[k.index()], 3000.0, 12000.0) - band_mean(&sm[k.index()], 300.0, 2000.0))
            .collect();
        let mut v = d.clone();
        v.sort_by(f64::total_cmp);
        let med = v[v.len() / 2];
        for (j, &k) in mains.iter().enumerate() {
            let x = d[j] - med;
            if x < -6.0 {
                warnings.push(Warning::HighsLow {
                    ch: k,
                    db: js_round(-x),
                });
            } else if x > 6.0 {
                warnings.push(Warning::HighsHigh { ch: k, db: js_round(x) });
            }
        }
    }
    warnings.extend(polarity.iter().copied().map(Warning::Polarity));
    Some(Calibration {
        channels,
        sub,
        xover,
        polarity,
        warnings,
        targets,
    })
}

/// Punti di un canale per l'EQ di ACT: moduli, rumori, pesi, indice del punto principale.
type EqData = (Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<f64>, usize);

fn eq_points(d: &EqData) -> Vec<EqPoint<'_>> {
    d.0.iter()
        .zip(&d.1)
        .zip(&d.2)
        .map(|((m, nz), &weight)| EqPoint {
            mag: m,
            noise: nz,
            weight,
        })
        .collect()
}

/// Suono diretto spostato al livello di `smoothed` fra 500 e 2000 Hz.
fn align_direct(d: &Option<Vec<f64>>, smoothed: &[f64]) -> Option<Vec<f64>> {
    d.as_ref().map(|d| {
        let off = band_mean(smoothed, 500.0, 2000.0) - band_mean(d, 500.0, 2000.0);
        d.iter().map(|v| v + off).collect()
    })
}

/// Modulo con la finestra variabile (`fdwMag`): misura + differenza FDW se c'è la risposta
/// all'impulso.
fn fdw_mag(m: &ChannelMeas, fs: f64, on: bool) -> Vec<f64> {
    match (&m.ir, on) {
        (Some(ir), true) => m.mag.iter().zip(fdw_delta(ir, fs)).map(|(a, b)| a + b).collect(),
        _ => m.mag.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::Kind;

    /// Misura sintetica: risposta di una serie di filtri (modulo, re/im con ritardo), arrivo in s.
    fn meas(filters: &[Filter], arrival: f64, gain_db: f64) -> ChannelMeas {
        let fs = 48000.0;
        let mag: Vec<f64> = peq_response(filters, grid(), fs).iter().map(|v| v + gain_db).collect();
        let (re, im) = grid()
            .iter()
            .zip(&mag)
            .map(|(&f, m)| {
                let a = 10f64.powf(m / 20.0);
                let ph = -2.0 * std::f64::consts::PI * f * arrival;
                (a * ph.cos(), a * ph.sin())
            })
            .unzip();
        ChannelMeas {
            mag,
            re,
            im,
            arrival: Some(arrival),
            snr: 40.0,
            ir: None,
            noise: Vec::new(),
        }
    }

    #[test]
    fn stereo_con_una_risonanza() {
        let res = [Filter::peak(63.0, 5.0, 8.0)];
        let mut pos = Vec::new();
        for i in 0..3 {
            let mut p = Position::default();
            p.set(Ch::L, meas(&res, 0.0100 + i as f64 * 1e-4, 2.0));
            p.set(Ch::R, meas(&res, 0.0085, 0.0));
            pos.push(Some(p));
        }
        pos.insert(1, None); // un punto non misurato
        let r = compute(&pos, &Settings::default()).unwrap();
        let (l, rr) = (r.channel(Ch::L).unwrap(), r.channel(Ch::R).unwrap());
        // livelli: L 2 dB più forte, si portano alla media (±1 dB)
        assert!(
            (l.trim_db + 1.0).abs() < 0.11 && (rr.trim_db - 1.0).abs() < 0.11,
            "{} {}",
            l.trim_db,
            rr.trim_db
        );
        // ritardi dal punto principale: R arriva 1,5 ms prima, si ritarda; 1,5 ms = 51 cm
        assert_eq!((l.delay_ms, rr.delay_ms), (0.0, 1.5));
        assert_eq!(rr.dist_cm, Some(-51.0));
        // la risonanza a 63 Hz viene tagliata
        let f = l
            .filters
            .iter()
            .find(|f| (55.0..72.0).contains(&f.f))
            .expect("campana a 63 Hz");
        assert!(f.kind == Kind::Peaking && f.g < -5.0);
        assert!(r.sub.is_none() && r.warnings.is_empty() && r.polarity.is_empty());
        assert_eq!(r.xover.len(), 1);
        // L e R insieme: stessi filtri
        let s = Settings {
            link_lr: true,
            ..Default::default()
        };
        let r = compute(&pos, &s).unwrap();
        assert_eq!(r.channel(Ch::L).unwrap().filters, r.channel(Ch::R).unwrap().filters);
    }

    #[test]
    fn curva_sul_suono_diretto() {
        // diretto + riflessione tardiva (25 ms) con pochi alti (media su 8 campioni): in stanza
        // c'è più energia in basso che nel diretto, quindi la curva in stanza deve scendere sopra
        // la transizione; sotto 200 Hz resta quella di partenza
        let mut ir = vec![0f32; 19200];
        ir[960] = 1.0;
        for j in 0..8 {
            ir[960 + 1200 + j] = 0.9 / 8.0;
        }
        let mut pos = Vec::new();
        for _ in 0..2 {
            let mut p = Position::default();
            for c in [Ch::L, Ch::R] {
                let mut m = meas(&[], 0.02, 0.0);
                m.ir = Some(ir.clone());
                p.set(c, m);
            }
            pos.push(Some(p));
        }
        let s = Settings {
            direct: true,
            ..Default::default()
        };
        let r = compute(&pos, &s).unwrap();
        let t = &r.targets.iter().find(|(g, _)| *g == Group::Front).unwrap().1;
        assert_eq!((t.at(30.0), t.at(150.0)), (0.0, 0.0));
        assert!(t.at(500.0).abs() < 0.3, "500 Hz {}", t.at(500.0));
        assert!(t.at(5000.0) < -1.0, "5 kHz {}", t.at(5000.0));
        assert!(r.warnings.is_empty());
        let l = r.channel(Ch::L).unwrap();
        assert!(l.direct.is_some());
        // senza risposte all'impulso: avviso e curva in stanza
        for p in pos.iter_mut().flatten() {
            for c in [Ch::L, Ch::R] {
                let mut m = p.get(c).unwrap().clone();
                m.ir = None;
                p.set(c, m);
            }
        }
        let r = compute(&pos, &s).unwrap();
        assert_eq!(r.warnings, vec![Warning::NoDirect(Group::Front)]);
        assert!(r.channel(Ch::L).unwrap().direct.is_none());
        let flat = compute(&pos, &Settings::default()).unwrap();
        assert_eq!(r.channel(Ch::L).unwrap().filters, flat.channel(Ch::L).unwrap().filters);
    }

    #[test]
    fn l_e_r_uguali_sopra_una_frequenza() {
        // modi diversi per L e R, alti un po' diversi: sopra 300 Hz stesse campane
        let mut pos = Vec::new();
        for d in [0.0, 1.5, -1.0] {
            let mut p = Position::default();
            p.set(
                Ch::L,
                meas(
                    &[Filter::peak(55.0, 6.0, 9.0), Filter::peak(2500.0, 2.0, 4.0 + d)],
                    0.010,
                    0.0,
                ),
            );
            p.set(
                Ch::R,
                meas(
                    &[Filter::peak(80.0, 6.0, 8.0), Filter::peak(2500.0, 2.0, 2.0 - d)],
                    0.010,
                    0.0,
                ),
            );
            pos.push(Some(p));
        }
        let s = Settings {
            link_above: Some(300.0),
            ..Default::default()
        };
        let r = compute(&pos, &s).unwrap();
        let (l, rr) = (r.channel(Ch::L).unwrap(), r.channel(Ch::R).unwrap());
        let hi = |c: &ChannelResult| c.filters.iter().filter(|f| f.f >= 300.0).copied().collect::<Vec<_>>();
        assert!(!hi(l).is_empty());
        assert_eq!(hi(l), hi(rr));
        // sotto: ognuno il suo modo
        assert!(
            l.filters.iter().any(|f| (f.f - 55.0).abs() < 3.0 && f.g < -5.0),
            "{:?}",
            l.filters
        );
        assert!(
            rr.filters.iter().any(|f| (f.f - 80.0).abs() < 4.0 && f.g < -5.0),
            "{:?}",
            rr.filters
        );
        assert!(l.filters.len() <= 18 && rr.filters.len() <= 18);
    }

    #[test]
    fn sub_ritardato_si_allinea() {
        // sub = casse piatte passa-basso, 3 ms più lontano: con la gestione dei bassi a 80 Hz
        // il sub si anticipa (le casse si ritardano)
        let lp = [Filter {
            on: true,
            kind: Kind::LowPass,
            f: 100.0,
            q: crate::Q_BUTTERWORTH,
            g: 0.0,
        }; 2];
        let mut p = Position::default();
        p.set(Ch::L, meas(&[], 0.010, 0.0));
        p.set(Ch::R, meas(&[], 0.010, 0.0));
        p.set(Ch::Lfe, meas(&lp, 0.013, 10.0));
        let s = Settings {
            layout: Layout::Stereo1,
            eq: EqMethod::RoomCurve,
            ..Default::default()
        };
        let pos = [Some(p)];
        let r = compute(&pos, &s).unwrap();
        let sub = r.sub.unwrap();
        assert!(sub.delay_ms < -2.0, "{sub:?}");
        let (l, lfe) = (r.channel(Ch::L).unwrap(), r.channel(Ch::Lfe).unwrap());
        assert_eq!(lfe.delay_ms, 0.0);
        assert!((l.delay_ms + sub.delay_ms).abs() < 0.011);
        // livello del sub: già +10 dB sopra le casse come da norma; resta il poco che il suo
        // passa-basso a 100 Hz toglie fra 35 e 80 Hz (dove si misura il livello)
        assert!(lfe.trim_db > 0.0 && lfe.trim_db < 1.5, "{}", lfe.trim_db);
        // con l'EQ di ACT: il livello finale fra 35 e 80 Hz (guadagno + effetto delle campane)
        // resta quello
        let ra = compute(&pos, &Settings { eq: EqMethod::Act, ..s }).unwrap();
        let la = ra.channel(Ch::Lfe).unwrap();
        let shift = band_mean(&peq_response(&la.filters, grid(), 48000.0), 35.0, 80.0);
        assert!(
            (la.trim_db + shift - lfe.trim_db).abs() < 0.1,
            "{} {shift} {:?}",
            la.trim_db,
            la.filters
        );
        assert!(la.range.1 < 130.0, "{:?}", la.range);
    }

    #[test]
    fn senza_misure_o_canali_esclusi() {
        assert!(compute(&[], &Settings::default()).is_none());
        assert!(compute(&[None, None], &Settings::default()).is_none());
        let mut p = Position::default();
        p.set(Ch::L, meas(&[], 0.01, 0.0));
        p.set(Ch::R, meas(&[], 0.01, 0.0));
        let s = Settings {
            exclude: vec![Ch::R],
            ..Default::default()
        };
        let r = compute(&[Some(p)], &s).unwrap();
        assert_eq!(r.channels.len(), 1);
        assert!(r.channels[0].spread.is_none());
    }
}
