//! Lettura di misure fatte con altri programmi: REW, Open Sound Meter e file generici.
//!
//! Formati riconosciuti da [`import`] (dal contenuto, non dall'estensione):
//! - **testo** con una riga per frequenza: frequenza, dB, fase in gradi (facoltativa),
//!   coerenza (facoltativa). Separatori: spazi, tabulazioni, virgole, oppure punti e virgola
//!   (allora la virgola è il separatore decimale). Righe che non iniziano con un numero
//!   (intestazioni `*` di REW, "Created with Open Sound Meter", titoli delle colonne) ignorate;
//!   righe con `*` al posto dei valori (punti non validi di OSM) scartate. Copre l'export in
//!   testo di REW, gli export txt/csv/frd di OSM, i `.frd` e i file di calibrazione;
//! - **WAV** con risposte all'impulso (REW, OSM, convolutori): PCM intero 8–32 bit o virgola
//!   mobile 32 bit, uno o più canali (un canale = una misura);
//! - **JSON di Open Sound Meter** (`.osm`): una misura salvata (`"type": "stored"`) o un
//!   progetto (`"type": "sourcelsist"`, sic) di cui si leggono le misure salvate. Guadagno,
//!   inversione, polarità e ritardo impostati in OSM si applicano come fa OSM.
//!
//! Il `.mdat` di REW è un formato chiuso e non documentato: da REW si esporta in testo
//! (File › Export › Export measurement as text) o in WAV (Export impulse response as WAV).
//!
//! Riferimenti: sorgenti di Open Sound Meter (github.com/psmokotnin/osm, GPL-3.0:
//! `src/source/stored.cpp`, `src/sourcelist.cpp`, `src/abstract/data.cpp`); guida di REW
//! (roomeqwizard.com, menu File). Vedi `docs/riferimenti.md`.

use crate::fft::Complex64;
use crate::grid::grid;
use crate::response::{Response, response};
use crate::{onset, round_usize};
use crate::{t, tr};
use serde_json::Value;
use std::f64::consts::PI;
use std::fmt;

/// Programma che ha prodotto il file (per informazione).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Testo esportato da REW (intestazione con `*` che nomina REW).
    Rew,
    /// Open Sound Meter (testo, JSON o WAV con il nome di OSM).
    OpenSoundMeter,
    /// Formato riconosciuto ma senza indicazioni sul programma.
    Unknown,
}

/// Un punto di una risposta in frequenza.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreqPoint {
    /// Frequenza (Hz).
    pub f: f64,
    /// Modulo (dB; in SPL per REW, relativo per una funzione di trasferimento).
    pub db: f64,
    /// Fase (gradi), se il file la riporta.
    pub phase_deg: Option<f64>,
    /// Coerenza (0–1), se il file la riporta (misure a due canali, es. OSM).
    pub coherence: Option<f64>,
}

/// Risposta in frequenza letta da un file, con i punti del file (in ordine di frequenza).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FreqResponse {
    pub pts: Vec<FreqPoint>,
}

/// Risposta all'impulso letta da un file.
#[derive(Clone, Debug, PartialEq)]
pub struct Impulse {
    /// Frequenza di campionamento (Hz).
    pub fs: f64,
    /// Campioni.
    pub samples: Vec<f32>,
}

/// Una misura letta da un file.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// Nome (dal file o dalla misura; con più canali, il numero del canale).
    pub name: String,
    pub origin: Origin,
    /// Risposta in frequenza, se il file la contiene.
    pub response: Option<FreqResponse>,
    /// Risposta all'impulso, se il file la contiene.
    pub impulse: Option<Impulse>,
}

/// Errore di lettura.
#[derive(Clone, Debug, PartialEq)]
pub enum ImportError {
    /// Formato non riconosciuto.
    Unknown,
    /// Testo con meno di due righe di dati valide.
    TooFewPoints(usize),
    /// WAV non leggibile (messaggio della libreria).
    Wav(String),
    /// JSON non valido o senza misure salvate.
    Osm(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::Unknown => f.write_str(&t!("formato del file non riconosciuto", "file format not recognized")),
            ImportError::TooFewPoints(n) => f.write_str(&t!(
                "nel file ci sono solo {n} righe di dati valide",
                "the file has only {n} valid data rows"
            )),
            ImportError::Wav(e) => f.write_str(&t!("file WAV non leggibile: {e}", "cannot read the WAV file: {e}")),
            ImportError::Osm(e) => f.write_str(&t!(
                "file di Open Sound Meter non leggibile: {e}",
                "cannot read the Open Sound Meter file: {e}"
            )),
        }
    }
}

