//! Progetto (un impianto) e impostazioni dell'interfaccia.
//!
//! Il progetto è un file `.actk` (vedi [`act_session::project`]); aperto, vive in una cartella di
//! lavoro con `progetto.json` (impianto, varianti, variante in ascolto), i punti misurati (`pK/`), la
//! calibrazione del microfono (`calibrazione/`) e per ogni variante profilo calcolato e misura di
//! verifica (`varianti/<id>/`). Le impostazioni dell'interfaccia (file recenti, ultime cartelle)
//! stanno in `~/.config/audio-calibration-toolkit/impostazioni.json` ([`act_session::paths`]).

use act_core::lingua::Lingua;
use act_core::{t, tr};
use act_session::files::{read_text, write_atomic};
use act_session::project::{FORMAT, MANIFEST};
use act_session::{DEFAULT_BANDS, DEFAULT_RANGE, VerifyRow, ch_of, paths, pos_of};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Quanti file recenti si ricordano.
const RECENT: usize = 10;

/// Lingua scelta dall'utente (`lingua` nelle impostazioni: `auto`, `it`, `en`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LangChoice {
    /// Quella del sistema: italiano se è in italiano, altrimenti inglese.
    #[default]
    Auto,
    Fixed(Lingua),
}

impl LangChoice {
    fn code(self) -> &'static str {
        match self {
            LangChoice::Auto => "auto",
            LangChoice::Fixed(l) => l.code(),
        }
    }

    /// Assente o sconosciuta = automatica.
    fn parse(s: Option<&str>) -> LangChoice {
        match s {
            Some("it") => LangChoice::Fixed(Lingua::It),
            Some("en") => LangChoice::Fixed(Lingua::En),
            _ => LangChoice::Auto,
        }
    }

    /// Usa questa lingua da subito.
    pub fn apply(self) {
        act_core::lingua::set(match self {
            LangChoice::Auto => Lingua::system(),
            LangChoice::Fixed(l) => l,
        });
    }
}

/// Impostazioni dell'interfaccia (`impostazioni.json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppSettings {
    /// Progetti aperti di recente, il più recente per primo.
    pub recent: Vec<PathBuf>,
    /// Ultime cartelle usate nei selettori.
    pub project_dir: Option<PathBuf>,
    pub cal_dir: Option<PathBuf>,
    pub export_dir: Option<PathBuf>,
    pub lang: LangChoice,
}

impl AppSettings {
    pub fn load() -> AppSettings {
        let Some(v) = std::fs::read_to_string(paths::settings_file())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return AppSettings::default();
        };
        let p = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(PathBuf::from);
        AppSettings {
            recent: v["recenti"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(PathBuf::from)).collect())
                .unwrap_or_default(),
            project_dir: p("cartella_progetti"),
            cal_dir: p("cartella_calibrazione"),
            export_dir: p("cartella_esportazione"),
            lang: LangChoice::parse(v["lingua"].as_str()),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let s = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string());
        let v = json!({
            "recenti": self.recent.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            "cartella_progetti": s(&self.project_dir),
            "cartella_calibrazione": s(&self.cal_dir),
            "cartella_esportazione": s(&self.export_dir),
            "lingua": self.lang.code(),
        });
        let d = paths::config_dir();
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        write_atomic(&paths::settings_file(), serde_json::to_string_pretty(&v).unwrap())
    }

    /// Mette `file` in cima ai recenti.
    pub fn add_recent(&mut self, file: &Path) {
        self.recent.retain(|p| p != file);
        self.recent.insert(0, file.to_path_buf());
        self.recent.truncate(RECENT);
        self.project_dir = file.parent().map(Path::to_path_buf);
    }
}

/// Scelte del calcolo di una variante.
#[derive(Clone, Debug, PartialEq)]
pub struct VarOpts {
    pub target: String,
    pub intensity: String,
    pub eq: String,
    /// "separati", "sopra", "tutti"
    pub link: String,
    pub link_above: f64,
    pub range_lo: Option<f64>,
    pub range_hi: Option<f64>,
    /// Quantità della correzione di Drizza (%), solo con `eq` = "drizza".
    pub amount: f64,
    /// Misure usate: "punti" (sweep nei punti) o "rumore" (rumore in movimento).
    pub source: String,
    /// Campane per canale, al massimo.
    pub bands: usize,
}

impl Default for VarOpts {
    fn default() -> Self {
        VarOpts {
            target: act_core::target::DEFAULT_ID.into(),
            intensity: "normal".into(),
            eq: "act".into(),
            link: "sopra".into(),
            link_above: 300.0,
            range_lo: Some(DEFAULT_RANGE.0),
            range_hi: Some(DEFAULT_RANGE.1),
            amount: act_core::drizza::DEFAULT_AMOUNT,
            source: "punti".into(),
            bands: DEFAULT_BANDS,
        }
    }
}

