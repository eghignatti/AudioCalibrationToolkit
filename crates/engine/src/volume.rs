//! Volume di un nodo di PipeWire (parametro `Props`: `channelVolumes`, `channelMap`, `mute`).
//!
//! La misura passa dal sink di uscita, quindi il suo volume entra nella misura: se cambia fra
//! un punto e l'altro i punti non si possono confrontare, se cambia durante uno sweep la misura
//! è da rifare. Qui si segue il volume del nodo e si tiene la storia dei valori diversi.

use act_core::tr;
use pipewire as pw;
use pw::spa::param::ParamType;
use pw::spa::pod::deserialize::PodDeserializer;
use pw::spa::pod::{Value, ValueArray};
use std::cell::RefCell;
use std::rc::Rc;

const PROP_MUTE: u32 = 65540;
const PROP_CHANNEL_VOLUMES: u32 = 65544;
const PROP_CHANNEL_MAP: u32 = 65547;

/// Volume di un nodo: guadagno lineare per canale (come `channelVolumes`) e muto.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub channels: Vec<(String, f32)>,
    pub mute: bool,
}

impl Volume {
    /// Volume per canale in dB, per `PointFile::volume_db`.
    pub fn db_list(&self) -> Vec<(String, f64)> {
        self.channels.iter().map(|(c, v)| (c.clone(), lin_db(*v))).collect()
    }

    /// "100 % (0,0 dB)" se i canali sono uguali, altrimenti canale per canale; "muto" in più.
    pub fn describe(&self) -> String {
        let one = |v: f32| format!("{:.0} % ({:+.1} dB)", pct(v), lin_db(v));
        let mut s = match self.channels.first() {
            None => tr!("sconosciuto", "unknown").to_string(),
            Some((_, v0)) if self.channels.iter().all(|(_, v)| (v - v0).abs() < 1e-6) => one(*v0),
            _ => self
                .channels
                .iter()
                .map(|(c, v)| format!("{c} {}", one(*v)))
                .collect::<Vec<_>>()
                .join(", "),
        };
        if self.mute {
            s.push_str(tr!(", MUTO", ", MUTED"));
        }
        s
    }

    /// Stesso volume (entro 0,01 dB) e stesso stato di muto.
    pub fn same(&self, o: &Volume) -> bool {
        self.mute == o.mute
            && self.channels.len() == o.channels.len()
            && self
                .channels
                .iter()
                .zip(&o.channels)
                .all(|((a, x), (b, y))| a == b && (lin_db(*x) - lin_db(*y)).abs() < 0.01)
    }
}

fn lin_db(v: f32) -> f64 {
    20.0 * (v.max(1e-10) as f64).log10()
}

/// Percentuale come la mostrano `pactl` e `wpctl` (radice cubica del guadagno lineare).
pub fn pct(v: f32) -> f64 {
    (v.max(0.0) as f64).cbrt() * 100.0
}

/// Posizioni da `SPA_AUDIO_CHANNEL_MONO` (2) in poi, nell'ordine di `spa/param/audio/raw.h`.
const POSITIONS: [&str; 36] = [
    "MONO", "FL", "FR", "FC", "LFE", "SL", "SR", "FLC", "FRC", "RC", "RL", "RR", "TC", "TFL", "TFC", "TFR", "TRL",
    "TRC", "TRR", "RLC", "RRC", "FLW", "FRW", "LFE2", "FLH", "FCH", "FRH", "TFLC", "TFRC", "TSL", "TSR", "LLFE",
    "RLFE", "BC", "BLC", "BRC",
];
/// Primo canale ausiliario (`SPA_AUDIO_CHANNEL_START_Aux`), usato dal profilo Pro Audio.
const AUX0: u32 = 0x1000;

/// Nome della posizione di un canale (`SPA_AUDIO_CHANNEL_*`), come in `audio.channel`.
fn channel_name(id: u32) -> String {
    match POSITIONS.get(id.wrapping_sub(2) as usize) {
        Some(n) => n.to_string(),
        None if (AUX0..0x2000).contains(&id) => format!("AUX{}", id - AUX0),
        None => format!("CH{id}"),
    }
}