impl std::error::Error for ImportError {}

/// Legge un file di misura; `name` (es. il nome del file) dà il nome alle misure che non ne
/// hanno uno proprio. Il formato si riconosce dal contenuto.
pub fn import(bytes: &[u8], name: &str) -> Result<Vec<Imported>, ImportError> {
    if bytes.starts_with(b"RIFF") || bytes.starts_with(b"RIFX") || bytes.starts_with(b"RF64") {
        return import_wav(bytes, name);
    }
    let text = String::from_utf8_lossy(bytes);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        return import_osm(t);
    }
    let (response, origin) = parse_text(t)?;
    Ok(vec![Imported {
        name: name.to_string(),
        origin,
        response: Some(response),
        impulse: None,
    }])
}

/// Legge una risposta in frequenza in testo (vedi la descrizione del modulo).
pub fn parse_text(text: &str) -> Result<(FreqResponse, Origin), ImportError> {
    let mut origin = Origin::Unknown;
    let mut pts = Vec::new();
    for (n, line) in text.split('\n').enumerate() {
        let line = line.trim_end_matches('\r').trim_start_matches('\u{feff}').trim();
        if n < 3 && line.starts_with("Created with Open Sound Meter") {
            origin = Origin::OpenSoundMeter;
        }
        if line.starts_with('*') && line.contains("REW") {
            origin = Origin::Rew;
        }
        if let Some(p) = data_row(line) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return Err(ImportError::TooFewPoints(pts.len()));
    }
    pts.sort_by(|a, b| a.f.total_cmp(&b.f));
    Ok((FreqResponse { pts }, origin))
}

/// Una riga di dati, se lo è: almeno frequenza (> 0) e dB, numeri finiti.
fn data_row(line: &str) -> Option<FreqPoint> {
    if !line.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '+') {
        return None;
    }
    let semi = line.contains(';');
    let toks: Vec<String> = line
        .split(|c: char| c.is_whitespace() || c == ';' || (!semi && c == ','))
        .filter(|t| !t.is_empty())
        .map(|t| if semi { t.replace(',', ".") } else { t.to_string() })
        .collect();
    let num = |i: usize| {
        toks.get(i)
            .and_then(|t| t.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let f = num(0)?;
    let db = num(1)?;
    if f <= 0.0 {
        return None;
    }
    Some(FreqPoint {
        f,
        db,
        phase_deg: num(2),
        coherence: num(3),
    })
}

/// Legge un WAV: una misura per canale.
fn import_wav(bytes: &[u8], name: &str) -> Result<Vec<Imported>, ImportError> {
    let (fs, chans) = parse_wav(bytes)?;
    let n = chans.len();
    Ok(chans
        .into_iter()
        .enumerate()
        .map(|(i, samples)| Imported {
            name: if n > 1 {
                format!("{name} ({})", i + 1)
            } else {
                name.to_string()
            },
            origin: Origin::Unknown,
            response: None,
            impulse: Some(Impulse { fs, samples }),
        })
        .collect())
}

/// Legge un WAV in memoria: frequenza di campionamento e campioni di ogni canale, in virgola
/// mobile (gli interi sono scalati a ±1).
pub fn parse_wav(bytes: &[u8]) -> Result<(f64, Vec<Vec<f32>>), ImportError> {
    let e = |x: hound::Error| ImportError::Wav(x.to_string());
    let mut r = hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(e)?;
    let spec = r.spec();
    let nch = spec.channels.max(1) as usize;
    let inter: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>().map_err(e)?,
        hound::SampleFormat::Int => {
            let k = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f64;
            r.samples::<i32>()
                .map(|s| s.map(|v| (v as f64 * k) as f32))
                .collect::<Result<_, _>>()
                .map_err(e)?
        }
    };
    let mut chans = vec![Vec::with_capacity(inter.len() / nch); nch];
    for (i, v) in inter.into_iter().enumerate() {
        chans[i % nch].push(v);
    }
    Ok((spec.sample_rate as f64, chans))
}