impl VarOpts {
    fn to_json(&self) -> Value {
        json!({
            "curva": self.target, "intensita": self.intensity, "eq": self.eq, "l_r": self.link,
            "l_r_sopra": self.link_above, "zona_min": self.range_lo, "zona_max": self.range_hi,
            "quantita_drizza": self.amount, "misure": self.source, "campane": self.bands,
        })
    }

    fn from_json(v: &Value) -> VarOpts {
        let d = VarOpts::default();
        let s = |k: &str, def: &str| v[k].as_str().unwrap_or(def).to_string();
        VarOpts {
            target: s("curva", &d.target),
            intensity: s("intensita", &d.intensity),
            eq: s("eq", &d.eq),
            link: s("l_r", &d.link),
            link_above: v["l_r_sopra"].as_f64().unwrap_or(d.link_above),
            range_lo: v["zona_min"].as_f64(),
            range_hi: v["zona_max"].as_f64(),
            amount: v["quantita_drizza"].as_f64().unwrap_or(d.amount),
            source: s("misure", &d.source),
            // progetti di prima: 12 come il calcolo di allora (che però dava 6 comuni + 12 proprie)
            bands: v["campane"].as_u64().map_or(12, |n| n as usize),
        }
    }

    /// Scelte per il calcolo. `mic_cal`: c'è il file di calibrazione del microfono.
    pub fn options(&self, mic_cal: bool) -> act_session::Options {
        use act_core::compute::EqMethod;
        use act_core::peq::Intensity;
        act_session::Options {
            target: self.target.clone(),
            range: (self.range_lo, self.range_hi),
            link_lr: self.link == "tutti",
            link_above: (self.link == "sopra").then_some(self.link_above),
            intensity: Intensity::parse(&self.intensity).unwrap_or_default(),
            eq: EqMethod::parse(&self.eq).unwrap_or_default(),
            mic_cal,
            drizza_amount: self.amount,
            max_filters: self.bands,
        }
    }
}

/// Una correzione del progetto.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    /// Cartella in `varianti/` (v1, v2, …).
    pub id: String,
    pub name: String,
    pub opts: VarOpts,
    /// Scelte con cui è stato calcolato il profilo salvato (None: mai calcolato).
    pub calc: Option<VarOpts>,
    /// Risultato della verifica "lascia fuori uno" del profilo salvato.
    pub verify: Option<Vec<VerifyRow>>,
    /// Variante importata da un altro programma (il profilo c'è già, non si calcola).
    pub imported: Option<Imported>,
}

/// Da dove viene una variante importata.
#[derive(Clone, Debug, PartialEq)]
pub struct Imported {
    /// Programma (es. "EasyEffects").
    pub from: String,
    /// File letto.
    pub file: String,
    /// Cose del file che ACT non riproduce.
    pub warnings: Vec<String>,
}

/// Impianto: misura e dispositivi.
#[derive(Clone, Debug, PartialEq)]
pub struct System {
    pub out: String,
    pub channels: Vec<String>,
    pub input: String,
    pub in_port: String,
    pub level: f64,
    pub points: usize,
    pub pause: f64,
    /// File di calibrazione del microfono, relativo alla cartella del progetto
    /// (`calibrazione/<nome>`); vuoto = senza.
    pub cal_file: String,
    /// Tipo di misura mostrato nella scheda Misura: "sweep" (punti fissi) o "rumore" (rumore
    /// marrone col microfono in movimento, in `rumore/p1`).
    pub kind: String,
    /// Secondi di rumore per cassa.
    pub noise_secs: f64,
}

impl Default for System {
    fn default() -> Self {
        System {
            out: String::new(),
            channels: vec!["FL".into(), "FR".into()],
            input: String::new(),
            in_port: String::new(),
            level: -20.0,
            points: 9,
            pause: 10.0,
            cal_file: String::new(),
            kind: "sweep".into(),
            noise_secs: act_core::noise::DEFAULT_SECONDS,
        }
    }
}

