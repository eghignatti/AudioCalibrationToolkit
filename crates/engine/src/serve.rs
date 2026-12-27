//! `act-engine serve`: il servizio che tiene accesa la correzione su tutte le uscite gestite.
//!
//! ```text
//! act-engine serve [--no-follow] [--retry]
//! ```
//!
//! - Per ogni profilo `uscite/<uscita>.json` nella cartella di configurazione (scritto dalla GUI
//!   quando si mette in ascolto una variante) avvia un engine (`act-engine --target <uscita>
//!   --profile <file>`, processo figlio): l'uscita «ACT – <uscita>» con la correzione. L'engine
//!   ricarica da solo il profilo quando il file cambia (dissolvenza). Profilo nuovo → engine nuovo;
//!   profilo tolto → engine fermato; engine caduto → riavviato (attese crescenti fino a 30 s).
//! - Come EasyEffects (spento con `--no-follow`): la predefinita resta il dispositivo vero scelto
//!   dall'utente (es. casse); il servizio sposta i flussi delle applicazioni sull'uscita ACT
//!   di quel dispositivo (`target.object` nella metadata "default", come pavucontrol). Cambiando la
//!   predefinita (cuffie) i flussi passano a «ACT – cuffie». Un flusso spostato a mano
//!   su un dispositivo gestito va sull'uscita ACT di quel dispositivo e ci resta; su un dispositivo
//!   non gestito resta dov'è. Loopback e filtri (`node.link-group`), `node.dont-move` e i nodi di ACT
//!   non si toccano. Se la predefinita è un'uscita ACT la si rimette sul dispositivo vero. Quando un
//!   flusso non ha più l'uscita ACT (servizio fermato, uscita tolta) torna a seguire la predefinita.
//! - Stato in `$XDG_RUNTIME_DIR/audio-calibration-toolkit/servizio.json` (uscite gestite) e
//!   `servizio.lock`, bloccato finché il servizio gira: la GUI lo usa per sapere che c'è (vale anche
//!   in Flatpak, dove i processi non si vedono fra loro).
//!
//! `--retry`: se PipeWire non c'è o si chiude, riprova ogni 2 s invece di uscire (dove non c'è systemd
//! a riavviarlo: Flatpak). Il file `servizio.ferma` accanto allo stato chiede di chiudere come SIGTERM.
//!
//! SIGTERM / Ctrl+C: rilascia i flussi spostati, ferma gli engine, toglie lo stato.

use crate::pw::{Client, block_signals};
use act_core::lingua::Testo;
use act_core::{t, tr};
use act_session::names::{is_act, sink_of, target_of};
use act_session::{files, paths, process};
use pipewire as pw;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const KEY: &str = "default.configured.audio.sink";
/// Predefinita effettiva, scelta dal gestore di sessione (WirePlumber) partendo da [`KEY`].
const KEY_EFFECTIVE: &str = "default.audio.sink";
/// Destinazione di un flusso (soggetto = id del nodo), come la scrive pavucontrol.
const KEY_TARGET: &str = "target.object";
const JSON: &str = "Spa:String:JSON";
const ID: &str = "Spa:Id";

/// Uscita di EasyEffects: se c'è, EasyEffects è acceso e si prende i flussi delle applicazioni.
const EASYEFFECTS: &str = "easyeffects_sink";

/// Un'uscita gestita: profilo, engine, riavvii.
struct Managed {
    file: PathBuf,
    channels: Vec<String>,
    child: Option<Child>,
    started: Instant,
    fails: u32,
    next: Instant,
}

/// Un nodo di PipeWire.
struct Node {
    name: String,
    serial: String,
    /// Flusso di un'applicazione che si può spostare: deciso dalle proprietà complete del nodo
    /// (evento `info`), perché il registro non le pubblica tutte (manca `node.link-group`).
    movable: bool,
    /// Destinazione scelta dall'applicazione stessa (`target.object` fra le proprietà).
    prop_target: Option<String>,
    /// Visto con `node.link-group` / `node.dont-move`: mai spostabile.
    blocked: bool,
}

