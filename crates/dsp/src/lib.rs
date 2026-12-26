//! ACT – blocchi DSP in tempo reale.
//!
//! Tutto in doppia precisione all'interno (ingressi e uscite `f32`, come PipeWire), nessuna
//! allocazione nel percorso audio: quello che alloca si prepara prima, fuori dal thread
//! audio. Priorità: qualità e precisione prima della latenza: ritardi con
//! la frazione di campione, cambi di configurazione senza click, limitatore true-peak con
//! anticipo. Fonti in `docs/riferimenti.md`.

pub mod biquad;
pub mod config;
pub mod conv;
pub mod delay;
pub mod graph;
pub mod limiter;
pub mod profile;
pub mod rate;

pub use config::{graph_config, headroom_db};
pub use graph::{BassConfig, ChannelConfig, Core, Graph, GraphConfig};
pub use limiter::LimiterConfig;
pub use profile::Profile;
