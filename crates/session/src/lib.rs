//! Tutto quello che serve intorno alla matematica di `act-core`, senza PipeWire: i punti salvati da
//! `act-engine measure` (`CARTELLA/pK/punto.json`), il calcolo della correzione
//! (`act_core::compute`), la verifica "lascia fuori uno", il profilo per l'engine, i progetti `.actk`, le cartelle dei file e l'esportazione. Lo usano sia `act-engine`
//! sia l'interfaccia.

pub mod files;
pub mod listen;
pub mod names;
pub mod paths;
pub mod process;
pub mod project;

use act_core::compute::{Calibration, Curve, EqMethod, GroupSettings, Position, Settings, Warning, compute};
use act_core::layout::{Ch, Group, Layout};
use act_core::lingua::Testo;
use act_core::peq::Intensity;
use act_core::target::{PRESETS, Target};
use act_core::{ExportInfo, PointFile, export_all, grid, peq_response, smooth};
use act_core::{t, tr};
use act_dsp::{GraphConfig, Profile, graph_config, headroom_db};
use std::path::Path;

/// Posizione PipeWire → canale di ACT.
pub fn ch_of(pos: &str) -> Option<Ch> {
    Some(match pos {
        "FL" => Ch::L,
        "FR" => Ch::R,
        "FC" => Ch::C,
        "LFE" => Ch::Lfe,
        "SL" => Ch::Ls,
        "SR" => Ch::Rs,
        "RL" => Ch::Lr,
        "RR" => Ch::Rr,
        _ => return None,
    })
}

/// Canale di ACT → posizione PipeWire.
pub fn pos_of(c: Ch) -> &'static str {
    ["FL", "FR", "FC", "LFE", "SL", "SR", "RL", "RR"][c.index()]
}

/// Canali di ACT per i nomi delle uscite misurate. Le uscite senza una posizione (`AUX0`, `AUX1`, …:
/// profilo «Pro Audio») si prendono nell'ordine: 2 = L R, 3 = L R sub, 6 = 5.1, 8 = 7.1.
pub fn assign_channels(names: &[String]) -> Result<Vec<Ch>, String> {
    if let Some(v) = names.iter().map(|n| ch_of(n)).collect::<Option<Vec<_>>>() {
        return Ok(v);
    }
    let order: Vec<Ch> = match names.len() {
        2 => vec![Ch::L, Ch::R],
        3 => vec![Ch::L, Ch::R, Ch::Lfe],
        6 | 8 => (0..names.len()).filter_map(Ch::from_index).collect(),
        _ => Vec::new(),
    };
    if order.is_empty() || names.iter().any(|n| ch_of(n).is_some()) {
        return Err(t!(
            "canali non gestiti: {}",
            "channels not supported: {}",
            names.join(", ")
        ));
    }
    Ok(order)
}

/// Punti di una sessione, in ordine (p1, p2, …), già riportati allo stesso volume d'uscita.
#[derive(Clone, Debug)]
pub struct Points {
    pub list: Vec<(usize, PointFile)>,
    /// Avvisi trovati leggendo (punti muti, volumi compensati, …).
    pub notes: Vec<String>,
}

/// Legge un punto (`DIR/pK/punto.json`).
pub fn load_point(dir: &Path, k: usize) -> Result<PointFile, String> {
    files::load_point_file(&dir.join(format!("p{k}")).join("punto.json"))
}

/// Numeri dei punti salvati in `dir` (le cartelle `pK` con `punto.json`).
pub fn point_numbers(dir: &Path) -> Vec<usize> {
    let mut v: Vec<usize> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let k = name.strip_prefix('p')?.parse::<usize>().ok()?;
            e.path().join("punto.json").exists().then_some(k)
        })
        .collect();
    v.sort();
    v
}