/// Legge un JSON di Open Sound Meter: misura salvata o progetto.
fn import_osm(text: &str) -> Result<Vec<Imported>, ImportError> {
    let doc: Value = serde_json::from_str(text).map_err(|x| ImportError::Osm(x.to_string()))?;
    let stored: Vec<&Value> = match doc["type"].as_str() {
        Some("stored") => vec![&doc["data"]],
        // progetto: lista di sorgenti; si leggono quelle salvate (le misure in corso non hanno dati)
        Some("sourcelsist") => doc["list"]
            .as_array()
            .map(|l| l.iter().filter(|x| x["type"] == "Stored").map(|x| &x["data"]).collect())
            .unwrap_or_default(),
        Some(t) => {
            return Err(ImportError::Osm(t!(
                "tipo \"{t}\" non gestito",
                "type \"{t}\" not supported"
            )));
        }
        None => {
            return Err(ImportError::Osm(
                tr!("manca il campo \"type\"", "the \"type\" field is missing").into(),
            ));
        }
    };
    if stored.is_empty() {
        return Err(ImportError::Osm(
            tr!("nessuna misura salvata nel file", "no measurement saved in the file").into(),
        ));
    }
    Ok(stored.into_iter().map(osm_stored).collect())
}

/// Una misura salvata di OSM (`Stored::toJSON` / `Stored::magnitude`, `phase`, `impulseValue`).
fn osm_stored(d: &Value) -> Imported {
    let num = |v: &Value, def: f64| v.as_f64().unwrap_or(def);
    let gain = num(&d["gain"], 0.0);
    let delay_ms = num(&d["delay"], 0.0);
    let polarity = d["polarity"].as_bool().unwrap_or(false);
    let inverse = d["inverse"].as_bool().unwrap_or(false);
    let ignore_coh = d["icoherence"].as_bool().unwrap_or(false);
    let rows = d["ftdata"].as_array().cloned().unwrap_or_default();
    let mut pts: Vec<FreqPoint> = rows
        .iter()
        .filter_map(|r| {
            let r = r.as_array()?;
            let f = r.first()?.as_f64()?;
            let raw = r.get(2)?.as_f64()?; // modulo lineare della funzione di trasferimento
            let db = (if inverse { -1.0 } else { 1.0 }) * (20.0 * raw.log10() + gain);
            let ph = r.get(3).and_then(|v| v.as_f64()).map(|a| {
                let a = a + if polarity { PI } else { 0.0 } - 2.0 * PI * delay_ms * f / 1000.0;
                wrap_deg(a.to_degrees())
            });
            let coh = if ignore_coh {
                Some(1.0)
            } else {
                r.get(4).and_then(|v| v.as_f64())
            };
            (f > 0.0 && db.is_finite()).then_some(FreqPoint {
                f,
                db,
                phase_deg: ph,
                coherence: coh,
            })
        })
        .collect();
    pts.sort_by(|a, b| a.f.total_cmp(&b.f));
    let imp: Vec<(f64, f64)> = d["impulse"]
        .as_array()
        .map(|l| {
            l.iter()
                .filter_map(|r| Some((r.get(0)?.as_f64()?, r.get(1)?.as_f64()?)))
                .collect()
        })
        .unwrap_or_default();
    let impulse = (imp.len() > 2).then(|| {
        // OSM ricava la frequenza dal passo dei tempi (ms), come nel suo export WAV
        let dt = (imp[1].0 - imp[2].0).abs();
        let fs = if dt > 0.0 {
            crate::js_round(10.0 / dt) * 100.0
        } else {
            num(&d["sampleRate"], 48000.0)
        };
        let k = (if polarity { -1.0 } else { 1.0 }) * 10f64.powf(gain / 20.0);
        Impulse {
            fs,
            samples: imp.iter().map(|(_, v)| (v * k) as f32).collect(),
        }
    });
    Imported {
        name: d["name"].as_str().unwrap_or("Open Sound Meter").to_string(),
        origin: Origin::OpenSoundMeter,
        response: (!pts.is_empty()).then_some(FreqResponse { pts }),
        impulse,
    }
}

