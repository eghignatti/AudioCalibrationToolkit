//! Immagine della configurazione attiva (9 pagine × 50 byte = 450 byte).
//!
//! Posizioni da miniDSP-Linux (`analysis/protocol.md`, «Configuration File Format») confermate da
//! openDSP-4x4 e da un DSP vero: nome a 2, ingressi da 24 byte a 16, uscite da 74 byte a 112,
//! esclusioni delle bande PEQ a 412–415, gruppi di uscite collegate al byte 72 di ogni uscita
//! (la prima del gruppo ha la maschera, es. `03` = uscite 1 e 2; le altre `00` e la seguono, comprese
//! le esclusioni delle bande: verificato con il programma del produttore). Lo stato di muto **non** è nell'immagine (openDSP-4x4:
//! nessuna lettura lo riporta), quindi qui non c'è.

use crate::proto::{delay_ms, freq_hz, gain_db, peq_gain_db, q_value};
use act_core::{t, tr};

pub const IMAGE_LEN: usize = 450;
const INPUT_AT: usize = 16;
const INPUT_LEN: usize = 24;
const OUTPUT_AT: usize = 112;
const OUTPUT_LEN: usize = 74;
const PEQ_BYPASS_AT: usize = 412;
/// Bande PEQ per uscita.
pub const BANDS: usize = 7;

/// Pendenza e famiglia di un filtro di incrocio (`0` = escluso).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slope {
    Bypass,
    Bw6,
    Bl6,
    Bw12,
    Bl12,
    Lr12,
    Bw18,
    Bl18,
    Bw24,
    Bl24,
    Lr24,
}

impl Slope {
    pub const ALL: [Slope; 11] = [
        Slope::Bypass,
        Slope::Bw6,
        Slope::Bl6,
        Slope::Bw12,
        Slope::Bl12,
        Slope::Lr12,
        Slope::Bw18,
        Slope::Bl18,
        Slope::Bw24,
        Slope::Bl24,
        Slope::Lr24,
    ];

    pub fn from_raw(b: u8) -> Option<Slope> {
        Slope::ALL.get(b as usize).copied()
    }

    pub fn raw(self) -> u8 {
        Slope::ALL.iter().position(|&s| s == self).unwrap_or(0) as u8
    }

    /// Ordine del filtro (1–4); 0 se escluso.
    pub fn order(self) -> u8 {
        match self {
            Slope::Bypass => 0,
            Slope::Bw6 | Slope::Bl6 => 1,
            Slope::Bw12 | Slope::Bl12 | Slope::Lr12 => 2,
            Slope::Bw18 | Slope::Bl18 => 3,
            Slope::Bw24 | Slope::Bl24 | Slope::Lr24 => 4,
        }
    }

    /// Sigla come nel programma del produttore (BW-18, LR-24…); «off» se escluso.
    pub fn short(self) -> &'static str {
        [
            "off", "BW-6", "BL-6", "BW-12", "BL-12", "LR-12", "BW-18", "BL-18", "BW-24", "BL-24", "LR-24",
        ][self.raw() as usize]
    }

    pub fn from_short(s: &str) -> Option<Slope> {
        Slope::ALL.iter().copied().find(|x| x.short().eq_ignore_ascii_case(s))
    }

    pub fn name(self) -> &'static str {
        match self {
            Slope::Bypass => tr!("escluso", "off"),
            Slope::Bw6 => tr!("Butterworth 6 dB/ott", "Butterworth 6 dB/oct"),
            Slope::Bl6 => tr!("Bessel 6 dB/ott", "Bessel 6 dB/oct"),
            Slope::Bw12 => tr!("Butterworth 12 dB/ott", "Butterworth 12 dB/oct"),
            Slope::Bl12 => tr!("Bessel 12 dB/ott", "Bessel 12 dB/oct"),
            Slope::Lr12 => tr!("Linkwitz-Riley 12 dB/ott", "Linkwitz-Riley 12 dB/oct"),
            Slope::Bw18 => tr!("Butterworth 18 dB/ott", "Butterworth 18 dB/oct"),
            Slope::Bl18 => tr!("Bessel 18 dB/ott", "Bessel 18 dB/oct"),
            Slope::Bw24 => tr!("Butterworth 24 dB/ott", "Butterworth 24 dB/oct"),
            Slope::Bl24 => tr!("Bessel 24 dB/ott", "Bessel 24 dB/oct"),
            Slope::Lr24 => tr!("Linkwitz-Riley 24 dB/ott", "Linkwitz-Riley 24 dB/oct"),
        }
    }
}