impl System {
    fn from_json(v: &Value) -> System {
        let d = System::default();
        let s = |k: &str, def: &str| v[k].as_str().unwrap_or(def).to_string();
        System {
            out: s("uscita", &d.out),
            channels: v["canali"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or(d.channels.clone()),
            input: s("ingresso", &d.input),
            in_port: s("porta", &d.in_port),
            level: v["livello"].as_f64().unwrap_or(d.level),
            points: v["punti"].as_u64().map_or(d.points, |x| x as usize),
            pause: v["pausa"].as_f64().unwrap_or(d.pause),
            cal_file: s("calibrazione", ""),
            kind: s("tipo_misura", &d.kind),
            noise_secs: v["secondi_rumore"].as_f64().unwrap_or(d.noise_secs),
        }
    }
}

/// Contenuto di `progetto.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub system: System,
    pub variants: Vec<Variant>,
    /// Variante scelta nella scheda Correzione.
    pub current: String,
    /// Variante in ascolto (led verde; `ascolto_a` nel file).
    pub playing: String,
}

impl Default for Manifest {
    fn default() -> Self {
        let o = VarOpts::default();
        Manifest {
            system: System::default(),
            variants: vec![Variant {
                id: "v1".into(),
                name: act_session::curve_name(&o.target),
                opts: o,
                calc: None,
                verify: None,
                imported: None,
            }],
            current: "v1".into(),
            playing: "v1".into(),
        }
    }
}

impl Manifest {
    pub fn variant(&self, id: &str) -> Option<&Variant> {
        self.variants.iter().find(|v| v.id == id)
    }

    pub fn cur(&self) -> &Variant {
        self.variant(&self.current).unwrap_or(&self.variants[0])
    }

    pub fn cur_mut(&mut self) -> &mut Variant {
        let i = self.variants.iter().position(|v| v.id == self.current).unwrap_or(0);
        &mut self.variants[i]
    }

    /// Nuovo id libero (v1, v2, …).
    pub fn new_id(&self) -> String {
        (1..)
            .map(|k| format!("v{k}"))
            .find(|id| self.variant(id).is_none())
            .unwrap()
    }

    /// Nome di variante non ancora usato (`base`, `base 2`, …).
    pub fn free_name(&self, base: &str) -> String {
        (1..)
            .map(|k| {
                if k == 1 {
                    base.to_string()
                } else {
                    format!("{base} {k}")
                }
            })
            .find(|n| !self.variants.iter().any(|v| v.name == *n))
            .unwrap()
    }