/// Legge un oggetto `Props`; `None` se non ha `channelVolumes` (un nodo può mandare più
/// oggetti `Props`, non tutti con il volume). Senza `channelMap` i canali si chiamano per
/// posizione (FL, FR, … nell'ordine).
pub fn parse_props(v: &Value) -> Option<Volume> {
    let Value::Object(o) = v else { return None };
    let mut vols = None;
    let mut map = None;
    let mut mute = false;
    for p in &o.properties {
        match (p.key, &p.value) {
            (PROP_CHANNEL_VOLUMES, Value::ValueArray(ValueArray::Float(v))) => vols = Some(v.clone()),
            (PROP_CHANNEL_MAP, Value::ValueArray(ValueArray::Id(v))) => {
                map = Some(v.iter().map(|i| channel_name(i.0)).collect::<Vec<_>>())
            }
            (PROP_MUTE, Value::Bool(b)) => mute = *b,
            _ => {}
        }
    }
    let vols = vols?;
    let names = match map {
        Some(m) if m.len() == vols.len() => m,
        _ => (0..vols.len()).map(|i| channel_name(3 + i as u32)).collect(),
    };
    Some(Volume {
        channels: names.into_iter().zip(vols).collect(),
        mute,
    })
}

/// Volume di più nodi per nome (`None` se il nodo non ne ha uno).
pub type NodeVolumes = Vec<(String, Option<Volume>)>;

/// Nodi il cui volume entra nella misura su `out`: `out` stesso e, se è il sink di ACT
/// davanti a un'uscita (`act_<uscita>_sink`), anche l'uscita.
pub fn chain(out: &str) -> Vec<String> {
    let mut v = vec![out.to_string()];
    if let Some(t) = act_session::names::target_of(out)
        && !t.is_empty()
    {
        v.push(t.to_string());
    }
    v
}

/// Volume complessivo di nodi in serie: guadagni moltiplicati canale per canale (i canali che
/// mancano in un nodo contano 1), muto se uno è muto. `None` se nessun volume è noto.
pub fn combine(vols: &NodeVolumes) -> Option<Volume> {
    let known: Vec<&Volume> = vols.iter().filter_map(|(_, v)| v.as_ref()).collect();
    let first = *known.first()?;
    let mut out = first.clone();
    for v in &known[1..] {
        for (c, g) in &mut out.channels {
            if let Some((_, h)) = v.channels.iter().find(|(d, _)| d == c) {
                *g *= h;
            }
        }
        out.mute |= v.mute;
    }
    Some(out)
}

/// Stato seguito: i valori diversi visti, in ordine.
#[derive(Default)]
pub struct VolumeState {
    pub history: Vec<Volume>,
    node: Option<(pw::node::Node, pw::node::NodeListener)>,
}

impl VolumeState {
    fn push(&mut self, v: Volume) {
        if self.history.last().is_none_or(|l| !l.same(&v)) {
            self.history.push(v);
        }
    }
}

pub type SharedVolume = Rc<RefCell<VolumeState>>;