/// Angolo in gradi riportato in (−180, 180].
fn wrap_deg(a: f64) -> f64 {
    let r = (a + 180.0).rem_euclid(360.0) - 180.0;
    if r == -180.0 { 180.0 } else { r }
}

/// Risposta in frequenza riportata sulla griglia di ACT.
#[derive(Clone, Debug, PartialEq)]
pub struct GridResponse {
    /// Modulo (dB).
    pub mag: Vec<f64>,
    /// Fase (gradi, continua: senza salti di 360°), se tutti i punti usati la riportano.
    pub phase_deg: Option<Vec<f64>>,
    /// Coerenza, se tutti i punti usati la riportano.
    pub coherence: Option<Vec<f64>>,
    /// Frequenze coperte dal file (Hz): fuori il modulo resta costante e non va usato.
    pub range: (f64, f64),
}

impl GridResponse {
    /// Parte reale e immaginaria (se c'è la fase), come quelle di [`Response`].
    pub fn re_im(&self) -> Option<(Vec<f64>, Vec<f64>)> {
        let ph = self.phase_deg.as_ref()?;
        Some(
            self.mag
                .iter()
                .zip(ph)
                .map(|(m, p)| {
                    let a = 10f64.powf(m / 20.0);
                    let r = p.to_radians();
                    (a * r.cos(), a * r.sin())
                })
                .unzip(),
        )
    }
}

impl FreqResponse {
    /// Riporta la risposta sulla griglia a 1/48 di ottava. Dove il file ha almeno due punti
    /// entro ±1/96 di ottava (es. FFT lineare di OSM in alto) si fa la media della banda
    /// (modulo in potenza, fase come media vettoriale, coerenza media); altrimenti si
    /// interpola in ottave (la fase "srotolata"). Con `min_coherence` i punti con coerenza
    /// più bassa si scartano prima (come fa OSM nell'export della calibrazione, con 0,97).
    pub fn on_grid(&self, min_coherence: Option<f64>) -> Option<GridResponse> {
        let pts: Vec<&FreqPoint> = self
            .pts
            .iter()
            .filter(|p| match (min_coherence, p.coherence) {
                (Some(m), Some(c)) => c >= m,
                _ => true,
            })
            .collect();
        if pts.len() < 2 {
            return None;
        }
        let has_phase = pts.iter().all(|p| p.phase_deg.is_some());
        let has_coh = pts.iter().all(|p| p.coherence.is_some());
        // fase srotolata per l'interpolazione
        let mut unwrapped = Vec::with_capacity(pts.len());
        if has_phase {
            let mut prev: Option<f64> = None;
            for p in &pts {
                let mut a = p.phase_deg.unwrap();
                if let Some(q) = prev {
                    a -= 360.0 * ((a - q) / 360.0).round();
                }
                unwrapped.push(a);
                prev = Some(a);
            }
        }
        let fl: Vec<f64> = pts.iter().map(|p| p.f).collect();
        let interp = |vals: &dyn Fn(usize) -> f64, f: f64| -> f64 {
            if f <= fl[0] {
                return vals(0);
            }
            let last = fl.len() - 1;
            if f >= fl[last] {
                return vals(last);
            }
            let hi = fl.partition_point(|&x| x <= f);
            let lo = hi - 1;
            let t = (f / fl[lo]).log2() / (fl[hi] / fl[lo]).log2();
            vals(lo) + t * (vals(hi) - vals(lo))
        };
        let half = 2f64.powf(1.0 / 96.0);
        let g = grid();
        let (mut mag, mut ph, mut coh) = (Vec::new(), Vec::new(), Vec::new());
        let mut prev_ph: Option<f64> = None;
        for &f in g {
            let (a, b) = (
                fl.partition_point(|&x| x < f / half),
                fl.partition_point(|&x| x < f * half),
            );
            if b - a >= 2 {
                let n = (b - a) as f64;
                let p: f64 = pts[a..b].iter().map(|p| 10f64.powf(p.db / 10.0)).sum::<f64>() / n;
                mag.push(10.0 * p.log10());
                if has_phase {
                    let z: Complex64 = pts[a..b]
                        .iter()
                        .map(|p| Complex64::from_polar(10f64.powf(p.db / 20.0), p.phase_deg.unwrap().to_radians()))
                        .sum();
                    let mut d = z.arg().to_degrees();
                    if let Some(q) = prev_ph {
                        d -= 360.0 * ((d - q) / 360.0).round();
                    }
                    ph.push(d);
                    prev_ph = Some(d);
                }
                if has_coh {
                    coh.push(pts[a..b].iter().map(|p| p.coherence.unwrap()).sum::<f64>() / n);
                }
            } else {
                mag.push(interp(&|i| pts[i].db, f));
                if has_phase {
                    let mut d = interp(&|i| unwrapped[i], f);
                    if let Some(q) = prev_ph {
                        d -= 360.0 * ((d - q) / 360.0).round();
                    }
                    ph.push(d);
                    prev_ph = Some(d);
                }
                if has_coh {
                    coh.push(interp(&|i| pts[i].coherence.unwrap(), f));
                }
            }
        }
        Some(GridResponse {
            mag,
            phase_deg: has_phase.then_some(ph),
            coherence: has_coh.then_some(coh),
            range: (fl[0], fl[fl.len() - 1]),
        })
    }
}