/// Punti trovati nella cartella.
pub fn load_points(dir: &Path) -> Result<Points, String> {
    let mut list = Vec::new();
    for k in point_numbers(dir) {
        list.push((k, load_point(dir, k)?));
    }
    if list.is_empty() {
        return Err(t!(
            "{}: nessun punto (p1/punto.json, …)",
            "{}: no points (p1/punto.json, …)",
            dir.display()
        ));
    }
    let mut notes = Vec::new();
    same_volume(&mut list, &mut notes);
    Ok(Points { list, notes })
}

/// Riporta tutti i punti al volume d'uscita del primo che l'ha registrato (il volume del sink
/// entra nella misura: un punto fatto a volume diverso sposterebbe la media).
fn same_volume(v: &mut [(usize, PointFile)], notes: &mut Vec<String>) {
    for (k, p) in v.iter() {
        if p.mute == Some(true) {
            notes.push(t!(
                "punto {k} misurato con l'uscita muta",
                "point {k} measured with the output muted"
            ));
        }
    }
    let Some((k0, reference)) = v
        .iter()
        .find(|(_, p)| !p.volume_db.is_empty())
        .map(|(k, p)| (*k, p.volume_db.clone()))
    else {
        return;
    };
    for (k, p) in v.iter_mut() {
        if p.volume_db.is_empty() {
            notes.push(t!(
                "punto {k} senza volume d'uscita registrato: non si può controllare",
                "point {k} without a recorded output volume: it cannot be checked"
            ));
            continue;
        }
        let done = p.compensate_volume(&reference);
        if !done.is_empty() {
            let d: Vec<String> = done.iter().map(|(c, d)| format!("{c} {d:+.1} dB")).collect();
            notes.push(t!(
                "punto {k}: volume d'uscita diverso dal punto {k0}, compensato ({})",
                "point {k}: output volume different from point {k0}, compensated ({})",
                d.join(", ")
            ));
        }
    }
}

/// Impianto dai canali misurati.
pub fn layout_for(chs: &[Ch]) -> Result<Layout, String> {
    let has = |c| chs.contains(&c);
    let l = match (has(Ch::C) || has(Ch::Ls), has(Ch::Lr), has(Ch::Lfe)) {
        (false, false, false) => Layout::Stereo,
        (false, false, true) => Layout::Stereo1,
        (true, false, _) => Layout::Surround51,
        (_, true, _) => Layout::Surround71,
    };
    if !has(Ch::L) || !has(Ch::R) {
        return Err(tr!("servono almeno FL e FR", "at least FL and FR are needed").into());
    }
    Ok(l)
}

/// Curve in più rispetto a [`PRESETS`]: (id, nome, curva di base). Sono le curve di base riferite
/// al suono diretto sopra la transizione ([`Settings::direct`]).
pub const DIRECT_CURVES: [(&str, Testo, &str); 1] = [(
    "flat-direct",
    Testo("Piatta sul suono diretto", "Flat on the direct sound"),
    "flat",
)];

/// Nome mostrato di una curva (id di [`PRESETS`], di [`DIRECT_CURVES`] o "auto").
pub fn curve_name(id: &str) -> String {
    if let Some(d) = DIRECT_CURVES.iter().find(|d| d.0 == id) {
        return d.1.s().into();
    }
    PRESETS
        .iter()
        .find(|p| p.id == id)
        .map_or(id.into(), |p| p.name.s().into())
}

/// Zona di correzione di partenza (Hz).
pub const DEFAULT_RANGE: (f64, f64) = (35.0, 17000.0);
/// Campane per canale di partenza.
pub const DEFAULT_BANDS: usize = 16;

