//! La parte che gira nel thread audio di PipeWire: niente allocazioni, niente lock.
//!
//! Dal controllo arrivano configurazioni già pronte ([`Core`]) su una coda senza lock
//! (`rtrb`); quelle sostituite tornano indietro sulla stessa strada per essere liberate fuori
//! dal thread audio. Quando il grafo di PipeWire cambia frequenza la catena non si può usare: si
//! esce in silenzio finché il controllo manda un [`Graph`] nuovo, preparato per quella frequenza, che
//! parte con una dissolvenza. Volume e stato passano per variabili atomiche.

use act_dsp::{Core, Graph};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Canali al più per nodo.
pub const MAX_PORTS: usize = 32;
/// Campioni al più per ciclo (oltre: silenzio). Il quanto massimo predefinito di PipeWire è 8192.
pub const MAX_CYCLE: usize = 16384;

/// Stato condiviso fra thread audio e controllo.
#[derive(Default)]
pub struct Shared {
    /// Volume generale (dB, bit di un `f64`).
    pub volume_db: AtomicU64,
    /// Frequenza del grafo vista nell'ultimo ciclo.
    pub rate: AtomicU32,
    /// Riduzione del limitatore più forte (dB, bit di un `f64`, ≤ 0), azzerata dal controllo.
    pub limiter_db: AtomicU64,
}

impl Shared {
    pub fn set_volume_db(&self, db: f64) {
        self.volume_db.store(db.to_bits(), Ordering::Relaxed);
    }

    pub fn take_limiter_db(&self) -> f64 {
        f64::from_bits(self.limiter_db.swap(0f64.to_bits(), Ordering::Relaxed))
    }
}

/// Quel che viaggia fra controllo e thread audio (in scatola: niente copie nel thread audio).
pub enum Msg {
    /// Configurazione nuova alla stessa frequenza: dissolvenza.
    Core(Box<Core>),
    /// Grafo intero per un'altra frequenza.
    Graph(Box<Graph>),
}

pub struct Rt {
    graph: Box<Graph>,
    channels: usize,
    from_ctl: rtrb::Consumer<Msg>,
    to_ctl: rtrb::Producer<Msg>,
    /// Configurazioni da restituire quando la coda di ritorno è piena (capacità riservata).
    stash: Vec<Msg>,
    zeros: Vec<f32>,
    shared: Arc<Shared>,
    volume_db: f64,
}

/// Le due estremità del controllo: invio delle configurazioni e ritorno di quelle usate.
pub struct Control {
    pub to_rt: rtrb::Producer<Msg>,
    pub from_rt: rtrb::Consumer<Msg>,
    pub shared: Arc<Shared>,
}

impl Rt {
    pub fn new(graph: Graph, channels: usize) -> (Rt, Control) {
        let (to_rt, from_ctl) = rtrb::RingBuffer::new(8);
        let (to_ctl, from_rt) = rtrb::RingBuffer::new(8);
        let shared = Arc::new(Shared::default());
        let rt = Rt {
            graph: Box::new(graph),
            channels: channels.min(MAX_PORTS),
            from_ctl,
            to_ctl,
            stash: Vec::with_capacity(64),
            zeros: vec![0.0; MAX_CYCLE],
            shared: shared.clone(),
            volume_db: 0.0,
        };
        (rt, Control { to_rt, from_rt, shared })
    }

    fn give_back(&mut self, c: Msg) {
        if let Err(rtrb::PushError::Full(c)) = self.to_ctl.push(c) {
            if self.stash.len() < self.stash.capacity() {
                self.stash.push(c);
            } else {
                // non succede in pratica (il controllo svuota la coda ogni 100 ms): meglio
                // perdere memoria che liberarla nel thread audio
                std::mem::forget(c);
            }
        }
    }

    /// Un ciclo. `inputs[k]` può mancare (porta non collegata): vale silenzio.
    pub fn process(&mut self, rate: u32, n: usize, inputs: &[Option<&[f32]>], outputs: &mut [&mut [f32]]) {
        self.shared.rate.store(rate, Ordering::Relaxed);
        while let Some(c) = self.stash.pop() {
            if let Err(rtrb::PushError::Full(c)) = self.to_ctl.push(c) {
                self.stash.push(c);
                break;
            }
        }
        while let Ok(m) = self.from_ctl.pop() {
            match m {
                // preparata per una frequenza che intanto è cambiata
                Msg::Core(c) if c.fs() != self.graph.fs() => self.give_back(Msg::Core(c)),
                Msg::Core(c) => {
                    if let Some(old) = self.graph.install(c) {
                        self.give_back(Msg::Core(old));
                    }
                }
                Msg::Graph(mut g) => {
                    g.set_volume_db(self.volume_db);
                    let old = std::mem::replace(&mut self.graph, g);
                    self.give_back(Msg::Graph(old));
                }
            }
        }
        let vol = f64::from_bits(self.shared.volume_db.load(Ordering::Relaxed));
        if vol != self.volume_db {
            self.volume_db = vol;
            self.graph.set_volume_db(vol);
        }
        if rate as f64 != self.graph.fs() || n > MAX_CYCLE {
            outputs.iter_mut().for_each(|o| o.iter_mut().for_each(|v| *v = 0.0));
            return;
        }
        let mut ins: [&[f32]; MAX_PORTS] = [&[]; MAX_PORTS];
        for (k, slot) in ins.iter_mut().enumerate().take(self.channels) {
            *slot = inputs.get(k).copied().flatten().unwrap_or(&self.zeros[..n]);
        }
        self.graph.process(&ins[..self.channels], outputs);
        if let Some(old) = self.graph.take_retired() {
            self.give_back(Msg::Core(old));
        }
        let red = self.graph.take_limiter_reduction_db();
        if red < 0.0 {
            let prev = f64::from_bits(self.shared.limiter_db.load(Ordering::Relaxed));
            if red < prev {
                self.shared.limiter_db.store(red.to_bits(), Ordering::Relaxed);
            }
        }
    }
}