/// Tipo di banda PEQ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeqType {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
    AllPass1,
    AllPass2,
}

impl PeqType {
    pub const ALL: [PeqType; 7] = [
        PeqType::Peak,
        PeqType::LowShelf,
        PeqType::HighShelf,
        PeqType::LowPass,
        PeqType::HighPass,
        PeqType::AllPass1,
        PeqType::AllPass2,
    ];

    pub fn from_raw(b: u8) -> Option<PeqType> {
        PeqType::ALL.get(b as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            PeqType::Peak => tr!("campana", "bell"),
            PeqType::LowShelf => tr!("scaffale basso", "low shelf"),
            PeqType::HighShelf => tr!("scaffale alto", "high shelf"),
            PeqType::LowPass => tr!("passa-basso", "low-pass"),
            PeqType::HighPass => tr!("passa-alto", "high-pass"),
            PeqType::AllPass1 => tr!("passa-tutto 1° ord.", "all-pass 1st ord."),
            PeqType::AllPass2 => tr!("passa-tutto 2° ord.", "all-pass 2nd ord."),
        }
    }
}

/// Filtro di incrocio (passa-alto o passa-basso di un'uscita).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Xover {
    pub freq_raw: u16,
    pub slope: Slope,
}

impl Xover {
    pub fn hz(&self) -> f64 {
        freq_hz(self.freq_raw)
    }

    pub fn active(&self) -> bool {
        self.slope != Slope::Bypass
    }
}

/// Banda PEQ.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub gain_raw: u16,
    pub freq_raw: u16,
    pub q_raw: u8,
    pub kind: Option<PeqType>,
    /// Esclusa (bit della maschera a 412–415; da confermare sulle uscite collegate in coppia).
    pub bypassed: bool,
}

impl Band {
    pub fn gain_db(&self) -> f64 {
        peq_gain_db(self.gain_raw)
    }

    pub fn hz(&self) -> f64 {
        freq_hz(self.freq_raw)
    }

    pub fn q(&self) -> f64 {
        q_value(self.q_raw)
    }

    /// Cambia qualcosa: attiva e (per campane e scaffali) con guadagno diverso da 0.
    pub fn effective(&self) -> bool {
        !self.bypassed
            && match self.kind {
                Some(PeqType::Peak | PeqType::LowShelf | PeqType::HighShelf) => self.gain_raw != 120,
                _ => true,
            }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub name: String,
    pub gain_raw: u16,
    pub invert: bool,
    pub gate_threshold_db: f64,
}

impl Input {
    pub fn gain_db(&self) -> f64 {
        gain_db(self.gain_raw)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub name: String,
    /// Ingressi sommati in questa uscita (bit 0 = A … bit 3 = D).
    pub sources: u8,
    pub hpf: Xover,
    pub lpf: Xover,
    pub peq: [Band; BANDS],
    /// Compressore/limitatore: rapporto (0 = 1:1, cioè spento; 15 = limitatore) e soglia.
    pub comp_ratio: u8,
    pub comp_threshold_db: f64,
    pub gain_raw: u16,
    pub invert: bool,
    pub delay_samples: u16,
    /// Uscite del gruppo collegato di cui questa è la prima (bit 0 = uscita 1), 0 se non lo è.
    pub link_mask: u8,
    /// Prima uscita del gruppo (indice da 0) se questa ne segue un'altra.
    pub linked_to: Option<usize>,
}

/// Le regolazioni di un'uscita che ACT può cambiare.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutSettings {
    pub delay_samples: u16,
    pub gain_raw: u16,
    pub hpf: Xover,
    pub lpf: Xover,
    pub invert: bool,
}

impl Output {
    pub fn settings(&self) -> OutSettings {
        OutSettings {
            delay_samples: self.delay_samples,
            gain_raw: self.gain_raw,
            hpf: self.hpf,
            lpf: self.lpf,
            invert: self.invert,
        }
    }