type NodeProxies = Rc<RefCell<HashMap<u32, (pw::node::Node, pw::node::NodeListener)>>>;

/// Quel che si sa di PipeWire: nodi, predefinita, destinazioni dei flussi.
#[derive(Default)]
struct PwState {
    nodes: HashMap<u32, Node>,
    configured: Option<String>,
    effective: Option<String>,
    /// `target.object` di ogni flusso nella metadata.
    targets: HashMap<u32, String>,
    /// Quel che ha scritto il servizio (per riconoscere gli spostamenti fatti dall'utente).
    ours: HashMap<u32, String>,
    /// Dispositivo vero scelto a mano per un flusso.
    pinned: HashMap<u32, String>,
    metadata: Option<(pw::metadata::Metadata, pw::metadata::MetadataListener)>,
}

impl PwState {
    fn serial_of(&self, name: &str) -> Option<String> {
        self.nodes.values().find(|n| n.name == name).map(|n| n.serial.clone())
    }
    /// Nome del nodo da un valore di `target.object` (numero di serie o nome).
    fn resolve(&self, v: &str) -> Option<String> {
        if v.parse::<u64>().is_ok() {
            self.nodes.values().find(|n| n.serial == v).map(|n| n.name.clone())
        } else {
            Some(v.to_string())
        }
    }
    fn set_default(&self, name: &str) {
        if let Some((m, _)) = &self.metadata {
            let v = serde_json::json!({ "name": name }).to_string();
            m.set_property(0, KEY, Some(JSON), Some(&v));
        }
    }
    fn set_target(&mut self, id: u32, serial: Option<&str>) {
        if let Some((m, _)) = &self.metadata {
            m.set_property(id, KEY_TARGET, serial.map(|_| ID), serial);
        }
        match serial {
            Some(v) => self.ours.insert(id, v.to_string()),
            None => self.ours.remove(&id),
        };
    }
}

/// Profili nella cartella delle uscite: nome del nodo → (file, canali).
fn scan(dir: &Path, bad: &mut BTreeMap<PathBuf, String>) -> BTreeMap<String, (PathBuf, Vec<String>)> {
    let mut out = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        match files::load_profile(&p) {
            Ok(prof) => {
                bad.remove(&p);
                // nome vero del nodo dal file .info (il nome del file può avere caratteri cambiati)
                let name = std::fs::read_to_string(p.with_extension("info"))
                    .ok()
                    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                    .and_then(|v| v["uscita"].as_str().map(String::from))
                    .or_else(|| p.file_stem().map(|s| s.to_string_lossy().to_string()));
                if let Some(n) = name {
                    out.insert(n, (p, prof.outputs));
                }
            }
            Err(e) => {
                if bad.get(&p) != Some(&e) {
                    eprintln!(
                        "{}",
                        t!(
                            "profilo non valido, uscita non gestita: {e}",
                            "invalid profile, output not managed: {e}"
                        )
                    );
                    bad.insert(p, e);
                }
            }
        }
    }
    out
}

/// Percorso di `act-engine`, letto una volta sola all'avvio: se il file viene sostituito mentre il
/// servizio gira (aggiornamento, ricompilazione) `current_exe` darebbe «… (deleted)» e un engine
/// caduto non ripartirebbe più.
fn exe() -> Result<&'static Path, String> {
    static EXE: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().map_err(|e| e.to_string()))
        .as_deref()
        .map_err(Clone::clone)
}

fn spawn(out: &str, m: &Managed) -> Result<Child, String> {
    let mut c = Command::new(exe()?)
        .arg("--target")
        .arg(out)
        .arg("--channels")
        .arg(m.channels.join(","))
        .arg("--profile")
        .arg(&m.file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| t!("engine per {out} non avviato: {e}", "engine for {out} not started: {e}"))?;
    // messaggi dell'engine con il nome dell'uscita davanti
    if let Some(err) = c.stderr.take() {
        let tag = out.to_string();
        std::thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("[{tag}] {l}");
            }
        });
    }
    Ok(c)
}