impl crate::pw::Process for Rt {
    fn process(&mut self, c: &crate::pw::Cycle, inputs: &[Option<&[f32]>], outputs: &mut [&mut [f32]]) {
        Rt::process(self, c.rate, c.n, inputs, outputs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_dsp::GraphConfig;

    #[test]
    fn configurazioni_avanti_e_indietro() {
        let fs = 48000.0;
        let g = Graph::new(fs, 2, 1024, None);
        let (mut rt, mut ctl) = Rt::new(g, 2);
        let x = vec![0.5f32; 256];
        let mut a = vec![0f32; 256];
        let mut b = vec![0f32; 256];
        let mut cfg = GraphConfig::passthrough(fs, 2);
        ctl.to_rt.push(Msg::Core(Box::new(Core::new(&cfg, 1024)))).unwrap();
        for _ in 0..20 {
            rt.process(48000, 256, &[Some(&x), None], &mut [&mut a, &mut b]);
        }
        // dopo la dissolvenza iniziale: ingresso 0 passa, ingresso 1 manca = silenzio
        assert!((a[255] - 0.5).abs() < 1e-6 && b[255] == 0.0);
        cfg.channels[0].gain_db = -6.0;
        ctl.to_rt.push(Msg::Core(Box::new(Core::new(&cfg, 1024)))).unwrap();
        for _ in 0..400 {
            rt.process(48000, 256, &[Some(&x), None], &mut [&mut a, &mut b]);
        }
        assert!((a[255] - 0.5 * 10f32.powf(-6.0 / 20.0)).abs() < 1e-4, "{}", a[255]);
        assert!(
            ctl.from_rt.pop().is_ok(),
            "la vecchia configurazione torna al controllo"
        );
        // volume generale
        ctl.shared.set_volume_db(-20.0);
        for _ in 0..40 {
            rt.process(48000, 256, &[Some(&x), None], &mut [&mut a, &mut b]);
        }
        assert!((a[255] - 0.05 * 10f32.powf(-6.0 / 20.0)).abs() < 1e-4, "{}", a[255]);
        // il grafo cambia frequenza: silenzio
        rt.process(44100, 256, &[Some(&x), None], &mut [&mut a, &mut b]);
        assert!(a.iter().all(|v| *v == 0.0));
        assert_eq!(ctl.shared.rate.load(Ordering::Relaxed), 44100);
        // la prima configurazione è ancora per il grafo vecchio e torna dentro di lui; quella a 48 kHz
        // arrivata dopo il grafo nuovo si scarta; il grafo nuovo parte senza scalini, allo stesso livello
        while ctl.from_rt.pop().is_ok() {}
        ctl.to_rt.push(Msg::Core(Box::new(Core::new(&cfg, 1024)))).unwrap();
        cfg = cfg.at_rate(44100.0);
        let mut g = Graph::new(44100.0, 2, 1024, None);
        g.install(Box::new(Core::new(&cfg, 1024)));
        ctl.to_rt.push(Msg::Graph(Box::new(g))).unwrap();
        ctl.to_rt
            .push(Msg::Core(Box::new(Core::new(&cfg.at_rate(48000.0), 1024))))
            .unwrap();
        let (mut last, mut step) = (0f32, 0f32);
        for _ in 0..40 {
            rt.process(44100, 256, &[Some(&x), None], &mut [&mut a, &mut b]);
            for v in &a {
                step = step.max((v - last).abs());
                last = *v;
            }
        }
        assert!((last - 0.05 * 10f32.powf(-6.0 / 20.0)).abs() < 1e-4, "{last}");
        assert!(step < 5e-4, "scalino {step}");
        let back: Vec<Msg> = std::iter::from_fn(|| ctl.from_rt.pop().ok()).collect();
        assert!(
            matches!(back[..], [Msg::Graph(_), Msg::Core(_)]),
            "{} tornate",
            back.len()
        );
    }
}
