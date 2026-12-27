//! Processi figli di `act-engine` (misure, engine di correzione, elenco dei dispositivi) con le
//! righe che scrivono, lette da un thread.

use act_core::lingua::{self, Testo};
use act_core::tr;
use act_session::process;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Percorso di `act-engine`: `ACT_ENGINE`, poi accanto a questo programma, poi nel PATH.
pub fn engine_path() -> PathBuf {
    if let Some(p) = std::env::var_os("ACT_ENGINE") {
        return p.into();
    }
    if let Ok(me) = std::env::current_exe() {
        let p = me.with_file_name("act-engine");
        if p.exists() {
            return p;
        }
    }
    "act-engine".into()
}

/// Un processo in corso, con le sue righe (stdout e stderr insieme, nell'ordine di arrivo).
pub struct Job {
    child: Child,
    lines: Arc<Mutex<Vec<String>>>,
    out: Arc<Mutex<String>>,
    pub label: Testo,
    pub started: Instant,
    status: Option<ExitStatus>,
}

impl Job {
    pub fn spawn(label: Testo, args: &[String]) -> Result<Job, String> {
        let exe = engine_path();
        let mut child = Command::new(&exe)
            .args(args)
            // i suoi messaggi nella lingua della finestra
            .env(lingua::ENV, lingua::get().code())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        let lines = Arc::new(Mutex::new(vec![format!("$ act-engine {}", args.join(" "))]));
        let out = Arc::new(Mutex::new(String::new()));
        if let Some(mut so) = child.stdout.take() {
            let out = out.clone();
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = so.read_to_string(&mut s);
                out.lock().unwrap().push_str(&s);
            });
        }
        if let Some(se) = child.stderr.take() {
            let lines = lines.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(se).lines().map_while(Result::ok) {
                    lines.lock().unwrap().push(l);
                }
            });
        }
        Ok(Job {
            child,
            lines,
            out,
            label,
            started: Instant::now(),
            status: None,
        })
    }

    /// Finito? (`Some(true)` = uscito bene)
    pub fn done(&mut self) -> Option<bool> {
        if self.status.is_none() {
            if let Ok(Some(s)) = self.child.try_wait() {
                self.status = Some(s);
            }
        }
        self.status.map(|s| s.success())
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    pub fn stdout(&self) -> String {
        self.out.lock().unwrap().clone()
    }

    /// Chiede di fermarsi (l'engine chiude in ordine e toglie i suoi nodi).
    pub fn stop(&mut self) {
        if self.status.is_none() {
            process::terminate(&mut self.child);
        }
    }

    /// Ferma e aspetta (al massimo `max`), poi uccide.
    pub fn stop_wait(&mut self, max: Duration) {
        if self.done().is_none() {
            process::stop(&mut self.child, max);
            self.done();
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop_wait(Duration::from_secs(3));
    }
}

/// Dispositivo audio (da `act-engine devices --json`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    pub class: String,
    pub ports: Vec<Port>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Port {
    pub name: String,
    pub channel: String,
    pub out: bool,
    pub monitor: bool,
}

/// Dispositivi e predefiniti del sistema.
#[derive(Clone, Debug, Default)]
pub struct Devices {
    pub list: Vec<Device>,
    pub sink: Option<String>,
    pub source: Option<String>,
}

impl Device {
    pub fn is_sink(&self) -> bool {
        self.class == "Audio/Sink"
    }
    pub fn is_source(&self) -> bool {
        self.class.starts_with("Audio/Source") || self.class == "Audio/Duplex"
    }
    /// Canali delle porte di riproduzione.
    pub fn playback_channels(&self) -> Vec<String> {
        self.ports
            .iter()
            .filter(|p| !p.out && !p.channel.is_empty())
            .map(|p| p.channel.clone())
            .collect()
    }
    /// Canali di partenza: FL e FR se ci sono, altrimenti i primi due (schede senza posizioni).
    pub fn stereo_channels(&self) -> Vec<String> {
        let all = self.playback_channels();
        let lr = ["FL".to_string(), "FR".to_string()];
        if lr.iter().all(|c| all.contains(c)) {
            lr.to_vec()
        } else {
            all.into_iter().take(2).collect()
        }
    }
    /// Porte di cattura (non monitor).
    pub fn capture_ports(&self) -> Vec<String> {
        self.ports
            .iter()
            .filter(|p| p.out && !p.monitor)
            .map(|p| p.name.clone())
            .collect()
    }
}

pub fn parse_devices(json: &str) -> Result<Devices, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let s = |x: &serde_json::Value, k: &str| x[k].as_str().unwrap_or("").to_string();
    let list = v["nodi"]
        .as_array()
        .ok_or(tr!("risposta non valida", "invalid reply"))?
        .iter()
        .map(|n| Device {
            name: s(n, "nome"),
            description: s(n, "descrizione"),
            class: s(n, "classe"),
            ports: n["porte"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|p| Port {
                            name: s(p, "nome"),
                            channel: s(p, "canale"),
                            out: p["uscita"].as_bool().unwrap_or(false),
                            monitor: p["monitor"].as_bool().unwrap_or(false),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect();
    let d = |k: &str| v[k].as_str().map(String::from);
    Ok(Devices {
        list,
        sink: d("uscita"),
        source: d("ingresso"),
    })
}
