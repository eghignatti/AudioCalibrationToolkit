//! Profilo semplice da file di testo (formato di Equalizer APO / REW).
//!
//! Righe `Preamp: x dB` (livello) e `Filter N: ON PK Fc … Hz Gain … dB Q …` (vedi
//! `act_core::export::parse_rew`), applicate a tutti i canali; le altre righe si ignorano.
//! Per usare con l'engine (`--peq`) filtri fatti con altri programmi; i profili di ACT sono in
//! `act_dsp::Profile`.

use act_core::export::parse_rew;
use act_dsp::{ChannelConfig, GraphConfig};

/// Livello (dB) dalle righe `Preamp:` (sommate, come fa Equalizer APO).
pub fn preamp_db(text: &str) -> f64 {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("Preamp:").or_else(|| l.strip_prefix("preamp:"))?;
            let num: String = rest
                .trim()
                .chars()
                .take_while(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
                .collect();
            num.parse::<f64>().ok()
        })
        .sum()
}

/// Configurazione con gli stessi filtri e livello su tutti i canali.
pub fn from_text(text: &str, fs: f64, channels: usize, extra_gain_db: f64) -> GraphConfig {
    let mut cfg = GraphConfig::passthrough(fs, channels);
    let filters = parse_rew(text);
    let gain_db = preamp_db(text) + extra_gain_db;
    for c in &mut cfg.channels {
        *c = ChannelConfig {
            gain_db,
            filters: filters.clone(),
            ..Default::default()
        };
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_di_equalizer_apo() {
        let t = "Preamp: -4.5 dB\r\nFilter 1: ON PK Fc 63 Hz Gain -6.0 dB Q 4.000\r\n\
                 Filter 2: ON HS Fc 8000 Hz Gain 2 dB\r\nFilter 3: OFF PK Fc 1000 Hz Gain 3 dB Q 1\r\n";
        assert_eq!(preamp_db(t), -4.5);
        let c = from_text(t, 48000.0, 2, -1.0);
        assert_eq!(c.channels[1].gain_db, -5.5);
        assert_eq!(c.channels[0].filters.len(), 3);
        assert!(!c.channels[0].filters[2].on);
    }
}