/// Scelte del calcolo.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Curva obiettivo (id di [`PRESETS`] o "auto").
    pub target: String,
    /// Zona da correggere (Hz); `None` = trovata dalle misure.
    pub range: (Option<f64>, Option<f64>),
    pub link_lr: bool,
    pub link_above: Option<f64>,
    pub intensity: Intensity,
    pub eq: EqMethod,
    pub mic_cal: bool,
    /// Quantità della correzione di Drizza (%; solo con [`EqMethod::Drizza`]).
    pub drizza_amount: f64,
    /// Campane per canale, al massimo (non con Drizza: 16 bande fisse).
    pub max_filters: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            target: act_core::target::DEFAULT_ID.into(),
            range: (Some(DEFAULT_RANGE.0), Some(DEFAULT_RANGE.1)),
            link_lr: false,
            link_above: Some(300.0),
            intensity: Intensity::Normal,
            eq: EqMethod::Act,
            mic_cal: false,
            drizza_amount: act_core::drizza::DEFAULT_AMOUNT,
            max_filters: DEFAULT_BANDS,
        }
    }
}

impl Options {
    /// Controlla che la curva obiettivo esista.
    pub fn check(&self) -> Result<(), String> {
        if self.target != "auto"
            && !PRESETS.iter().any(|p| p.id == self.target)
            && !DIRECT_CURVES.iter().any(|d| d.0 == self.target)
        {
            return Err(t!(
                "curva obiettivo sconosciuta: {}",
                "unknown target curve: {}",
                self.target
            ));
        }
        Ok(())
    }

    /// Descrizione breve (per la nota del profilo).
    pub fn describe(&self) -> String {
        if self.eq == EqMethod::Drizza {
            return t!(
                "curva {}, EQ Drizza (16 bande), quantità {:.0} %, {}",
                "curve {}, Drizza EQ (16 bands), amount {:.0} %, {}",
                self.target,
                self.drizza_amount,
                if self.link_lr {
                    tr!("un profilo per tutte le casse", "one profile for all speakers")
                } else {
                    tr!("un profilo per cassa", "one profile per speaker")
                }
            );
        }
        let mut s = t!(
            "curva {}, intensità {:?}, EQ {:?}, al massimo {} campane",
            "curve {}, intensity {:?}, EQ {:?}, at most {} bells",
            self.target,
            self.intensity,
            self.eq,
            self.max_filters
        );
        if self.range != (None, None) {
            s += &t!(", zona {:?}", ", range {:?}", self.range);
        }
        if self.link_lr {
            s += tr!(", L e R uguali", ", L and R linked");
        } else if let Some(x) = self.link_above {
            s += &t!(", L e R uguali sopra {x} Hz", ", L and R linked above {x} Hz");
        }
        s
    }
}

/// Risultato del calcolo.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub cal: Calibration,
    pub settings: Settings,
    pub layout: Layout,
    pub positions: Vec<Option<Position>>,
    pub fs: f64,
    /// Uscita misurata (nodo PipeWire).
    pub out: String,
    pub n_points: usize,
    /// Ora della misura del primo punto (s Unix).
    pub time: u64,
    pub notes: Vec<String>,
    /// Nome PipeWire dell'uscita di ogni canale misurato.
    pub names: Vec<(Ch, String)>,
}

impl Outcome {
    /// Nome dell'uscita di un canale.
    pub fn name_of(&self, c: Ch) -> &str {
        self.names.iter().find(|(x, _)| *x == c).map_or(pos_of(c), |(_, n)| n)
    }
}

