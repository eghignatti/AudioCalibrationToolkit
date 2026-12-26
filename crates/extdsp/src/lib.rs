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
//! scritture: ritardo, guadagno, taglio, polarità e muto delle uscite, salvataggio in un preset
//! utente). Alcuni comandi del DSP non si possono mandare: PIN di blocco `0x2f`, salvataggio sul
//! preset di fabbrica, ripristino e riavvio, matrice e collegamenti.

pub mod config;
pub mod device;
#[cfg(target_os = "linux")]
pub mod hid;
pub mod proto;

pub use config::{Band, Config, Input, OutSettings, Output, PeqType, Slope, Xover};
pub use device::{Device, Error, Levels, Link, State};
pub use proto::{Read, Write};

/// Trova il DSP e lo apre (accesso esclusivo finché il valore vive).
#[cfg(target_os = "linux")]
pub fn open() -> Result<Device<hid::Hidraw>, Error> {
    let path = hid::find().ok_or(Error::NotFound)?;
    Ok(Device::new(hid::Hidraw::open(&path)?))
}

/// Stato in testo, per il terminale.
pub fn describe(st: &State) -> String {
    let c = &st.config;
    let mut s = format!(
        "{} – preset attivo {} (nome nella configurazione «{}»)\npreset utente: {}\n",
        st.firmware,
        st.active_name(),
        c.name,
        st.used_presets().join(", ")
    );
    for (k, i) in c.inputs.iter().enumerate() {
        s += &format!(
            "ingresso {} «{}»: guadagno {:+.1} dB, polarità {}, gate {}\n",
            ["A", "B", "C", "D"][k],
            i.name,
            i.gain_db(),
            if i.invert { "invertita" } else { "normale" },
            if i.gate_threshold_db <= -90.0 {
                "spento".to_string()
            } else {
                format!("soglia {:.1} dB", i.gate_threshold_db)
            }
        );
    }
    for (k, o) in c.outputs.iter().enumerate() {
        let xo = |x: &Xover| {
            if x.active() {
                format!("{:.1} Hz {}", x.hz(), x.slope.name())
            } else {
                "escluso".into()
            }
        };
        s += &format!(
            "uscita {}{} «{}» da {}: guadagno {:+.1} dB, polarità {}, ritardo {:.3} ms ({} campioni)\n  passa-alto {}, passa-basso {}, compressore {}\n",
            k + 1,
            o.linked_to
                .map(|m| format!(" (collegata alla {})", m + 1))
                .unwrap_or_default(),
            o.name,
            o.sources_text(),
            o.gain_db(),
            if o.invert { "invertita" } else { "normale" },
            o.delay_ms(),
            o.delay_samples,
            xo(&o.hpf),
            xo(&o.lpf),
            if o.compressor_on() {
                format!("acceso (soglia {:+.1} dB)", o.comp_threshold_db)
            } else {
                "spento".into()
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
                "nessuna banda attiva".into()
            } else {
                bands.join("; ")
            }
        );
    }
    s
}