    /// Uscite che seguono questa (collegate), indici da 0.
    pub fn followers(&self, me: usize) -> Vec<usize> {
        (0..4).filter(|&k| k != me && self.link_mask >> k & 1 == 1).collect()
    }

    pub fn gain_db(&self) -> f64 {
        gain_db(self.gain_raw)
    }

    pub fn delay_ms(&self) -> f64 {
        delay_ms(self.delay_samples)
    }

    /// Nomi degli ingressi sommati, es. "C+D".
    pub fn sources_text(&self) -> String {
        let s: Vec<&str> = ["A", "B", "C", "D"]
            .iter()
            .enumerate()
            .filter(|(i, _)| self.sources >> i & 1 == 1)
            .map(|(_, n)| *n)
            .collect();
        if s.is_empty() {
            tr!("nessuno", "none").into()
        } else {
            s.join("+")
        }
    }

    pub fn compressor_on(&self) -> bool {
        self.comp_ratio != 0
    }
}

/// Configurazione attiva del DSP.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub name: String,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    b[o] as u16 | (b[o + 1] as u16) << 8
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches(['\0', ' ']).to_string()
}

impl Config {
    pub fn parse(img: &[u8]) -> Result<Config, String> {
        if img.len() < IMAGE_LEN {
            return Err(t!(
                "configurazione di {} byte invece di {IMAGE_LEN}",
                "configuration of {} bytes instead of {IMAGE_LEN}",
                img.len()
            ));
        }
        if img[0..2] != [0xff, 0xff] {
            return Err(tr!(
                "configurazione senza il segno iniziale ff ff",
                "configuration without the ff ff start mark"
            )
            .into());
        }
        let inputs = (0..4)
            .map(|k| {
                let b = &img[INPUT_AT + INPUT_LEN * k..][..INPUT_LEN];
                Input {
                    name: text(&b[0..8]),
                    gain_raw: u16_at(b, 18),
                    invert: b[20] != 0,
                    gate_threshold_db: u16_at(b, 16) as f64 / 2.0 - 90.0,
                }
            })
            .collect();
        let block = |k: usize| &img[OUTPUT_AT + OUTPUT_LEN * k..][..OUTPUT_LEN];
        let link_mask = |k: usize| block(k)[72] & 0x0f;
        // prima uscita del gruppo che comprende k (se non è k stessa)
        let master = |k: usize| (0..4).find(|&m| m != k && link_mask(m) >> k & 1 == 1 && link_mask(m) >> m & 1 == 1);
        let mut outputs = Vec::new();
        for k in 0..4 {
            let b = block(k);
            let slope = |raw: u8| {
                Slope::from_raw(raw).ok_or(t!(
                    "uscita {}: pendenza sconosciuta {raw}",
                    "output {}: unknown slope {raw}",
                    k + 1
                ))
            };
            let linked_to = if link_mask(k) == 0 { master(k) } else { None };
            let mask = img[PEQ_BYPASS_AT + linked_to.unwrap_or(k)];
            let peq = std::array::from_fn(|j| {
                let o = 16 + 6 * j;
                Band {
                    gain_raw: u16_at(b, o),
                    freq_raw: u16_at(b, o + 2),
                    q_raw: b[o + 4],
                    kind: PeqType::from_raw(b[o + 5]),
                    bypassed: mask >> j & 1 == 1,
                }
            });
            outputs.push(Output {
                name: text(&b[0..8]),
                sources: b[8] & 0x0f,
                hpf: Xover {
                    freq_raw: u16_at(b, 10),
                    slope: slope(b[14])?,
                },
                lpf: Xover {
                    freq_raw: u16_at(b, 12),
                    slope: slope(b[15])?,
                },
                peq,
                comp_ratio: b[58],
                comp_threshold_db: u16_at(b, 64) as f64 / 2.0 - 90.0,
                gain_raw: u16_at(b, 66),
                invert: b[68] != 0,
                delay_samples: u16_at(b, 70),
                link_mask: link_mask(k),
                linked_to,
            });
        }
        Ok(Config {
            name: text(&img[2..16]),
            inputs,
            outputs,
        })
    }
}