/// Calcola la correzione dai punti.
pub fn calibrate(pts: &Points, o: &Options) -> Result<Outcome, String> {
    o.check()?;
    let list = &pts.list;
    let mut notes = pts.notes.clone();
    let first = &list[0].1;
    let fs = first.fs;
    if list.iter().any(|(_, p)| p.fs != fs) {
        return Err(tr!(
            "i punti hanno frequenze di campionamento diverse",
            "the points have different sample rates"
        )
        .into());
    }
    if list[0].0 != 1 {
        notes.push(t!(
            "manca il punto 1 (posto d'ascolto): pesa il doppio il punto {}",
            "point 1 (listening position) is missing: point {} counts double",
            list[0].0
        ));
    }
    let names: Vec<String> = first.channels.iter().map(|(n, _)| n.clone()).collect();
    let chs = assign_channels(&names)?;
    let layout = layout_for(&chs)?;
    let max_k = list.last().map_or(0, |(k, _)| *k);
    let mut positions: Vec<Option<Position>> = vec![None; max_k];
    for (k, p) in list {
        if p.glitches > 0 {
            notes.push(t!(
                "punto {k} con {} cicli persi durante la misura",
                "point {k} with {} cycles lost during the measurement",
                p.glitches
            ));
        }
        let mut pos = Position::default();
        for (name, m) in &p.channels {
            if let Some(c) = names.iter().position(|n| n == name).map(|i| chs[i]) {
                if m.arrival.is_some() {
                    pos.set(c, m.clone());
                } else {
                    notes.push(t!(
                        "punto {k}, {name} senza segnale: escluso",
                        "point {k}, {name} without signal: excluded"
                    ));
                }
            }
        }
        positions[k - 1] = Some(pos);
    }
    let direct = DIRECT_CURVES.iter().find(|d| d.0 == o.target);
    let curve = if o.target == "auto" {
        Curve::Auto
    } else {
        Curve::Fixed(Target::preset(direct.map_or(o.target.as_str(), |d| d.2)))
    };
    let settings = Settings {
        layout,
        fs,
        groups: Group::ALL
            .iter()
            .map(|&g| {
                (
                    g,
                    GroupSettings {
                        curve: curve.clone(),
                        lo: if g == Group::Sub { None } else { o.range.0 },
                        hi: if g == Group::Sub { None } else { o.range.1 },
                    },
                )
            })
            .collect(),
        link_lr: o.link_lr,
        link_above: o.link_above,
        intensity: o.intensity,
        eq: o.eq,
        mic_calibrated: o.mic_cal,
        direct: direct.is_some(),
        drizza_amount: o.drizza_amount,
        max_filters: o.max_filters,
        ..Default::default()
    };
    let cal = compute(&positions, &settings).ok_or(tr!("niente da calcolare", "nothing to calculate"))?;
    for w in &cal.warnings {
        notes.push(warning_text(w));
    }
    Ok(Outcome {
        cal,
        settings,
        layout,
        positions,
        fs,
        out: first.out.clone(),
        n_points: list.len(),
        time: first.time,
        notes,
        names: chs.into_iter().zip(names).collect(),
    })
}

pub fn warning_text(w: &Warning) -> String {
    match w {
        Warning::HighsLow { ch, db } => t!(
            "{}: alti più bassi delle altre casse di {db} dB",
            "{}: highs {db} dB lower than the other speakers",
            pos_of(*ch)
        ),
        Warning::HighsHigh { ch, db } => t!(
            "{}: alti più alti delle altre casse di {db} dB",
            "{}: highs {db} dB higher than the other speakers",
            pos_of(*ch)
        ),
        Warning::NoDirect(_) => tr!(
            "curva sul suono diretto: mancano le risposte all'impulso, usata la curva in stanza",
            "curve on the direct sound: impulse responses are missing, the in-room curve is used"
        )
        .into(),
        Warning::Polarity(p) => t!(
            "{}: polarità opposta alle altre casse in {} punti su {}",
            "{}: opposite polarity to the other speakers in {} points out of {}",
            Ch::from_index(p.ch).map_or("?", pos_of),
            p.opposite,
            p.n
        ),
    }
}

/// Scarto efficace (dB) fra due curve sulla griglia nella zona `range`.
pub fn rms_dev(a: &[f64], b: &[f64], range: (f64, f64)) -> f64 {
    let (mut s, mut n) = (0.0, 0);
    for ((f, x), y) in grid().iter().zip(a).zip(b) {
        if (range.0..=range.1).contains(f) {
            s += (x - y) * (x - y);
            n += 1;
        }
    }
    (s / n.max(1) as f64).sqrt()
}

/// Zona della verifica (Hz): uguale per tutti i metodi, così i numeri si confrontano.
pub const VERIFY_RANGE: (f64, f64) = (30.0, 16000.0);