impl Impulse {
    /// Risposta in frequenza come per le misure di ACT (e di RoomCurve): finestra di 300 ms
    /// che parte 2 ms prima dell'inizio del suono diretto.
    pub fn response(&self) -> Response {
        let o = onset(&self.samples, self.fs);
        let start = o.onset.saturating_sub(round_usize(self.fs * 0.002));
        response(&self.samples, self.fs, start, 300.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::{Filter, Kind, peq_response};

    /// Come scrive Open Sound Meter (`Stored::saveTXT`, `saveCSV`, `saveFRD`).
    fn osm_text(kind: &str, pts: &[(f64, f64, f64, f64)]) -> String {
        let mut s = String::new();
        if kind == "txt" {
            s.push_str("Created with Open Sound Meter\n\n");
        }
        for (i, &(f, m, p, c)) in pts.iter().enumerate() {
            let bad = i == 1; // un punto non valido
            match (kind, bad) {
                ("txt", false) => s.push_str(&format!("{f}\t{m}\t{p}\t{c}\n")),
                ("txt", true) => s.push_str(&format!("{f}\t*\t*\t{c}\n")),
                ("csv", false) => s.push_str(&format!("{f},{m},{p},{c}\n")),
                ("csv", true) => s.push_str(&format!("{f},*,*,{c}\n")),
                ("frd", false) => s.push_str(&format!("{f} {m} {p} {c}\n")),
                _ => {}
            }
        }
        s
    }

    #[test]
    fn testo_osm() {
        let pts = [
            (20.0, -3.0, 10.0, 0.9),
            (25.0, -2.0, 5.0, 0.95),
            (30.0, -1.5, 0.0, 0.99),
            (40.0, -1.0, -20.0, 1.0),
        ];
        for kind in ["txt", "csv", "frd"] {
            let r = import(osm_text(kind, &pts).as_bytes(), "prova").unwrap();
            assert_eq!(r.len(), 1);
            let fr = r[0].response.as_ref().unwrap();
            assert_eq!(fr.pts.len(), 3, "{kind}");
            assert_eq!(
                fr.pts[2],
                FreqPoint {
                    f: 40.0,
                    db: -1.0,
                    phase_deg: Some(-20.0),
                    coherence: Some(1.0)
                }
            );
            assert_eq!(
                r[0].origin,
                if kind == "txt" {
                    Origin::OpenSoundMeter
                } else {
                    Origin::Unknown
                }
            );
        }
    }

    #[test]
    fn testo_rew_e_varianti() {
        // intestazione nello stile di REW (righe con *), separatori diversi
        let t = "* Measurement data measured by REW V5.40\n* Source: UMIK-1\n*\n\
                 * Freq(Hz), SPL(dB), Phase(degrees)\n\
                 20.000, 78.5, -45.0\n20.5\t79.0\t-40\n21 79.5 -35.5\n";
        let (fr, o) = parse_text(t).unwrap();
        assert_eq!(o, Origin::Rew);
        assert_eq!(fr.pts.len(), 3);
        assert_eq!(fr.pts[1].phase_deg, Some(-40.0));
        assert_eq!(fr.pts[0].coherence, None);
        // solo frequenza e dB, punti e virgola con virgola decimale, ordine sparso
        let (fr, _) = parse_text("Freq;dB\n1000;-1,5\n100;2,25\n").unwrap();
        assert_eq!(
            fr.pts.iter().map(|p| (p.f, p.db)).collect::<Vec<_>>(),
            vec![(100.0, 2.25), (1000.0, -1.5)]
        );
        assert_eq!(fr.pts[0].phase_deg, None);
        assert_eq!(parse_text("solo testo\n10 x\n"), Err(ImportError::TooFewPoints(0)));
    }

    #[test]
    fn json_osm_misura_e_progetto() {
        // misura salvata: modulo lineare 0,5 (-6,02 dB), fase 0, guadagno +6 dB, ritardo 1 ms
        // (fase -360°·f·0,001), polarità invertita (+180°)
        let stored = r#"{"name":"Cassa L","gain":6,"delay":1,"polarity":true,"inverse":false,"icoherence":false,
            "sampleRate":48000,"ftdata":[[100,0,0.5,0,0.99],[250,0,0.5,0,0.98],[0,0,0,0,0]],
            "impulse":[[-0.0208333,0.1],[0,1.0],[0.0208333,0.5],[0.0416667,0.0]]}"#;
        let doc = format!(r#"{{"type":"stored","data":{stored}}}"#);
        let r = import(doc.as_bytes(), "file").unwrap();
        assert_eq!(r[0].name, "Cassa L");
        let p = &r[0].response.as_ref().unwrap().pts;
        assert_eq!(p.len(), 2); // il punto a 0 Hz (modulo 0) è scartato
        assert!((p[0].db - (20.0 * 0.5f64.log10() + 6.0)).abs() < 1e-12);
        // 100 Hz, 1 ms: -36° + 180° = 144°; 250 Hz: -90° + 180° = 90°
        assert!((p[0].phase_deg.unwrap() - 144.0).abs() < 1e-9 && (p[1].phase_deg.unwrap() - 90.0).abs() < 1e-9);
        let imp = r[0].impulse.as_ref().unwrap();
        assert_eq!(imp.fs, 48000.0);
        assert!((imp.samples[1] as f64 + 10f64.powf(6.0 / 20.0)).abs() < 1e-6); // polarità e guadagno
        // progetto con una misura in corso (ignorata) e due salvate
        let proj = format!(
            r#"{{"type":"sourcelsist","selected":0,"list":[{{"type":"Measurement","data":{{}}}},
            {{"type":"Stored","data":{stored}}},{{"type":"Stored","data":{stored}}}]}}"#
        );
        assert_eq!(import(proj.as_bytes(), "p").unwrap().len(), 2);
        assert!(matches!(
            import(br#"{"type":"Equalizer","data":{}}"#, "x"),
            Err(ImportError::Osm(_))
        ));
    }