fn stop(out: &str, c: &mut Child) {
    if !process::stop(c, Duration::from_secs(3)) {
        eprintln!(
            "{}",
            t!(
                "engine per {out} non si chiude: fermato a forza",
                "engine for {out} does not close: killed"
            )
        );
    }
}

fn write_status(outs: &[String], ee: bool) {
    let v = serde_json::json!({ "uscite": outs, "easyeffects": ee });
    if let Err(e) = files::write_atomic(&paths::service_status(), v.to_string()) {
        eprintln!(
            "{}",
            t!("stato del servizio non scritto: {e}", "service status not written: {e}")
        );
    }
}

pub fn main(args: Vec<String>) -> Result<(), String> {
    let (mut follow, mut retry) = (true, false);
    for a in &args {
        match a.as_str() {
            "--no-follow" => follow = false,
            "--retry" => retry = true,
            "-h" | "--help" => {
                println!("act-engine serve [--no-follow] [--retry]\n\n{}", HELP);
                return Ok(());
            }
            x => return Err(t!("opzione sconosciuta: {x}", "unknown option: {x}")),
        }
    }
    // un servizio solo: il blocco sul file resta finché il processo vive (chiuso da `exec`)
    let lock = paths::lock_service()?;
    let me = exe()?;
    let _ = std::fs::remove_file(paths::service_stop_request());
    let r = serve(follow);
    let Err(e) = &r else { return r };
    if !retry || !wait_retry(e) {
        return r;
    }
    // processo nuovo: niente resti della connessione caduta
    drop(lock);
    use std::os::unix::process::CommandExt;
    Err(Command::new(me).arg("serve").args(&args).exec().to_string())
}

/// Aspetta 2 s prima di riprovare; falso se intanto arriva la richiesta di chiudere.
fn wait_retry(why: &str) -> bool {
    eprintln!("{}", t!("{why}: riprovo fra 2 s", "{why}: trying again in 2 s"));
    // SAFETY: SIGINT e SIGTERM sono già bloccati (`block_signals`); si aspettano qui
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        let t = libc::timespec { tv_sec: 2, tv_nsec: 0 };
        libc::sigtimedwait(&set, std::ptr::null_mut(), &t) < 0 && !paths::service_stop_request().exists()
    }
}

