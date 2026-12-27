//! Collegamento a PipeWire.
//!
//! Schema di EasyEffects: un sink virtuale (`support.null-audio-sink`) dove le applicazioni
//! suonano; un nodo filtro (`pw_filter`, porte DSP `f32` mono) che esegue la catena; i
//! collegamenti monitor del sink → ingressi del filtro → uscita vera, creati da qui e rifatti se
//! l'uscita sparisce e ricompare. Tutto quello che si crea sparisce quando il programma esce
//! (`object.linger` falso): nessuna configurazione di PipeWire viene toccata.
//!
//! `pw_filter` non è coperto da pipewire-rs 0.10: si usa `pipewire-sys` direttamente.

use crate::rt::{MAX_CYCLE, MAX_PORTS};
use act_core::{t, tr};
use pipewire as pw;
use pw::spa::sys as spa_sys;
use pw::sys as pw_sys;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::rc::Rc;

/// Connessione a PipeWire con il suo ciclo principale. Se PipeWire si chiude il ciclo finisce e
/// [`Client::run`] dà errore (altrimenti il programma resterebbe acceso senza fare nulla).
pub struct Client {
    pub mainloop: pw::main_loop::MainLoopRc,
    _context: pw::context::ContextRc,
    pub core: pw::core::CoreRc,
    lost: Rc<Cell<bool>>,
    _errors: pw::core::Listener,
}

impl Client {
    pub fn connect() -> Result<Client, String> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
        // in Flatpak WirePlumber dà i permessi per spostare i flussi solo a chi si dichiara gestore
        // (come fa EasyEffects); fuori dal Flatpak non cambia nulla
        let props = pw::properties::properties! { "media.category" => "Manager" };
        let context = pw::context::ContextRc::new(&mainloop, Some(props)).map_err(|e| e.to_string())?;
        let core = context
            .connect_rc(None)
            .map_err(|e| t!("PipeWire non raggiungibile: {e}", "cannot reach PipeWire: {e}"))?;
        let lost = Rc::new(Cell::new(false));
        let errors = core
            .add_listener_local()
            .error({
                let (lost, ml) = (lost.clone(), mainloop.clone());
                move |id, _, res, msg| {
                    if id == pw::core::PW_ID_CORE && res == -libc::EPIPE {
                        lost.set(true);
                        ml.quit();
                    } else if std::env::var_os("ACT_DEBUG").is_some() {
                        eprintln!(
                            "{}",
                            t!(
                                "PipeWire: oggetto {id}: {msg} ({res})",
                                "PipeWire: object {id}: {msg} ({res})"
                            )
                        );
                    }
                }
            })
            .register();
        Ok(Client {
            mainloop,
            _context: context,
            core,
            lost,
            _errors: errors,
        })
    }

    /// Registro nuovo: chi ci si mette in ascolto riceve anche gli oggetti che ci sono già.
    pub fn registry(&self) -> Result<pw::registry::RegistryRc, String> {
        self.core.get_registry_rc().map_err(|e| e.to_string())
    }

    /// SIGINT e SIGTERM chiamano `f` nel ciclo principale (finché i valori restituiti vivono).
    /// Prima di tutto, all'avvio del programma, ci vuole [`block_signals`].
    pub fn on_quit(&self, f: impl Fn() + Clone + 'static) -> [pw::loop_::SignalSource<'_>; 2] {
        let l = self.mainloop.loop_();
        [
            l.add_signal_local(pw::loop_::Signal::INT, f.clone()),
            l.add_signal_local(pw::loop_::Signal::TERM, f),
        ]
    }

    /// Fa girare il ciclo principale finché qualcuno lo ferma.
    pub fn run(&self) -> Result<(), String> {
        self.mainloop.run();
        if self.lost.get() {
            Err(tr!("connessione a PipeWire persa", "connection to PipeWire lost").into())
        } else {
            Ok(())
        }
    }
}

