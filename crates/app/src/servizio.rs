//! Interruttore «Correzione sempre accesa»: accende e spegne il servizio `act-engine serve`, anche
//! all'accesso.
//!
//! - Installato come programma normale: l'unità systemd dell'utente `act-engine.service` (la mette il
//!   pacchetto o `install.sh`).
//! - In Flatpak systemd non si raggiunge: l'avvio all'accesso si chiede al portale Background, e il
//!   servizio si avvia da qui, staccato dalla finestra; per spegnerlo c'è `paths::service_stop_request`.

use crate::jobs::engine_path;
use act_core::{lingua, t, tr};
use act_session::paths;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const UNIT: &str = "act-engine.service";
const PORTAL: &str = "org.freedesktop.portal.Desktop";

/// Chi avvia il servizio all'accesso.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Systemd,
    Flatpak,
    /// Nessuno dei due (programma eseguito dalla cartella di compilazione, senza unità).
    None,
}

/// Risultato di un'operazione: avvio all'accesso acceso o no, oppure l'errore.
type Reply = (Kind, Result<bool, String>);

pub struct Switch {
    kind: Kind,
    /// Acceso all'accesso.
    enabled: bool,
    rx: Option<Receiver<Reply>>,
    pub error: String,
}

impl Switch {
    /// Legge lo stato (in un altro thread: `systemctl` può farsi aspettare).
    pub fn new() -> Switch {
        let mut s = Switch {
            kind: Kind::None,
            enabled: false,
            rx: None,
            error: String::new(),
        };
        s.run(|| {
            if paths::in_flatpak() {
                (Kind::Flatpak, Ok(marker().exists()))
            } else if systemctl(&["cat", UNIT]).is_ok() {
                (Kind::Systemd, Ok(systemctl(&["is-enabled", UNIT]).is_ok()))
            } else {
                (Kind::None, Ok(false))
            }
        });
        s
    }

    fn run(&mut self, f: impl FnOnce() -> Reply + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(f()));
        self.rx = Some(rx);
        self.error.clear();
    }

    pub fn poll(&mut self) {
        let Some(r) = self.rx.as_ref().map(|r| r.try_recv()) else {
            return;
        };
        match r {
            Ok((kind, r)) => {
                self.kind = kind;
                match r {
                    Ok(on) => self.enabled = on,
                    Err(e) => self.error = e,
                }
                self.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
            Err(_) => {}
        }
    }

    /// C'è qualcosa da accendere e spegnere.
    pub fn available(&self) -> bool {
        self.kind != Kind::None
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set(&mut self, on: bool) {
        let kind = self.kind;
        self.run(move || {
            let r = match kind {
                Kind::Systemd => systemctl(&[if on { "enable" } else { "disable" }, "--now", UNIT]),
                Kind::Flatpak => flatpak(on),
                Kind::None => Ok(()),
            };
            (kind, r.map(|()| on))
        });
    }
}

fn systemctl(args: &[&str]) -> Result<(), String> {
    let o = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("systemctl: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&o.stderr).trim().to_string())
    }
}

/// Il portale non dice se l'avvio all'accesso è acceso: lo si ricorda qui.
fn marker() -> std::path::PathBuf {
    paths::config_dir().join("avvio-automatico")
}

fn flatpak(on: bool) -> Result<(), String> {
    let granted = request_background(on)?;
    if !on {
        let _ = std::fs::remove_file(marker());
        return stop_service();
    }
    if !granted {
        return Err(tr!(
            "il sistema non ha dato il permesso di partire all'accesso (impostazioni delle applicazioni)",
            "the system did not allow starting at login (application settings)"
        )
        .into());
    }
    std::fs::create_dir_all(paths::config_dir()).map_err(|e| e.to_string())?;
    std::fs::write(marker(), "").map_err(|e| e.to_string())?;
    if paths::service_running() {
        Ok(())
    } else {
        start_service()
    }
}

/// Avvia il servizio staccato dalla finestra (sessione sua: resta quando la GUI si chiude).
fn start_service() -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(engine_path());
    c.args(["serve", "--retry"])
        .env(lingua::ENV, lingua::get().code())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid è ammessa fra fork ed exec
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let mut child = c
        .spawn()
        .map_err(|e| t!("servizio non avviato: {e}", "service not started: {e}"))?;
    // raccoglie il processo quando finisce, se la GUI è ancora aperta
    std::thread::spawn(move || child.wait());
    wait(
        paths::service_running,
        tr!("il servizio non parte", "the service does not start"),
    )
}

fn stop_service() -> Result<(), String> {
    if !paths::service_running() {
        return Ok(());
    }
    std::fs::write(paths::service_stop_request(), "").map_err(|e| e.to_string())?;
    wait(
        || !paths::service_running(),
        tr!("il servizio non si chiude", "the service does not close"),
    )
}

fn wait(done: impl Fn() -> bool, err: &str) -> Result<(), String> {
    let t = Instant::now();
    while !done() {
        if t.elapsed() > Duration::from_secs(8) {
            return Err(err.into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Chiede al portale Background l'avvio all'accesso (o di toglierlo). Vero se concesso.
fn request_background(on: bool) -> Result<bool, String> {
    let go = || -> zbus::Result<bool> {
        let c = Connection::session()?;
        let token = format!("act{}", std::process::id());
        let me = c.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_"));
        // ci si mette in ascolto della risposta prima di chiedere
        let path = format!(
            "/org/freedesktop/portal/desktop/request/{}/{token}",
            me.unwrap_or_default()
        );
        let req = Proxy::new(&c, PORTAL, path, "org.freedesktop.portal.Request")?;
        let mut answers = req.receive_signal("Response")?;
        let portal = Proxy::new(
            &c,
            PORTAL,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Background",
        )?;
        let opts: HashMap<&str, Value> = HashMap::from([
            ("handle_token", token.as_str().into()),
            (
                "reason",
                tr!(
                    "Tenere accesa la correzione dell'audio anche a finestra chiusa",
                    "Keep the audio correction on even with the window closed"
                )
                .into(),
            ),
            ("autostart", on.into()),
            ("commandline", vec!["act-engine", "serve", "--retry"].into()),
        ]);
        portal.call_method("RequestBackground", &("", opts))?;
        let Some(m) = answers.next() else { return Ok(false) };
        let (code, res): (u32, HashMap<String, OwnedValue>) = m.body().deserialize()?;
        let yes = |k: &str| res.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
        Ok(code == 0 && yes("background") && yes("autostart") == on)
    };
    go().map_err(|e| t!("portale Background: {e}", "Background portal: {e}"))
}