fn serve(follow: bool) -> Result<(), String> {
    block_signals();
    let cl = Client::connect()?;
    let mainloop = cl.mainloop.clone();
    let registry = cl.registry()?;

    let st: Rc<RefCell<PwState>> = Rc::new(RefCell::new(PwState::default()));
    let proxies: NodeProxies = Rc::default();
    let _reg = registry
        .add_listener_local()
        .global({
            let (st, weak, proxies) = (st.clone(), registry.downgrade(), proxies.clone());
            move |g| {
                let Some(props) = g.props else { return };
                match g.type_ {
                    pw::types::ObjectType::Node => {
                        let name = props.get("node.name").unwrap_or("").to_string();
                        let stream = props.get("media.class") == Some("Stream/Output/Audio") && !is_act(&name);
                        let serial = props.get("object.serial").unwrap_or("").to_string();
                        st.borrow_mut().nodes.insert(
                            g.id,
                            Node {
                                name,
                                serial,
                                movable: false,
                                prop_target: None,
                                blocked: false,
                            },
                        );
                        // flusso di uscita: si leggono tutte le proprietà prima di poterlo spostare
                        if stream {
                            let Some(reg) = weak.upgrade() else { return };
                            let Ok(node) = reg.bind::<pw::node::Node, _>(g) else {
                                return;
                            };
                            let (st2, id) = (st.clone(), g.id);
                            let l = node
                                .add_listener_local()
                                .info(move |info| {
                                    // solo gli eventi che portano le proprietà; il primo le porta tutte
                                    if !info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
                                        return;
                                    }
                                    let Some(p) = info.props() else { return };
                                    let mut s = st2.borrow_mut();
                                    if let Some(n) = s.nodes.get_mut(&id) {
                                        // un nodo visto una volta come parte di un loopback/filtro, o
                                        // da non spostare, non si sposta mai (prudenza: un giro chiuso)
                                        if p.get("node.link-group").is_some()
                                            || p.get("node.dont-move") == Some("true")
                                            || p.get("node.name").is_some_and(is_act)
                                        {
                                            n.blocked = true;
                                        }
                                        n.movable = !n.blocked;
                                        if let Some(t) = p.get("target.object") {
                                            n.prop_target = Some(t.to_string());
                                        }
                                        if std::env::var_os("ACT_DEBUG").is_some() {
                                            eprintln!(
                                                "info {id} {} movable {} target {:?}",
                                                n.name, n.movable, n.prop_target
                                            );
                                        }
                                    }
                                })
                                .register();
                            proxies.borrow_mut().insert(g.id, (node, l));
                        }
                    }
                    pw::types::ObjectType::Metadata => {
                        if props.get("metadata.name") != Some("default") || st.borrow().metadata.is_some() {
                            return;
                        }
                        let Some(reg) = weak.upgrade() else { return };
                        let Ok(m) = reg.bind::<pw::metadata::Metadata, _>(g) else {
                            return;
                        };
                        let st2 = st.clone();
                        let l = m
                            .add_listener_local()
                            .property(move |subject, key, _, value| {
                                if subject != 0 {
                                    let mut s = st2.borrow_mut();
                                    if key == Some(KEY_TARGET) || key.is_none() {
                                        match value.filter(|_| key.is_some()) {
                                            Some(v) => s.targets.insert(subject, v.to_string()),
                                            None => s.targets.remove(&subject),
                                        };
                                    }
                                } else {
                                    let name = value
                                        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
                                        .and_then(|v| v["name"].as_str().map(String::from));
                                    let mut s = st2.borrow_mut();
                                    match key {
                                        Some(KEY) => s.configured = name,
                                        Some(KEY_EFFECTIVE) => s.effective = name,
                                        None => (s.configured, s.effective) = (None, None),
                                        _ => {}
                                    }
                                }
                                0
                            })
                            .register();
                        st.borrow_mut().metadata = Some((m, l));
                    }
                    _ => {}
                }
            }
        })
        .global_remove({
            let (st, proxies) = (st.clone(), proxies.clone());
            move |id| {
                proxies.borrow_mut().remove(&id);
                let mut s = st.borrow_mut();
                s.nodes.remove(&id);
                s.ours.remove(&id);
                s.pinned.remove(&id);
            }
        })
        .register();

    let dir = paths::outputs_dir();
    eprintln!(
        "{}",
        t!(
            "servizio ACT acceso: profili in {}{}",
            "ACT service on: profiles in {}{}",
            dir.display(),
            if follow {
                tr!(
                    "; i suoni vanno sull'uscita ACT del dispositivo predefinito",
                    "; sounds go to the ACT output of the default device"
                )
            } else {
                ""
            }
        )
    );
    let managed: Rc<RefCell<BTreeMap<String, Managed>>> = Rc::default();
    let stopping: Rc<RefCell<Option<Instant>>> = Rc::default();
    let bad: RefCell<BTreeMap<PathBuf, String>> = RefCell::default();
    let last_status: RefCell<Option<(Vec<String>, bool)>> = RefCell::default();
    let last_default: RefCell<Option<String>> = RefCell::default();

    let timer = mainloop.loop_().add_timer({
        let (managed, st, stopping, ml) = (managed.clone(), st.clone(), stopping.clone(), mainloop.clone());
        move |_| {
            let now = Instant::now();
            let mut man = managed.borrow_mut();
            // chiusura: i flussi sono già stati rilasciati, si fermano gli engine
            if let Some(t) = *stopping.borrow() {
                if now.duration_since(t) > Duration::from_millis(300) {
                    for (out, m) in man.iter_mut() {
                        if let Some(c) = &mut m.child {
                            stop(out, c);
                        }
                    }
                    ml.quit();
                }
                return;
            }
            let want = scan(&dir, &mut bad.borrow_mut());
            // uscite non più gestite
            let gone: Vec<String> = man.keys().filter(|k| !want.contains_key(*k)).cloned().collect();
            for out in gone {
                let mut m = man.remove(&out).unwrap();
                if let Some(c) = &mut m.child {
                    stop(&out, c);
                }
                eprintln!("{}", t!("{out}: non più gestita", "{out}: no longer managed"));
            }
            for (out, (file, channels)) in want {
                let m = man.entry(out.clone()).or_insert_with(|| Managed {
                    file: file.clone(),
                    channels: channels.clone(),
                    child: None,
                    started: now,
                    fails: 0,
                    next: now,
                });
                // canali diversi (o file spostato): engine nuovo
                if m.channels != channels || m.file != file {
                    if let Some(c) = &mut m.child {
                        stop(&out, c);
                    }
                    m.child = None;
                    m.channels = channels;
                    m.file = file;
                    m.next = now;
                }
                if let Some(c) = &mut m.child {
                    if let Ok(Some(s)) = c.try_wait() {
                        m.fails = if now.duration_since(m.started) > Duration::from_secs(10) {
                            1
                        } else {
                            m.fails + 1
                        };
                        let wait = Duration::from_secs((1u64 << m.fails.min(5)).min(30));
                        eprintln!("{}", t!("{out}: engine uscito ({s}); riparte fra {} s", "{out}: engine exited ({s}); restarting in {} s", wait.as_secs()));
                        m.child = None;
                        m.next = now + wait;
                    }
                }
                // un altro ACT (per esempio Flatpak e pacchetto insieme) ha già questa uscita: due
                // engine sulla stessa uscita correggerebbero due volte
                if m.child.is_none() && now >= m.next && st.borrow().serial_of(&sink_of(&out)).is_some() {
                    if m.fails == 0 {
                        eprintln!("{}", t!("{out}: «ACT – {out}» c'è già, di un altro ACT acceso: aspetto che si chiuda", "{out}: «ACT – {out}» already exists, from another running ACT: waiting for it to close"));
                    }
                    m.fails = m.fails.max(1);
                    m.next = now + Duration::from_secs(2);
                }
                if m.child.is_none() && now >= m.next {
                    match spawn(&out, m) {
                        Ok(c) => {
                            m.child = Some(c);
                            m.started = now;
                        }
                        Err(e) => {
                            eprintln!("{e}");
                            m.next = now + Duration::from_secs(30);
                        }
                    }
                }
            }
            if follow {
                follow_default(&mut st.borrow_mut(), &man, &last_default);
            }
            let ee = st.borrow().serial_of(EASYEFFECTS).is_some();
            let status = (man.keys().cloned().collect::<Vec<_>>(), ee);
            if last_status.borrow().as_ref() != Some(&status) {
                if ee && !last_status.borrow().as_ref().is_some_and(|s| s.1) {
                    eprintln!("{}", t!("EasyEffects è acceso: si prende i suoni delle applicazioni, che non passano da ACT", "EasyEffects is running: it takes the sound of the applications, which does not go through ACT"));
                }
                write_status(&status.0, ee);
                *last_status.borrow_mut() = Some(status);
            }
        }
    });
    timer
        .update_timer(Some(Duration::from_millis(50)), Some(Duration::from_millis(300)))
        .into_result()
        .ok();

    let quit = {
        let (st, stopping) = (st.clone(), stopping.clone());
        move || {
            if stopping.borrow().is_some() {
                return;
            }
            // i flussi spostati tornano al dispositivo scelto a mano o alla predefinita, prima che
            // le uscite ACT spariscano
            release_all(&mut st.borrow_mut());
            *stopping.borrow_mut() = Some(Instant::now());
        }
    };
    let _signals = cl.on_quit(quit.clone());
    // chiusura chiesta con il file (vedi `paths::service_stop_request`)
    let stop_file = mainloop.loop_().add_timer(move |_| {
        if std::fs::remove_file(paths::service_stop_request()).is_ok() {
            quit();
        }
    });
    let every = Some(Duration::from_millis(500));
    stop_file.update_timer(every, every).into_result().ok();
    let r = cl.run();
    drop((timer, stop_file));
    // PipeWire caduto: gli engine finiscono da soli, ma non si lasciano figli in giro
    for (out, m) in managed.borrow_mut().iter_mut() {
        if let Some(c) = &mut m.child {
            stop(out, c);
        }
    }
    let _ = std::fs::remove_file(paths::service_status());
    eprintln!("{}", t!("servizio ACT spento", "ACT service off"));
    r
}