/// Blocca SIGINT e SIGTERM in tutti i thread (anche quelli che PipeWire crea dopo): li riceve
/// solo il ciclo principale, che chiude in ordine. Senza, un segnale arrivato a un thread di
/// PipeWire chiuderebbe il processo di colpo.
pub fn block_signals() {
    // SAFETY: chiamate POSIX su una maschera locale, prima di creare altri thread.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

/// Un ciclo del grafo visto dal nodo.
#[derive(Clone, Copy, Debug)]
pub struct Cycle {
    /// Frequenza del grafo.
    pub rate: u32,
    /// Campioni del ciclo.
    pub n: usize,
    /// Posizione dell'orologio del grafo (campioni): un salto rispetto al ciclo prima vuol dire
    /// cicli persi.
    pub position: u64,
    /// Uscite che hanno un buffer (bit k = porta d'uscita k collegata).
    pub outs_linked: u64,
}

/// Quello che gira nel thread audio di un [`FilterNode`]: niente allocazioni, niente lock.
pub trait Process: Send + 'static {
    /// `inputs[k]` manca se la porta d'ingresso k non è collegata; le uscite non collegate
    /// puntano a un buffer di scarto (vedi `Cycle::outs_linked`).
    fn process(&mut self, cycle: &Cycle, inputs: &[Option<&[f32]>], outputs: &mut [&mut [f32]]);
}

/// Una porta del nodo filtro.
#[derive(Clone, Debug)]
pub struct PortSpec {
    pub name: String,
    /// Posizione del canale (`audio.channel`), per esempio FL o MONO.
    pub channel: String,
}

impl PortSpec {
    pub fn new(name: impl Into<String>, channel: impl Into<String>) -> Self {
        PortSpec {
            name: name.into(),
            channel: channel.into(),
        }
    }
}

/// Dati del thread audio: chi elabora e le porte.
struct Data<P> {
    proc: P,
    inports: Vec<*mut c_void>,
    outports: Vec<*mut c_void>,
    /// Uscite non collegate: si scrive qui.
    scratch: Vec<Vec<f32>>,
}

unsafe extern "C" fn on_process<P: Process>(data: *mut c_void, position: *mut spa_sys::spa_io_position) {
    if data.is_null() || position.is_null() {
        return;
    }
    // SAFETY: `data` è il `Data` in scatola di `FilterNode`, usato solo da questo thread finché
    // il filtro esiste; `position` è valido per la durata della chiamata.
    let (d, pos) = unsafe { (&mut *(data as *mut Data<P>), &*position) };
    let n = (pos.clock.duration as usize).min(MAX_CYCLE);
    let Data {
        proc,
        inports,
        outports,
        scratch,
    } = d;
    let mut ins: [Option<&[f32]>; MAX_PORTS] = [None; MAX_PORTS];
    for (slot, p) in ins.iter_mut().zip(inports.iter()) {
        // SAFETY: porta creata da `pw_filter_add_port`; il buffer vale `n` campioni o è nullo.
        let b = unsafe { pw_sys::pw_filter_get_dsp_buffer(*p, n as u32) } as *const f32;
        if !b.is_null() {
            *slot = Some(unsafe { std::slice::from_raw_parts(b, n) });
        }
    }
    let mut outs: [&mut [f32]; MAX_PORTS] = Default::default();
    let mut linked = 0u64;
    for (k, ((slot, p), s)) in outs.iter_mut().zip(outports.iter()).zip(scratch.iter_mut()).enumerate() {
        let b = unsafe { pw_sys::pw_filter_get_dsp_buffer(*p, n as u32) } as *mut f32;
        *slot = if b.is_null() {
            &mut s[..n]
        } else {
            linked |= 1 << k;
            unsafe { std::slice::from_raw_parts_mut(b, n) }
        };
    }
    let cycle = Cycle {
        rate: pos.clock.rate.denom,
        n,
        position: pos.clock.position,
        outs_linked: linked,
    };
    let k = outports.len();
    proc.process(&cycle, &ins[..inports.len()], &mut outs[..k]);
}

