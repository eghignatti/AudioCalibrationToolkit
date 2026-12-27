//! Elenco dei dispositivi audio: `act-engine devices [--json]`. Nodi audio di PipeWire (uscite,
//! ingressi, flussi) con le loro porte; serve all'interfaccia per le scelte di uscita e microfono.

use crate::pw;
use act_core::t;
use act_session::names::{is_act, target_of};
use pipewire as pwr;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, Default)]
struct Node {
    id: u32,
    name: String,
    description: String,
    class: String,
    priority: i64,
}

#[derive(Clone, Debug, Default)]
struct Port {
    node: u32,
    name: String,
    channel: String,
    out: bool,
    monitor: bool,
}

#[derive(Default)]
pub struct Seen {
    nodes: Vec<Node>,
    ports: Vec<Port>,
    /// Predefiniti (metadata "default").
    sink: Option<String>,
    source: Option<String>,
}

impl Seen {
    fn node(&self, name: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.name == name)
    }

    /// Dispositivo della classe data (anche virtuale) con la priorità più alta (nodi di ACT esclusi).
    fn best(&self, class: &str) -> Option<String> {
        self.nodes
            .iter()
            .filter(|n| n.class.starts_with(class) && !is_act(&n.name))
            .max_by_key(|n| (n.priority, std::cmp::Reverse(n.id)))
            .map(|n| n.name.clone())
    }

    /// Uscita predefinita del sistema (il dispositivo vero dietro un'uscita di ACT); senza
    /// gestore di sessione quella con la priorità più alta.
    pub fn default_sink(&self) -> Option<String> {
        let d = self.sink.as_deref().map(|s| target_of(s).unwrap_or(s));
        d.filter(|n| self.node(n).is_some())
            .map(String::from)
            .or_else(|| self.best("Audio/Sink"))
    }

    /// Ingresso predefinito del sistema (se è il monitor di un'uscita, un ingresso vero).
    pub fn default_source(&self) -> Option<String> {
        self.source
            .as_deref()
            .filter(|n| self.node(n).is_some_and(|n| n.class.starts_with("Audio/Source")))
            .map(String::from)
            .or_else(|| self.best("Audio/Source"))
    }

    /// Canali di riproduzione di un nodo, nell'ordine delle porte.
    pub fn playback_channels(&self, name: &str) -> Vec<String> {
        let Some(n) = self.node(name) else { return Vec::new() };
        self.ports
            .iter()
            .filter(|p| p.node == n.id && !p.out && !p.channel.is_empty())
            .map(|p| p.channel.clone())
            .collect()
    }

    /// Canali da misurare se non indicati: FL e FR se ci sono, altrimenti i primi due.
    pub fn stereo_channels(&self, name: &str) -> Vec<String> {
        let all = self.playback_channels(name);
        if ["FL", "FR"].iter().all(|c| all.iter().any(|a| a == c)) {
            return vec!["FL".into(), "FR".into()];
        }
        all.into_iter().take(2).collect()
    }
}