/// Scarto efficace di una curva dalla sua media fra `lo` e `hi` Hz.
fn rms_flat(e: &[f64], lo: f64, hi: f64) -> f64 {
    let g = grid();
    let v: Vec<f64> = (0..e.len())
        .filter(|&i| (lo..=hi).contains(&g[i]))
        .map(|i| e[i])
        .collect();
    let m = v.iter().sum::<f64>() / v.len().max(1) as f64;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

/// Risultato della verifica per un canale (dB, media dei punti).
#[derive(Clone, Debug, PartialEq)]
pub struct VerifyRow {
    pub ch: Ch,
    /// Scarto dalla curva senza e con la correzione, 30 Hz–16 kHz.
    pub before: f64,
    pub after: f64,
    /// Lo stesso nei bassi (30–200 Hz).
    pub before_lo: f64,
    pub after_lo: f64,
}

/// Verifica "lascia fuori uno" (Cecchi et al. 2018; `docs/metodo.md`): per ogni
/// punto la correzione si calcola senza quel punto, poi si guarda quanto il punto, corretto, si
/// scosta dalla curva obiettivo (1/6 di ottava, a meno del livello). Dice quanto la correzione
/// regge nei posti dove non è stata misurata. Servono almeno 3 punti.
pub fn verify(out: &Outcome) -> Option<Vec<VerifyRow>> {
    let (positions, s) = (&out.positions, &out.settings);
    let g = grid();
    let idx: Vec<usize> = (0..positions.len()).filter(|&i| positions[i].is_some()).collect();
    if idx.len() < 3 {
        return None;
    }
    let mut acc: Vec<(VerifyRow, usize)> = Vec::new();
    for &k in &idx {
        let mut ps = positions.to_vec();
        ps[k] = None;
        let Some(cal) = compute(&ps, s) else { continue };
        let pk = positions[k].as_ref().unwrap();
        for r in &cal.channels {
            let Some(m) = pk.get(r.ch) else { continue };
            let sm = smooth(&m.mag, 6.0);
            let eq = peq_response(&r.filters, g, s.fs);
            let before: Vec<f64> = (0..g.len()).map(|i| sm[i] - r.target[i]).collect();
            let after: Vec<f64> = (0..g.len()).map(|i| sm[i] + eq[i] - r.target[i]).collect();
            let (r0, r1) = VERIFY_RANGE;
            let row = VerifyRow {
                ch: r.ch,
                before: rms_flat(&before, r0, r1),
                after: rms_flat(&after, r0, r1),
                before_lo: rms_flat(&before, 30.0, 200.0),
                after_lo: rms_flat(&after, 30.0, 200.0),
            };
            match acc.iter_mut().find(|x| x.0.ch == r.ch) {
                Some((x, n)) => {
                    x.before += row.before;
                    x.after += row.after;
                    x.before_lo += row.before_lo;
                    x.after_lo += row.after_lo;
                    *n += 1;
                }
                None => acc.push((row, 1)),
            }
        }
    }
    Some(
        acc.into_iter()
            .map(|(mut r, n)| {
                let n = n as f64;
                r.before /= n;
                r.after /= n;
                r.before_lo /= n;
                r.after_lo /= n;
                r
            })
            .collect(),
    )
}

/// Configurazione del DSP per l'engine e margine contro la saturazione (dB).
pub fn graph(out: &Outcome) -> (GraphConfig, f64) {
    let mut cfg = graph_config(&out.cal, &out.settings);
    // il sink di ACT ha gli stessi canali dell'uscita: ogni ingresso va alla sua uscita così
    // com'è (la matrice di graph_config prende ingressi 7.1 e riduce, con −3 dB su L e R in 2.0)
    let n = cfg.channels.len();
    cfg.matrix = (0..n)
        .map(|o| (0..n).map(|i| if i == o { 1.0 } else { 0.0 }).collect())
        .collect();
    let h = headroom_db(&cfg);
    (cfg, h)
}

/// Profilo per l'engine.
pub fn profile(out: &Outcome, name: &str, note: &str) -> Profile {
    let (cfg, _) = graph(out);
    Profile {
        name: name.into(),
        note: note.into(),
        outputs: out
            .layout
            .channels()
            .iter()
            .map(|&c| out.name_of(c).to_string())
            .collect(),
        config: cfg,
    }
}

/// Profilo senza correzione (stesse uscite, nessun filtro né ritardo), con un guadagno uguale
/// per tutti i canali: serve al confronto "con / senza".
pub fn bypass_profile(p: &Profile, gain_db: f64) -> Profile {
    let mut q = p.clone();
    q.name = t!("{} (senza correzione)", "{} (no correction)", p.name);
    for c in q.config.channels.iter_mut() {
        c.filters.clear();
        c.fir = None;
        c.delay_ms = 0.0;
        c.invert = false;
        c.gain_db = gain_db;
    }
    q
}

/// Scrive i file di esportazione (Equalizer APO, REW, CamillaDSP, …) in `dir`.
pub fn write_export(out: &Outcome, dir: &Path, target: &str) -> Result<usize, String> {
    let info = ExportInfo {
        date: t!("ora Unix {}", "Unix time {}", out.time),
        target: target.into(),
        xover: None,
    };
    let files = export_all(&out.cal, out.fs, &info)?;
    for f in &files {
        let p = dir.join(&f.name);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        std::fs::write(&p, &f.data).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(files.len())
}

/// Ponderazione A (dB) alla frequenza `f` (IEC 61672).
pub fn a_weight(f: f64) -> f64 {
    let f2 = f * f;
    let ra = 12194f64.powi(2) * f2 * f2
        / ((f2 + 20.6f64.powi(2))
            * ((f2 + 107.7f64.powi(2)) * (f2 + 737.9f64.powi(2))).sqrt()
            * (f2 + 12194f64.powi(2)));
    20.0 * ra.log10() + 2.0
}

/// Livello di rumore rosa con ponderazione A (dB, a meno di una costante) di una risposta sulla
/// griglia, fra 20 Hz e 20 kHz (la griglia è logaritmica: la media semplice è già "rosa").
pub fn a_level(mag: &[f64]) -> f64 {
    let g = grid();
    let s: f64 = mag
        .iter()
        .zip(g)
        .map(|(m, &f)| 10f64.powf((m + a_weight(f)) / 10.0))
        .sum();
    10.0 * (s / mag.len() as f64).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canali_senza_posizione() {
        let f = |v: &[&str]| assign_channels(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(f(&["FL", "FR"]).unwrap(), [Ch::L, Ch::R]);
        assert_eq!(f(&["AUX4", "AUX5"]).unwrap(), [Ch::L, Ch::R]);
        assert_eq!(f(&["AUX0", "AUX1", "AUX2"]).unwrap()[2], Ch::Lfe);
        assert!(f(&["FL", "AUX1"]).is_err() && f(&["AUX0"]).is_err());
    }

    #[test]
    fn ponderazione_a() {
        assert!(a_weight(1000.0).abs() < 0.01);
        assert!((a_weight(100.0) + 19.1).abs() < 0.1);
        assert!((a_weight(10000.0) + 2.5).abs() < 0.1);
    }

    #[test]
    fn misure_vere_se_ci_sono() {
        // `ACT_PUNTI`: cartella di `act-engine measure --save` di un impianto 2.0 (p1, p2, …)
        let Some(dir) = std::env::var_os("ACT_PUNTI") else {
            eprintln!("AVVISO: ACT_PUNTI non indicata: prova sulle misure vere saltata");
            return;
        };
        let pts = load_points(Path::new(&dir)).unwrap();
        let out = calibrate(&pts, &Options::default()).unwrap();
        assert_eq!(out.cal.channels.len(), 2);
        let p = profile(&out, "x", "y");
        let b = bypass_profile(&p, -3.0);
        assert!(
            b.config
                .channels
                .iter()
                .all(|c| c.filters.is_empty() && c.gain_db == -3.0)
        );
    }
}