unsafe extern "C" fn on_state(
    _data: *mut c_void,
    _old: pw_sys::pw_filter_state,
    state: pw_sys::pw_filter_state,
    error: *const std::os::raw::c_char,
) {
    if state == pw_sys::pw_filter_state_PW_FILTER_STATE_ERROR {
        let msg = if error.is_null() {
            String::from("?")
        } else {
            unsafe { std::ffi::CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        };
        eprintln!("{}", t!("filtro: errore: {msg}", "filter: error: {msg}"));
    }
}

fn events<P: Process>() -> pw_sys::pw_filter_events {
    pw_sys::pw_filter_events {
        version: pw_sys::PW_VERSION_FILTER_EVENTS,
        destroy: None,
        state_changed: Some(on_state),
        io_changed: None,
        param_changed: None,
        add_buffer: None,
        remove_buffer: None,
        process: Some(on_process::<P>),
        drained: None,
        command: None,
    }
}

/// Nodo filtro (`pw_filter`) con porte DSP f32 mono.
pub struct FilterNode<P: Process> {
    filter: *mut pw_sys::pw_filter,
    _events: Box<pw_sys::pw_filter_events>,
    _hook: Box<spa_sys::spa_hook>,
    data: Option<Box<Data<P>>>,
}

impl<P: Process> FilterNode<P> {
    pub fn new(
        core: &pw::core::Core,
        name: &str,
        description: &str,
        inputs: &[PortSpec],
        outputs: &[PortSpec],
        proc: P,
    ) -> Result<Self, String> {
        if inputs.len() > MAX_PORTS || outputs.len() > MAX_PORTS {
            return Err(tr!("troppe porte", "too many ports").into());
        }
        let mut props = pw::properties::PropertiesBox::new();
        props.insert("media.type", "Audio");
        props.insert("media.category", "Filter");
        props.insert("media.role", "DSP");
        props.insert("node.name", name);
        props.insert("node.description", description);
        let cname = CString::new(name).map_err(|e| e.to_string())?;
        // SAFETY: core valido; le proprietà passano a `pw_filter_new`.
        let filter = unsafe { pw_sys::pw_filter_new(core.as_raw_ptr(), cname.as_ptr(), props.into_raw()) };
        if filter.is_null() {
            return Err(tr!("pw_filter_new non riuscito", "pw_filter_new failed").into());
        }
        let mut data = Box::new(Data {
            proc,
            inports: Vec::new(),
            outports: Vec::new(),
            scratch: vec![vec![0.0; MAX_CYCLE]; outputs.len()],
        });
        let events = Box::new(events::<P>());
        let mut hook: Box<spa_sys::spa_hook> = Box::new(unsafe { std::mem::zeroed() });
        unsafe {
            pw_sys::pw_filter_add_listener(
                filter,
                hook.as_mut(),
                events.as_ref(),
                data.as_mut() as *mut Data<P> as *mut c_void,
            );
        }
        for (dir, specs) in [
            (pw_sys::PW_DIRECTION_INPUT, inputs),
            (pw_sys::PW_DIRECTION_OUTPUT, outputs),
        ] {
            for spec in specs {
                let mut p = pw::properties::PropertiesBox::new();
                p.insert("format.dsp", "32 bit float mono audio");
                p.insert("port.name", spec.name.as_str());
                p.insert("audio.channel", spec.channel.as_str());
                let port = unsafe {
                    pw_sys::pw_filter_add_port(
                        filter,
                        dir,
                        pw_sys::pw_filter_port_flags_PW_FILTER_PORT_FLAG_MAP_BUFFERS,
                        std::mem::size_of::<u64>(),
                        p.into_raw(),
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if port.is_null() {
                    unsafe { pw_sys::pw_filter_destroy(filter) };
                    return Err(t!("porta {} non creata", "port {} not created", spec.name));
                }
                if dir == pw_sys::PW_DIRECTION_INPUT {
                    &mut data.inports
                } else {
                    &mut data.outports
                }
                .push(port);
            }
        }
        let r = unsafe {
            pw_sys::pw_filter_connect(
                filter,
                pw_sys::pw_filter_flags_PW_FILTER_FLAG_RT_PROCESS,
                std::ptr::null_mut(),
                0,
            )
        };
        if r < 0 {
            unsafe { pw_sys::pw_filter_destroy(filter) };
            return Err(format!("pw_filter_connect: {r}"));
        }
        Ok(FilterNode {
            filter,
            _events: events,
            _hook: hook,
            data: Some(data),
        })
    }

    /// Chiude il nodo e restituisce chi elaborava (per esempio con la registrazione fatta).
    pub fn finish(mut self) -> P {
        // SAFETY: dopo `pw_filter_destroy` `on_process` non viene più chiamata
        unsafe { pw_sys::pw_filter_destroy(self.filter) };
        self.filter = std::ptr::null_mut();
        self.data.take().expect("dati presenti").proc
    }

    /// Dichiara a PipeWire la latenza della catena (campioni): la sommano alle uscite, così i
    /// lettori video tengono l'audio a tempo. Dal ciclo principale.
    pub fn set_process_latency(&self, samples: u32) -> Result<(), String> {
        let bytes = process_latency_pod(samples)?;
        let pod = pw::spa::pod::Pod::from_bytes(&bytes).ok_or(tr!("pod non valido", "invalid pod"))?;
        let mut params = [pod.as_raw_ptr() as *const spa_sys::spa_pod];
        // SAFETY: filtro valido; il pod vive fino alla fine della chiamata (PipeWire lo copia).
        let r = unsafe { pw_sys::pw_filter_update_params(self.filter, std::ptr::null_mut(), params.as_mut_ptr(), 1) };
        if r < 0 {
            Err(format!("pw_filter_update_params: {r}"))
        } else {
            Ok(())
        }
    }
}

/// Parametro `ProcessLatency` (campioni) serializzato.
fn process_latency_pod(samples: u32) -> Result<Vec<u8>, String> {
    use pw::spa::pod::{Object, Property, PropertyFlags, Value, serialize::PodSerializer};
    let bytes = PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &Value::Object(Object {
            type_: spa_sys::SPA_TYPE_OBJECT_ParamProcessLatency,
            id: spa_sys::SPA_PARAM_ProcessLatency,
            properties: vec![Property {
                key: spa_sys::SPA_PARAM_PROCESS_LATENCY_rate,
                flags: PropertyFlags::empty(),
                value: Value::Int(samples as i32),
            }],
        }),
    )
    .map_err(|e| format!("{e:?}"))?
    .0
    .into_inner();
    Ok(bytes)
}

impl<P: Process> Drop for FilterNode<P> {
    fn drop(&mut self) {
        // prima si ferma il filtro (niente più chiamate a `on_process`), poi si liberano i dati
        if !self.filter.is_null() {
            unsafe { pw_sys::pw_filter_destroy(self.filter) };
        }
    }
}

/// Sink virtuale dove suonano le applicazioni.
pub fn create_sink(
    core: &pw::core::Core,
    name: &str,
    description: &str,
    positions: &[String],
) -> Result<pw::node::Node, String> {
    let mut p = pw::properties::PropertiesBox::new();
    p.insert("factory.name", "support.null-audio-sink");
    p.insert("node.name", name);
    p.insert("node.description", description);
    p.insert("media.class", "Audio/Sink");
    p.insert("audio.channels", positions.len().to_string());
    p.insert("audio.position", positions.join(","));
    // il volume del sink (controlli del sistema) vale anche per il monitor, cioè per ACT
    p.insert("monitor.channel-volumes", "true");
    p.insert("node.virtual", "true");
    // porte in modo DSP con monitor già alla creazione (senza aspettare il gestore di sessione)
    p.insert(
        "adapter.auto-port-config",
        "{ mode = dsp monitor = true position = preserve }",
    );
    p.insert("object.linger", "false");
    core.create_object::<pw::node::Node>("adapter", &p)
        .map_err(|e| e.to_string())
}

#[derive(Clone, Debug)]
struct PortInfo {
    id: u32,
    node: u32,
    out: bool,
    monitor: bool,
    name: String,
    channel: String,
}

/// Un capo di un collegamento: nodo (per `node.name`) e porta, per nome (`port.name`) o per
/// canale (`audio.channel`); `*` = la prima porta. Fra le porte d'uscita si preferiscono quelle che non sono monitor:
/// così con una sorgente si prende la cattura, con un sink (che ha solo monitor) il monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct End {
    pub node: String,
    pub port: String,
}

impl End {
    pub fn new(node: impl Into<String>, port: impl Into<String>) -> Self {
        End {
            node: node.into(),
            port: port.into(),
        }
    }
}

/// Collegamento voluto: porta d'uscita → porta d'ingresso.
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub from: End,
    pub to: End,
}

