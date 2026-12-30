//! DSP esterni comandati da ACT.
//!
//! Per ora un solo modello: **the t.racks DSP 4x4 Mini Pro** (e il 4x4 Mini, stessa scheda
//! Musicrown), collegato via USB come dispositivo HID (`0168:0821`, «Musicrown Dsp Process»).
//! Il protocollo non è documentato dal produttore; qui è riscritto dalle descrizioni di due
//! progetti che lo hanno decifrato osservando il traffico USB:
//! - miniDSP-Linux di Maximilian Zettler (github.com/IMBArator/miniDSP-Linux, GPL-3.0),
//!   `analysis/protocol.md`: trama, comandi, immagine della configurazione, livelli;
//! - openDSP-4x4 (github.com/GlassOnTin/opendsp-4x4, AGPL-3.0), `PROTOCOL.md`: conferma sul Mini Pro.
//!
//! Verificato su un DSP vero (firmware `4x4MINIPRO V010`).
//!
//! Le richieste possibili sono solo quelle di [`Read`] (letture) e [`Write`] (elenco chiuso di
//! scritture). Alcuni comandi del DSP non si possono mandare: PIN di blocco `0x2f`, preset di
//! fabbrica, ripristino e riavvio, generatore di prova.

pub mod config;
pub mod curva;
pub mod device;
pub mod edit;
pub mod finto;
#[cfg(target_os = "linux")]
pub mod hid;
pub mod proto;

use act_core::{t, tr};
pub use config::{Band, Config, Input, OutSettings, Output, PeqType, Slope, Xover};
pub use device::{Device, Error, Levels, Link, State};
pub use proto::{Comp, Gate, Read, Write};

/// Trova il DSP e lo apre (accesso esclusivo finché il valore vive). Con `ACT_DSP_FINTO=stato.json` apre
/// un DSP simulato che parte da quello stato.
#[cfg(target_os = "linux")]
pub fn open() -> Result<Device<Box<dyn Link>>, Error> {
    if let Some(p) = std::env::var_os("ACT_DSP_FINTO").filter(|p| !p.is_empty()) {
        let p = std::path::PathBuf::from(p);
        let bad = |e: String| Error::Bad(format!("{}: {e}", p.display()));
        let txt = std::fs::read_to_string(&p).map_err(|e| bad(e.to_string()))?;
        let v = serde_json::from_str(&txt).map_err(|e| bad(e.to_string()))?;
        let st = State::from_json(&v).map_err(bad)?;
        return Ok(Device::new(Box::new(finto::FakeDsp::from_state(st))));
    }
    let path = hid::find().ok_or(Error::NotFound)?;
    Ok(Device::new(Box::new(hid::Hidraw::open(&path)?)))
}

/// Stato in testo, per il terminale.
pub fn describe(st: &State) -> String {
    let c = &st.config;
    let mut s = t!(
        "{} – preset attivo {} (nome nella configurazione «{}»)\npreset utente: {}\n",
        "{} – active preset {} (name in the configuration «{}»)\nuser presets: {}\n",
        st.firmware,
        st.active_name(),
        c.name,
        st.used_presets().join(", ")
    );
    for (k, i) in c.inputs.iter().enumerate() {
        s += &t!(
            "ingresso {} «{}»: guadagno {:+.1} dB, polarità {}, gate {}\n",
            "input {} «{}»: gain {:+.1} dB, polarity {}, gate {}\n",
            ["A", "B", "C", "D"][k],
            i.name,
            i.gain_db(),
            if i.invert {
                tr!("invertita", "inverted")
            } else {
                tr!("normale", "normal")
            },
            if !i.gate_on() {
                tr!("spento", "off").to_string()
            } else {
                t!("soglia {:.1} dB", "threshold {:.1} dB", i.gate_threshold_db())
            }
        );
    }
    for (k, o) in c.outputs.iter().enumerate() {
        let xo = |x: &Xover| {
            if x.active() {
                format!("{:.1} Hz {}", x.hz(), x.slope.name())
            } else {
                tr!("escluso", "off").into()
            }
        };
        s += &t!(
            "uscita {}{} «{}» da {}: guadagno {:+.1} dB, polarità {}, ritardo {:.3} ms ({} campioni)\n  passa-alto {}, passa-basso {}, compressore {}\n",
            "output {}{} «{}» from {}: gain {:+.1} dB, polarity {}, delay {:.3} ms ({} samples)\n  high-pass {}, low-pass {}, compressor {}\n",
            k + 1,
            o.linked_to
                .map(|m| t!(" (collegata alla {})", " (linked to {})", m + 1))
                .unwrap_or_default(),
            o.name,
            o.sources_text(),
            o.gain_db(),
            if o.invert {
                tr!("invertita", "inverted")
            } else {
                tr!("normale", "normal")
            },
            o.delay_ms(),
            o.delay_samples,
            xo(&o.hpf),
            xo(&o.lpf),
            if o.compressor_on() {
                t!(
                    "acceso (soglia {:+.1} dB)",
                    "on (threshold {:+.1} dB)",
                    o.comp_threshold_db()
                )
            } else {
                tr!("spento", "off").into()
            }
        );
        let bands: Vec<String> = o
            .peq
            .iter()
            .enumerate()
            .filter(|(_, b)| b.effective())
            .map(|(j, b)| {
                format!(
                    "{} {} {:.0} Hz {:+.1} dB Q {:.2}",
                    j + 1,
                    b.kind.map(|t| t.name()).unwrap_or("?"),
                    b.hz(),
                    b.gain_db(),
                    b.q()
                )
            })
            .collect();
        s += &format!(
            "  PEQ: {}\n",
            if bands.is_empty() {
                tr!("nessuna banda attiva", "no active bands").into()
            } else {
                bands.join("; ")
            }
        );
    }
    s
}