/// Segue il volume del nodo `name`. Il listener restituito va tenuto in vita.
pub fn watch(registry: &pw::registry::RegistryRc, name: &str) -> (pw::registry::Listener, SharedVolume) {
    let state: SharedVolume = Rc::new(RefCell::new(VolumeState::default()));
    let weak = registry.downgrade();
    let (st, name) = (state.clone(), name.to_string());
    let l = registry
        .add_listener_local()
        .global(move |g| {
            if g.type_ != pw::types::ObjectType::Node || st.borrow().node.is_some() {
                return;
            }
            if g.props.and_then(|p| p.get("node.name")) != Some(name.as_str()) {
                return;
            }
            let Some(reg) = weak.upgrade() else { return };
            let Ok(node) = reg.bind::<pw::node::Node, _>(g) else {
                return;
            };
            let st2 = st.clone();
            let listener = node
                .add_listener_local()
                .param(move |_, id, _, _, pod| {
                    if id != ParamType::Props {
                        return;
                    }
                    let Some(pod) = pod else { return };
                    if let Ok((_, v)) = PodDeserializer::deserialize_any_from(pod.as_bytes())
                        && let Some(vol) = parse_props(&v)
                    {
                        st2.borrow_mut().push(vol);
                    }
                })
                .register();
            node.subscribe_params(&[ParamType::Props]);
            st.borrow_mut().node = Some((node, listener));
        })
        .register();
    (l, state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomi_dei_canali() {
        let n = |id| channel_name(id);
        assert_eq!([n(2), n(3), n(13), n(14), n(37)], ["MONO", "FL", "RR", "TC", "BRC"]);
        assert_eq!([n(0x1000), n(0x1001), n(0x100b)], ["AUX0", "AUX1", "AUX11"]);
        assert_eq!([n(0), n(38)], ["CH0", "CH38"]);
    }
    use pw::spa::pod::{Object, Property, PropertyFlags};
    use pw::spa::utils::Id;

    fn props(vols: Vec<f32>, map: Option<Vec<u32>>, mute: bool) -> Value {
        let mut properties = vec![
            Property {
                key: PROP_MUTE,
                flags: PropertyFlags::empty(),
                value: Value::Bool(mute),
            },
            Property {
                key: PROP_CHANNEL_VOLUMES,
                flags: PropertyFlags::empty(),
                value: Value::ValueArray(ValueArray::Float(vols)),
            },
        ];
        if let Some(m) = map {
            properties.push(Property {
                key: PROP_CHANNEL_MAP,
                flags: PropertyFlags::empty(),
                value: Value::ValueArray(ValueArray::Id(m.into_iter().map(Id).collect())),
            });
        }
        Value::Object(Object {
            type_: 262146,
            id: 2,
            properties,
        })
    }

    #[test]
    fn lettura_del_volume() {
        let v = parse_props(&props(vec![0.027, 1.0], Some(vec![3, 4]), false)).unwrap();
        assert_eq!(v.channels[0].0, "FL");
        assert!((pct(v.channels[0].1) - 30.0).abs() < 0.01);
        let d = v.db_list();
        assert!((d[0].1 - -31.37).abs() < 0.01);
        assert_eq!(d[1], ("FR".to_string(), 0.0));
        assert!(v.describe().contains("FL 30 %"));
        // senza mappa: nomi per posizione; muto
        let w = parse_props(&props(vec![1.0, 1.0], None, true)).unwrap();
        assert_eq!(w.channels[1].0, "FR");
        assert_eq!(w.describe(), "100 % (+0.0 dB), MUTO");
        assert!(!w.same(&v));
        // un Props senza volumi non conta
        let Value::Object(mut o) = props(vec![1.0], None, false) else {
            unreachable!()
        };
        o.properties.retain(|p| p.key != PROP_CHANNEL_VOLUMES);
        assert!(parse_props(&Value::Object(o)).is_none());
    }

    #[test]
    fn catena_di_volumi() {
        assert_eq!(chain("act_casse_sink"), vec!["act_casse_sink", "casse"]);
        assert_eq!(chain("casse"), vec!["casse"]);
        let a = parse_props(&props(vec![0.5, 1.0], None, false)).unwrap();
        let b = parse_props(&props(vec![0.5, 0.5], None, true)).unwrap();
        let c = combine(&vec![("a".into(), Some(a)), ("x".into(), None), ("b".into(), Some(b))]).unwrap();
        assert_eq!(c.channels, vec![("FL".to_string(), 0.25), ("FR".to_string(), 0.5)]);
        assert!(c.mute);
        assert!(combine(&vec![("x".into(), None)]).is_none());
    }

    #[test]
    fn storia_dei_valori_diversi() {
        let mut s = VolumeState::default();
        let a = parse_props(&props(vec![1.0, 1.0], None, false)).unwrap();
        let b = parse_props(&props(vec![0.5, 0.5], None, false)).unwrap();
        s.push(a.clone());
        s.push(a.clone());
        s.push(b.clone());
        assert_eq!(s.history.len(), 2);
        assert_eq!(s.history.last(), Some(&b));
    }
}