impl Route {
    pub fn new(from: End, to: End) -> Self {
        Route { from, to }
    }
}

/// Collegamenti fatti dall'engine e rifatti quando servono.
///
/// Si tiene un collegamento per coppia di porte. Le porte possono sparire e ricomparire con id
/// nuovi (WirePlumber riconfigura le porte del sink appena compare; un'uscita USB può essere
/// staccata), e un collegamento può essere tolto da fuori: dopo ogni cambiamento si creano
/// solo i collegamenti che mancano e si lasciano quelli che non servono più.
pub struct Linker {
    /// Nome del gruppo di collegamenti, per i messaggi.
    label: String,
    routes: Vec<Route>,
    nodes: HashMap<u32, String>,
    ports: Vec<PortInfo>,
    /// I nostri collegamenti, per (porta d'uscita, porta d'ingresso).
    links: HashMap<(u32, u32), pw::link::Link>,
    /// Collegamenti visti nel registro: id → (porta d'uscita, porta d'ingresso).
    seen: HashMap<u32, (u32, u32)>,
    /// Già collegato tutto almeno una volta (per i messaggi).
    linked_once: bool,
    /// Si parla solo se serve.
    quiet: bool,
}

impl Linker {
    pub fn new(label: &str, routes: Vec<Route>) -> Self {
        Linker {
            label: label.into(),
            routes,
            nodes: HashMap::new(),
            ports: Vec::new(),
            links: HashMap::new(),
            seen: HashMap::new(),
            linked_once: false,
            quiet: false,
        }
    }

    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// Tutti i collegamenti voluti ci sono.
    pub fn complete(&self) -> bool {
        self.links.len() == self.routes.len()
    }