/// Predefinita sul dispositivo vero e flussi sull'uscita ACT giusta (vedi l'inizio del file).
fn follow_default(s: &mut PwState, man: &BTreeMap<String, Managed>, last: &RefCell<Option<String>>) {
    if s.metadata.is_none() {
        return;
    }
    // la predefinita scelta è un'uscita ACT (scelta nel pannello audio, o lasciata dalla versione di
    // prima): si rimette il dispositivo vero, i suoni passano comunque dalla correzione
    if let Some(base) = s.configured.as_deref().and_then(target_of).map(String::from) {
        if s.serial_of(&base).is_some() {
            s.set_default(&base);
            s.configured = Some(base.clone());
            eprintln!(
                "{}",
                t!(
                    "uscita predefinita rimessa su {base} (l'uscita ACT la sceglie il servizio)",
                    "default output set back to {base} (the service picks the ACT output)"
                )
            );
        }
    }
    let def = s.effective.clone().or_else(|| s.configured.clone());
    let def_out = def.as_deref().map(|d| target_of(d).unwrap_or(d).to_string());
    // uscita ACT pronta di un dispositivo: engine acceso e nodo presente
    let act_serial = |s: &PwState, out: &str| -> Option<String> {
        man.get(out)
            .and_then(|m| m.child.as_ref())
            .and_then(|_| s.serial_of(&sink_of(out)))
    };
    if *last.borrow() != def_out {
        if let Some(d) = &def_out {
            if act_serial(s, d).is_some() {
                eprintln!(
                    "{}",
                    t!(
                        "uscita predefinita {d}: suoni su «ACT – {d}»",
                        "default output {d}: sound on «ACT – {d}»"
                    )
                );
            } else if man.contains_key(d) {
                eprintln!(
                    "{}",
                    t!(
                        "uscita predefinita {d}: l'uscita ACT non è ancora pronta",
                        "default output {d}: the ACT output is not ready yet"
                    )
                );
            } else {
                eprintln!(
                    "{}",
                    t!(
                        "uscita predefinita {d}: senza ACT (nessun profilo)",
                        "default output {d}: without ACT (no profile)"
                    )
                );
            }
        }
        *last.borrow_mut() = def_out.clone();
    }
    let streams: Vec<u32> = s.nodes.iter().filter(|(_, n)| n.movable).map(|(id, _)| *id).collect();
    for id in streams {
        let cur = s.targets.get(&id).cloned();
        let cur_name = cur.as_deref().and_then(|v| s.resolve(v));
        match &cur {
            // scritto da altri (l'utente, o WirePlumber che ricorda l'ultima scelta)
            Some(c) if s.ours.get(&id) != Some(c) => {
                s.ours.remove(&id);
                match cur_name.as_deref() {
                    Some(n) if target_of(n).is_some() => {
                        s.pinned.remove(&id);
                    }
                    Some(n) if s.serial_of(n).is_some() => {
                        let before = s.pinned.insert(id, n.to_string());
                        if before.as_deref() != Some(n) && !man.contains_key(n) {
                            let name = s.nodes.get(&id).map(|n| n.name.as_str()).unwrap_or_default();
                            eprintln!(
                                "{}",
                                t!(
                                    "«{name}» mandato da altri su {n}: resta lì, senza ACT",
                                    "«{name}» sent to {n} by something else: it stays there, without ACT"
                                )
                            );
                        }
                    }
                    _ => {}
                }
            }
            None => {
                s.ours.remove(&id);
                s.pinned.remove(&id);
                // destinazione scelta dall'applicazione: un dispositivo vero vale come scelta a mano,
                // un'altra cosa (nodo sconosciuto, un filtro…) si lascia stare
                if let Some(t) = s.nodes.get(&id).and_then(|n| n.prop_target.clone()) {
                    match s.resolve(&t) {
                        Some(n) if target_of(&n).is_some() => {}
                        Some(n) if man.contains_key(&n) => {
                            s.pinned.insert(id, n);
                        }
                        _ => continue,
                    }
                }
            }
            _ => {}
        }
        // la destinazione scelta non c'è più (un altro programma di effetti chiuso, una scheda
        // staccata) e non è gestita: la scelta decade, il flusso torna a seguire la predefinita
        if s.pinned
            .get(&id)
            .is_some_and(|p| !man.contains_key(p) && s.serial_of(p).is_none())
        {
            s.pinned.remove(&id);
        }
        let want_out = s.pinned.get(&id).cloned().or_else(|| def_out.clone());
        let want = want_out.as_deref().and_then(|o| act_serial(s, o));
        let name = s.nodes.get(&id).map(|n| n.name.clone()).unwrap_or_default();
        match want {
            Some(ser) => {
                if cur.as_deref() != Some(ser.as_str()) {
                    s.set_target(id, Some(&ser));
                    eprintln!("«{name}» → ACT – {}", want_out.unwrap_or_default());
                }
            }
            None => {
                // niente uscita ACT: al dispositivo scelto a mano, o di nuovo alla predefinita
                if let Some(p) = s.pinned.get(&id).cloned().filter(|_| cur.is_some()) {
                    if let Some(ser) = s.serial_of(&p) {
                        if cur.as_deref() != Some(ser.as_str()) {
                            s.set_target(id, Some(&ser));
                            eprintln!("«{name}» → {p}");
                        }
                    }
                } else if cur.is_some()
                    && (s.ours.contains_key(&id) || cur_name.as_deref().and_then(target_of).is_some())
                {
                    s.set_target(id, None);
                    eprintln!("{}", t!("«{name}» → predefinita", "«{name}» → default"));
                }
            }
        }
    }
}

/// Alla chiusura: ogni flusso spostato dal servizio torna al dispositivo scelto a mano o alla
/// predefinita.
fn release_all(s: &mut PwState) {
    let ids: Vec<u32> = s.ours.keys().copied().collect();
    for id in ids {
        let back = s.pinned.get(&id).and_then(|p| s.serial_of(p));
        s.set_target(id, back.as_deref());
    }
}

const HELP: Testo = Testo(
    "Tiene accesa la correzione su ogni uscita che ha un profilo in
~/.config/audio-calibration-toolkit/uscite/ (uno per uscita, scritto dalla GUI): per ognuna
l'uscita «ACT – <uscita>». Come EasyEffects: la predefinita resta il dispositivo che scegli, e i
suoni delle applicazioni vanno sull'uscita ACT di quel dispositivo (--no-follow per non spostarli);
quando il servizio si ferma tornano al dispositivo.",
    "Keeps the correction on for every output that has a profile in
~/.config/audio-calibration-toolkit/uscite/ (one per output, written by the window): each one gets
the output «ACT – <output>». Like EasyEffects: the default stays the device you choose, and the
sound of the applications goes to the ACT output of that device (--no-follow not to move it);
when the service stops it goes back to the device.",
);