    fn wav_bytes(spec: hound::WavSpec, frames: &[Vec<f64>]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut w = hound::WavWriter::new(&mut buf, spec).unwrap();
            for fr in frames {
                for &v in fr {
                    match spec.sample_format {
                        hound::SampleFormat::Float => w.write_sample(v as f32).unwrap(),
                        hound::SampleFormat::Int => {
                            let k = (1i64 << (spec.bits_per_sample - 1)) as f64;
                            w.write_sample(((v * k).round() as i64).min(k as i64 - 1) as i32)
                                .unwrap()
                        }
                    }
                }
            }
            w.finalize().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn wav_formati() {
        let frames: Vec<Vec<f64>> = (0..100).map(|i| vec![if i == 10 { 0.5 } else { 0.0 }, -0.25]).collect();
        for (fmt, bits) in [
            (hound::SampleFormat::Float, 32),
            (hound::SampleFormat::Int, 16),
            (hound::SampleFormat::Int, 24),
            (hound::SampleFormat::Int, 32),
        ] {
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: 44100,
                bits_per_sample: bits,
                sample_format: fmt,
            };
            let r = import(&wav_bytes(spec, &frames), "ir").unwrap();
            assert_eq!(r.len(), 2);
            assert_eq!(r[1].name, "ir (2)");
            let a = r[0].impulse.as_ref().unwrap();
            assert_eq!((a.fs, a.samples.len()), (44100.0, 100));
            assert!(
                (a.samples[10] - 0.5).abs() < 1e-4 && (r[1].impulse.as_ref().unwrap().samples[3] + 0.25).abs() < 1e-4,
                "{bits}"
            );
        }
        assert!(matches!(import(b"RIFF1234WAVEjunk", "x"), Err(ImportError::Wav(_))));
    }