    /// Nodi nominati che non si vedono (ancora) nel grafo.
    pub fn missing_nodes(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for r in &self.routes {
            for e in [&r.from, &r.to] {
                if self.node_id(&e.node).is_none() && !v.contains(&e.node) {
                    v.push(e.node.clone());
                }
            }
        }
        v
    }

    fn node_id(&self, name: &str) -> Option<u32> {
        self.nodes.iter().find(|(_, n)| n.as_str() == name).map(|(id, _)| *id)
    }

    fn port(&self, e: &End, out: bool) -> Option<(u32, u32)> {
        let node = self.node_id(&e.node)?;
        let ok = |p: &&PortInfo| p.node == node && p.out == out;
        let by_name = self.ports.iter().filter(ok).find(|p| p.name == e.port);
        let by_channel = || {
            let any = e.port == "*";
            let mut c: Vec<&PortInfo> = self
                .ports
                .iter()
                .filter(ok)
                .filter(|p| any || p.channel == e.port)
                .collect();
            c.sort_by_key(|p| (p.monitor, p.id));
            c.first().copied()
        };
        by_name.or_else(by_channel).map(|p| (node, p.id))
    }

    /// Coppie (nodo, porta) → (nodo, porta) da collegare: quelle di cui ci sono le porte.
    fn plan(&self) -> Vec<(u32, u32, u32, u32)> {
        self.routes
            .iter()
            .filter_map(|r| {
                let (a, b) = (self.port(&r.from, true)?, self.port(&r.to, false)?);
                Some((a.0, a.1, b.0, b.1))
            })
            .collect()
    }