/// Nodi audio, porte e predefiniti di questo momento.
pub fn list(cl: &pw::Client) -> Result<Seen, String> {
    let (mainloop, core, registry) = (&cl.mainloop, &cl.core, cl.registry()?);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let meta: Rc<RefCell<Option<(pwr::metadata::Metadata, pwr::metadata::MetadataListener)>>> = Rc::default();
    let _reg = registry
        .add_listener_local()
        .global({
            let (seen, meta, weak) = (seen.clone(), meta.clone(), registry.downgrade());
            move |g| {
                let Some(p) = g.props else { return };
                let mut s = seen.borrow_mut();
                match g.type_ {
                    pwr::types::ObjectType::Node => {
                        let class = p.get("media.class").unwrap_or("");
                        if !class.starts_with("Audio") && !class.starts_with("Stream/") {
                            return;
                        }
                        s.nodes.push(Node {
                            id: g.id,
                            name: p.get("node.name").unwrap_or("").into(),
                            description: p
                                .get("node.description")
                                .or(p.get("node.nick"))
                                .or(p.get("node.name"))
                                .unwrap_or("")
                                .into(),
                            class: class.into(),
                            priority: p.get("priority.session").and_then(|v| v.parse().ok()).unwrap_or(0),
                        });
                    }
                    pwr::types::ObjectType::Port => {
                        let Some(node) = p.get("node.id").and_then(|v| v.parse().ok()) else {
                            return;
                        };
                        s.ports.push(Port {
                            node,
                            name: p.get("port.name").unwrap_or("").into(),
                            channel: p.get("audio.channel").unwrap_or("").into(),
                            out: p.get("port.direction") == Some("out"),
                            monitor: p.get("port.monitor") == Some("true"),
                        });
                    }
                    pwr::types::ObjectType::Metadata if p.get("metadata.name") == Some("default") => {
                        let Some(m) = weak
                            .upgrade()
                            .and_then(|r| r.bind::<pwr::metadata::Metadata, _>(g).ok())
                        else {
                            return;
                        };
                        let seen = seen.clone();
                        let l = m
                            .add_listener_local()
                            .property(move |_, key, _, value| {
                                let name = value
                                    .and_then(|v| serde_json::from_str::<Value>(v).ok())
                                    .and_then(|v| v["name"].as_str().map(String::from));
                                match key {
                                    Some("default.audio.sink") => seen.borrow_mut().sink = name,
                                    Some("default.audio.source") => seen.borrow_mut().source = name,
                                    _ => {}
                                }
                                0
                            })
                            .register();
                        *meta.borrow_mut() = Some((m, l));
                    }
                    _ => {}
                }
            }
        })
        .register();
    // tre giri: i globali; le porte dei nodi appena annunciati; i valori della metadata
    let pending = Rc::new(RefCell::new(core.sync(0).map_err(|e| e.to_string())?));
    let rounds = Rc::new(RefCell::new(0));
    let _core_l = core
        .add_listener_local()
        .done({
            let (ml, core, pending, rounds) = (mainloop.clone(), core.clone(), pending.clone(), rounds.clone());
            move |id, seq| {
                if id != pwr::core::PW_ID_CORE || seq != *pending.borrow() {
                    return;
                }
                *rounds.borrow_mut() += 1;
                if *rounds.borrow() >= 3 {
                    ml.quit();
                } else if let Ok(s) = core.sync(0) {
                    *pending.borrow_mut() = s;
                }
            }
        })
        .register();
    cl.run()?;
    let s = std::mem::take(&mut *seen.borrow_mut());
    Ok(s)
}

pub fn main(v: Vec<String>) -> Result<(), String> {
    let json_out = v.iter().any(|a| a == "--json");
    if v.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "{}",
            t!(
                "act-engine devices [--json]\n\nElenca uscite, ingressi e flussi audio di PipeWire con le loro porte.",
                "act-engine devices [--json]\n\nLists the audio outputs, inputs and streams of PipeWire with their ports."
            )
        );
        return Ok(());
    }
    let s = list(&pw::Client::connect()?)?;
    let mut nodes = s.nodes.clone();
    nodes.sort_by(|a, b| a.class.cmp(&b.class).then(a.description.cmp(&b.description)));
    if json_out {
        let v: Vec<Value> = nodes
            .iter()
            .map(|n| {
                let ports: Vec<Value> = s
                    .ports
                    .iter()
                    .filter(|p| p.node == n.id)
                    .map(|p| json!({"nome": p.name, "canale": p.channel, "uscita": p.out, "monitor": p.monitor}))
                    .collect();
                json!({"nome": n.name, "descrizione": n.description, "classe": n.class, "porte": ports})
            })
            .collect();
        println!(
            "{}",
            json!({ "nodi": v, "uscita": s.default_sink(), "ingresso": s.default_source() })
        );
    } else {
        for n in &nodes {
            println!("{} [{}] {}", n.name, n.class, n.description);
            for p in s.ports.iter().filter(|p| p.node == n.id) {
                println!(
                    "    {} {} {}{}",
                    if p.out { "→" } else { "←" },
                    p.name,
                    p.channel,
                    if p.monitor { " (monitor)" } else { "" }
                );
            }
        }
    }
    Ok(())
}