    #[test]
    fn impulso_in_risposta() {
        let fs = 48000.0;
        let mut s = vec![0f32; 24000];
        s[5000] = 0.25;
        let r = Impulse { fs, samples: s }.response();
        assert!(r.mag.iter().all(|m| (m + 12.0412).abs() < 1e-3));
    }

    #[test]
    fn sulla_griglia_da_fft_lineare_e_da_punti_radi() {
        // misura densa come OSM (passo 1,46 Hz) e rada come REW a 1/12 di ottava, di un filtro noto
        let fs = 48000.0;
        let fl = [
            Filter::peak(1000.0, 1.0, 6.0),
            Filter {
                on: true,
                kind: Kind::HighPass,
                f: 40.0,
                q: crate::filters::Q_BUTTERWORTH,
                g: 0.0,
            },
        ];
        let mk = |freqs: Vec<f64>| FreqResponse {
            pts: freqs
                .iter()
                .map(|&f| {
                    let h = fl
                        .iter()
                        .fold(Complex64::new(1.0, 0.0), |a, x| a * x.biquad(fs).h(f, fs));
                    FreqPoint {
                        f,
                        db: 20.0 * h.norm().log10(),
                        phase_deg: Some(h.arg().to_degrees()),
                        coherence: Some(1.0),
                    }
                })
                .collect(),
        };
        let exact = peq_response(&fl, grid(), fs);
        let dense = mk((1..16384).map(|i| i as f64 * fs / 32768.0).collect());
        let sparse = mk((0..130)
            .map(|i| 15.0 * 2f64.powf(i as f64 / 12.0))
            .filter(|&f| f < 22000.0)
            .collect());
        for (what, fr, tol) in [("densa", &dense, 0.05), ("rada", &sparse, 0.05)] {
            let g = fr.on_grid(None).unwrap();
            for (i, &f) in grid().iter().enumerate() {
                if f >= g.range.0 && f <= g.range.1 && f > 25.0 {
                    assert!(
                        (g.mag[i] - exact[i]).abs() < tol,
                        "{what} {f} Hz: {} contro {}",
                        g.mag[i],
                        exact[i]
                    );
                }
            }
            // la fase ricostruita torna con il filtro vero (a 1 kHz la campana ha fase 0,
            // il passa-alto un poco di anticipo)
            let (re, im) = g.re_im().unwrap();
            let k = grid().iter().position(|&f| f >= 1000.0).unwrap();
            let h = fl
                .iter()
                .fold(Complex64::new(1.0, 0.0), |a, x| a * x.biquad(fs).h(grid()[k], fs));
            assert!(
                (Complex64::new(re[k], im[k]) - h).norm() / h.norm() < 0.02,
                "{what}: fase a 1 kHz"
            );
        }
        // coerenza: i punti sotto la soglia si scartano
        let mut d = dense.clone();
        d.pts
            .iter_mut()
            .filter(|p| p.f < 100.0)
            .for_each(|p| p.coherence = Some(0.5));
        assert!(d.on_grid(Some(0.9)).unwrap().range.0 >= 100.0);
    }
}