    pub fn load(dir: &Path) -> Result<Manifest, String> {
        let p = dir.join(MANIFEST);
        let t = read_text(&p)?;
        let v: Value = serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))?;
        if v["formato"].as_str() != Some(FORMAT) {
            return Err(t!("{}: formato sconosciuto", "{}: unknown format", p.display()));
        }
        if v["versione"].as_u64().unwrap_or(0) > 1 {
            return Err(tr!(
                "progetto salvato da una versione più recente di ACT",
                "project saved by a newer version of ACT"
            )
            .into());
        }
        let system = System::from_json(&v["impianto"]);
        let mut variants: Vec<Variant> = v["varianti"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        let id = x["id"].as_str()?.to_string();
                        if !valid_id(&id) {
                            return None;
                        }
                        Some(Variant {
                            name: x["nome"].as_str().unwrap_or(&id).to_string(),
                            id,
                            opts: VarOpts::from_json(&x["scelte"]),
                            calc: x["calcolata_con"]
                                .is_object()
                                .then(|| VarOpts::from_json(&x["calcolata_con"])),
                            verify: x["verifica"]
                                .as_array()
                                .map(|r| r.iter().filter_map(verify_row).collect()),
                            imported: x["importata"].is_object().then(|| Imported {
                                from: x["importata"]["da"].as_str().unwrap_or("").to_string(),
                                file: x["importata"]["file"].as_str().unwrap_or("").to_string(),
                                warnings: x["importata"]["avvisi"]
                                    .as_array()
                                    .map(|a| a.iter().filter_map(|w| w.as_str().map(String::from)).collect())
                                    .unwrap_or_default(),
                            }),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if variants.is_empty() {
            variants = Manifest::default().variants;
        }
        let first = variants[0].id.clone();
        let pick = |k: &str| {
            v[k].as_str()
                .filter(|id| variants.iter().any(|x| x.id == *id))
                .map_or(first.clone(), String::from)
        };
        let (current, playing) = (pick("variante"), pick("ascolto_a"));
        Ok(Manifest {
            system,
            variants,
            current,
            playing,
        })
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let s = &self.system;
        let v = json!({
            "formato": FORMAT,
            "versione": 1,
            "programma": format!("ACT {}", env!("CARGO_PKG_VERSION")),
            "impianto": {
                "uscita": s.out, "canali": s.channels, "ingresso": s.input, "porta": s.in_port,
                "livello": s.level, "punti": s.points, "pausa": s.pause, "calibrazione": s.cal_file,
                "tipo_misura": s.kind, "secondi_rumore": s.noise_secs,
            },
            "varianti": self.variants.iter().map(|x| json!({
                "id": x.id,
                "nome": x.name,
                "scelte": x.opts.to_json(),
                "calcolata_con": x.calc.as_ref().map(VarOpts::to_json),
                "verifica": x.verify.as_ref().map(|r| r.iter().map(|r| json!({
                    "canale": pos_of(r.ch), "prima": r.before, "dopo": r.after,
                    "bassi_prima": r.before_lo, "bassi_dopo": r.after_lo,
                })).collect::<Vec<_>>()),
                "importata": x.imported.as_ref().map(|i| json!({
                    "da": i.from, "file": i.file, "avvisi": i.warnings,
                })),
            })).collect::<Vec<_>>(),
            "variante": self.current,
            "ascolto_a": self.playing,
        });
        write_atomic(&dir.join(MANIFEST), serde_json::to_string_pretty(&v).unwrap())
    }
}

fn verify_row(v: &Value) -> Option<VerifyRow> {
    Some(VerifyRow {
        ch: ch_of(v["canale"].as_str()?)?,
        before: v["prima"].as_f64()?,
        after: v["dopo"].as_f64()?,
        before_lo: v["bassi_prima"].as_f64()?,
        after_lo: v["bassi_dopo"].as_f64()?,
    })
}

/// Id di variante accettabile come nome di cartella (lettere e cifre).
fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 16 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::layout::Ch;

    #[test]
    fn impostazioni_e_progetto_salvati_e_riletti() {
        let d = std::env::temp_dir().join(format!("act-prova-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // unica prova che usa ACT_CONFIG in questo programma di prova
        unsafe { std::env::set_var("ACT_CONFIG", &d) };
        assert_eq!(AppSettings::load(), AppSettings::default());
        let mut s = AppSettings::default();
        for k in 0..12 {
            s.add_recent(Path::new(&format!("/tmp/p{k}.actk")));
        }
        s.add_recent(Path::new("/tmp/p3.actk"));
        assert_eq!(s.recent.len(), RECENT);
        assert_eq!(s.recent[0], Path::new("/tmp/p3.actk"));
        s.save().unwrap();
        assert_eq!(AppSettings::load(), s);
        // lingua: si rilegge; senza il campo, o con un valore sconosciuto, è automatica
        for (lang, code) in [
            (LangChoice::Fixed(Lingua::En), "en"),
            (LangChoice::Fixed(Lingua::It), "it"),
            (LangChoice::Auto, "auto"),
        ] {
            s.lang = lang;
            s.save().unwrap();
            assert_eq!(AppSettings::load(), s);
            let v: Value = serde_json::from_str(&read_text(&paths::settings_file()).unwrap()).unwrap();
            assert_eq!(v["lingua"], code);
        }
        for t in [
            r#"{"recenti": ["/tmp/a.actk"]}"#,
            r#"{"recenti": ["/tmp/a.actk"], "lingua": "xx"}"#,
        ] {
            std::fs::write(paths::settings_file(), t).unwrap();
            let r = AppSettings::load();
            assert_eq!(r.lang, LangChoice::Auto);
            assert_eq!(r.recent, [PathBuf::from("/tmp/a.actk")]);
        }

        let mut m = Manifest::default();
        m.system.out = "casse".into();
        m.system.cal_file = "calibrazione/umik.txt".into();
        let id = m.new_id();
        assert_eq!(id, "v2");
        assert_eq!(m.free_name("Piatta"), "Piatta 2");
        m.variants.push(Variant {
            id: id.clone(),
            name: "Più bassi".into(),
            opts: VarOpts {
                target: "music".into(),
                range_lo: Some(30.0),
                ..Default::default()
            },
            calc: Some(VarOpts::default()),
            verify: Some(vec![VerifyRow {
                ch: Ch::R,
                before: 4.2,
                after: 2.3,
                before_lo: 5.6,
                after_lo: 2.2,
            }]),
            imported: None,
        });
        m.variants.push(Variant {
            id: m.new_id(),
            name: "EasyEffects Speaker".into(),
            opts: VarOpts::default(),
            calc: None,
            verify: None,
            imported: Some(Imported {
                from: "EasyEffects".into(),
                file: "/home/x/Speaker.json".into(),
                warnings: vec!["effetto «compressor#0» non riprodotto".into()],
            }),
        });
        m.current = id.clone();
        m.playing = id;
        m.save(&d).unwrap();
        assert_eq!(Manifest::load(&d).unwrap(), m);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