    /// Crea i collegamenti che mancano e lascia quelli che non servono più.
    pub fn sync(&mut self, core: &pw::core::Core) {
        let plan = self.plan();
        let want: Vec<(u32, u32)> = plan.iter().map(|&(_, op, _, ip)| (op, ip)).collect();
        self.links.retain(|k, _| want.contains(k));
        let mut made = 0;
        for (on, op, inn, ip) in plan {
            if self.links.contains_key(&(op, ip)) {
                continue;
            }
            let mut p = pw::properties::PropertiesBox::new();
            p.insert("link.output.node", on.to_string());
            p.insert("link.output.port", op.to_string());
            p.insert("link.input.node", inn.to_string());
            p.insert("link.input.port", ip.to_string());
            p.insert("object.linger", "false");
            match core.create_object::<pw::link::Link>("link-factory", &p) {
                Ok(l) => {
                    self.links.insert((op, ip), l);
                    made += 1;
                }
                Err(e) => eprintln!(
                    "{}",
                    t!(
                        "collegamento {op} → {ip} non riuscito: {e}",
                        "link {op} → {ip} failed: {e}"
                    )
                ),
            }
        }
        if made > 0 && self.complete() {
            if !self.quiet {
                eprintln!(
                    "{}: {}",
                    if self.linked_once {
                        tr!("ricollegato", "linked again")
                    } else {
                        tr!("collegato", "linked")
                    },
                    self.label
                );
            }
            self.linked_once = true;
        }
    }

    fn wanted_node(&self, name: &str) -> bool {
        self.routes.iter().any(|r| r.from.node == name || r.to.node == name)
    }

    pub fn global(&mut self, core: &pw::core::Core, g: &pw::registry::GlobalObject<&pw::spa::utils::dict::DictRef>) {
        let Some(props) = g.props else { return };
        match g.type_ {
            pw::types::ObjectType::Node => {
                if let Some(n) = props.get("node.name") {
                    if self.wanted_node(n) {
                        self.nodes.insert(g.id, n.to_string());
                    }
                }
            }
            pw::types::ObjectType::Port => {
                let (Some(node), Some(dir)) = (
                    props.get("node.id").and_then(|v| v.parse().ok()),
                    props.get("port.direction"),
                ) else {
                    return;
                };
                if !self.nodes.contains_key(&node) {
                    return;
                }
                if std::env::var_os("ACT_DEBUG").is_some() {
                    eprintln!(
                        "{}",
                        t!(
                            "porta {} del nodo {node}: {:?}",
                            "port {} of node {node}: {:?}",
                            g.id,
                            props.iter().collect::<Vec<_>>()
                        )
                    );
                }
                self.ports.push(PortInfo {
                    id: g.id,
                    node,
                    out: dir == "out",
                    monitor: props.get("port.monitor") == Some("true"),
                    name: props.get("port.name").unwrap_or("").to_string(),
                    channel: props.get("audio.channel").unwrap_or("").to_string(),
                });
            }
            pw::types::ObjectType::Link => {
                let get = |k| props.get(k).and_then(|v: &str| v.parse::<u32>().ok());
                if let (Some(o), Some(i)) = (get("link.output.port"), get("link.input.port")) {
                    if self.links.contains_key(&(o, i)) {
                        self.seen.insert(g.id, (o, i));
                    }
                }
                return;
            }
            _ => return,
        }
        self.sync(core);
    }

    pub fn global_remove(&mut self, core: &pw::core::Core, id: u32) {
        if self.nodes.remove(&id).is_some() {
            self.ports.retain(|p| p.node != id);
            if self.linked_once && !self.quiet {
                eprintln!(
                    "{}",
                    t!(
                        "un nodo è sparito: si ricollega quando ricompare",
                        "a node has gone: it will be linked again when it comes back"
                    )
                );
            }
        } else if let Some(pair) = self.seen.remove(&id) {
            // un nostro collegamento è stato tolto (da fuori o perché è sparita una porta)
            self.links.remove(&pair);
        } else {
            self.ports.retain(|p| p.id != id);
        }
        self.sync(core);
    }
}

/// Registro condiviso fra i callback del ciclo principale.
pub type SharedLinker = Rc<RefCell<Linker>>;

/// Segue il registro di PipeWire e passa nodi, porte e collegamenti al [`Linker`].
pub fn watch(
    registry: &pw::registry::RegistryRc,
    core: &pw::core::CoreRc,
    linker: &SharedLinker,
) -> pw::registry::Listener {
    registry
        .add_listener_local()
        .global({
            let (l, core) = (linker.clone(), core.clone());
            move |g| l.borrow_mut().global(&core, g)
        })
        .global_remove({
            let (l, core) = (linker.clone(), core.clone());
            move |id| l.borrow_mut().global_remove(&core, id)
        })
        .register()
}
