//! Trama, richieste e scale dei valori del DSP t.racks 4x4 Mini / Mini Pro.
//!
//! Trama (in un report HID da 64 byte, il resto è riempitivo da ignorare):
//! `10 02 SRC DST LEN payload… 10 03 CHK`, con SRC/DST = `00 01` dal computer al DSP e `01 00` al
//! ritorno, `CHK` = XOR di LEN e di tutti i byte del payload. Nessun raddoppio dei `10` dentro il
//! payload (risposta al saluto `10 02 01 00 02 10 1f 10 03 0d`, letta sul DSP).

use act_core::{t, tr};

/// Fornitore e prodotto USB.
pub const VID: u16 = 0x0168;
pub const PID: u16 = 0x0821;
/// Byte di un report HID.
pub const REPORT: usize = 64;
/// Frequenza di lavoro del DSP (ritardi in campioni).
pub const FS: f64 = 48_000.0;

/// Richieste di sola lettura: le uniche che ACT sa mandare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    /// Saluto iniziale (`0x10`): risponde `10 1f`.
    Hello,
    /// Modello e firmware (`0x13`), es. "4x4MINIPRO V010".
    Firmware,
    /// Informazioni (`0x2c`): il byte 6 è 1 se il DSP è bloccato con il PIN.
    Info,
    /// Preset attivo (`0x14`): 0 = F00 di fabbrica, 1..30 = U01..U30.
    ActivePreset,
    /// Nome del preset utente U(n+1) (`0x29 n`, n = 0..29).
    PresetName(u8),
    /// Pagina n (0..8) della configurazione attiva (`0x27 n`, risposta `0x24 n` + 50 byte).
    ConfigPage(u8),
    /// Livelli degli 8 canali (`0x40`).
    Levels,
}

impl Read {
    pub fn payload(self) -> Vec<u8> {
        match self {
            Read::Hello => vec![0x10],
            Read::Firmware => vec![0x13],
            Read::Info => vec![0x2c],
            Read::ActivePreset => vec![0x14],
            Read::PresetName(i) => vec![0x29, i.min(29)],
            Read::ConfigPage(p) => vec![0x27, p.min(8)],
            Read::Levels => vec![0x40],
        }
    }

    /// Primo byte della risposta attesa.
    pub fn reply_code(self) -> u8 {
        match self {
            Read::ConfigPage(_) => 0x24,
            r => r.payload()[0],
        }
    }

    /// Byte che identificano la risposta giusta (codice e, se c'è, indice).
    pub fn reply_prefix(self) -> Vec<u8> {
        match self {
            Read::PresetName(i) => vec![0x29, i.min(29)],
            Read::ConfigPage(p) => vec![0x24, p.min(8)],
            r => vec![r.reply_code()],
        }
    }
}

/// XOR della lunghezza e del payload.
pub fn checksum(payload: &[u8]) -> u8 {
    payload.iter().fold(payload.len() as u8, |a, b| a ^ b)
}

/// Report da mandare al DSP per una richiesta.
pub fn encode(r: Read) -> [u8; REPORT] {
    frame(&r.payload())
}

/// Report con un payload qualsiasi (solo per le richieste di [`Read`] e [`Write`]).
fn frame(p: &[u8]) -> [u8; REPORT] {
    let mut f = [0u8; REPORT];
    f[..5].copy_from_slice(&[0x10, 0x02, 0x00, 0x01, p.len() as u8]);
    f[5..5 + p.len()].copy_from_slice(p);
    let e = 5 + p.len();
    f[e..e + 3].copy_from_slice(&[0x10, 0x03, checksum(p)]);
    f
}

/// Scritture permesse: l'elenco chiuso dei comandi che ACT può mandare. Le uscite sono 0..3
/// (uscita 1..4). Il DSP risponde a ognuna con `01`.
///
/// Non ci sono, e non vanno aggiunti senza una ragione forte: PIN di blocco (`0x2f`, blocca il DSP),
/// salvataggio sul preset di fabbrica (`0x21 00`), ripristino e riavvio (`0x23`, `0x25`, `0x04`),
/// matrice e collegamenti (`0x3a`, `0x3b`, `0x2a`), nomi dei canali.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    /// Ritardo di un'uscita in campioni a 48 kHz (`0x38`, fino a [`MAX_DELAY`]).
    Delay { out: u8, samples: u16 },
    /// Guadagno di un'uscita, raw 0–400 (`0x34`, vedi [`gain_db`]).
    Gain { out: u8, raw: u16 },
    /// Passa-basso di un'uscita: frequenza raw 0–300 e pendenza (0 = escluso) (`0x31`).
    LowPass { out: u8, freq_raw: u16, slope: u8 },
    /// Passa-alto di un'uscita (`0x32`).
    HighPass { out: u8, freq_raw: u16, slope: u8 },
    /// Polarità di un'uscita (`0x36`).
    Invert { out: u8, on: bool },
    /// Muto di un'uscita (`0x35`; il DSP non lo riporta nella configurazione).
    Mute { out: u8, on: bool },
    /// Nome da dare alla configurazione attiva prima di salvarla (`0x26`, al massimo 14 caratteri
    /// ASCII: con un nome più lungo il firmware si blocca).
    PresetName(String),
    /// Salva la configurazione attiva nel preset utente U01..U30 (`0x21`, slot 1..30; mai 0).
    StorePreset(u8),
    /// Fine di un salvataggio (`0x12`), come il programma del produttore.
    Activate,
}

impl Write {
    /// Payload, o un errore se i valori sono fuori dai limiti (non si manda niente).
    pub fn payload(&self) -> Result<Vec<u8>, String> {
        let ch = |out: u8| {
            if out < 4 {
                Ok(0x04 + out)
            } else {
                Err(t!("uscita {} inesistente", "output {} does not exist", out as u16 + 1))
            }
        };
        let lh = |v: u16| [v as u8, (v >> 8) as u8];
        Ok(match self {
            Write::Delay { out, samples } => {
                if *samples > MAX_DELAY {
                    return Err(t!(
                        "ritardo di {samples} campioni oltre il massimo {MAX_DELAY}",
                        "delay of {samples} samples above the maximum {MAX_DELAY}"
                    ));
                }
                [vec![0x38, ch(*out)?], lh(*samples).to_vec()].concat()
            }
            Write::Gain { out, raw } => {
                if *raw > 400 {
                    return Err(t!("guadagno raw {raw} oltre 400", "raw gain {raw} above 400"));
                }
                [vec![0x34, ch(*out)?], lh(*raw).to_vec()].concat()
            }
            Write::LowPass { out, freq_raw, slope } | Write::HighPass { out, freq_raw, slope } => {
                if *freq_raw > 300 || *slope > 10 {
                    return Err(t!(
                        "filtro fuori scala (frequenza {freq_raw}, pendenza {slope})",
                        "filter out of range (frequency {freq_raw}, slope {slope})"
                    ));
                }
                let op = if matches!(self, Write::LowPass { .. }) {
                    0x31
                } else {
                    0x32
                };
                [vec![op, ch(*out)?], lh(*freq_raw).to_vec(), vec![*slope]].concat()
            }
            Write::Invert { out, on } => vec![0x36, ch(*out)?, *on as u8],
            Write::Mute { out, on } => vec![0x35, ch(*out)?, *on as u8],
            Write::PresetName(n) => {
                if n.len() > 14 || !n.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                    return Err(t!(
                        "nome «{n}»: al massimo 14 caratteri ASCII",
                        "name «{n}»: at most 14 ASCII characters"
                    ));
                }
                [vec![0x26], format!("{n:<14}").into_bytes()].concat()
            }
            Write::StorePreset(slot) => {
                if !(1..=30).contains(slot) {
                    return Err(t!(
                        "preset {slot}: si salva solo in U01..U30 (mai sul preset di fabbrica)",
                        "preset {slot}: saving only to U01..U30 (never to the factory preset)"
                    ));
                }
                vec![0x21, *slot]
            }
            Write::Activate => vec![0x12],
        })
    }

    pub fn encode(&self) -> Result<[u8; REPORT], String> {
        Ok(frame(&self.payload()?))
    }
}

/// Payload di una risposta del DSP (controlla intestazione, fine trama e checksum).
pub fn decode(report: &[u8]) -> Result<Vec<u8>, String> {
    let i = report
        .windows(4)
        .position(|w| w == [0x10, 0x02, 0x01, 0x00])
        .ok_or(tr!("risposta senza intestazione", "reply without header"))?;
    let n = *report.get(i + 4).ok_or(tr!("risposta troncata", "truncated reply"))? as usize;
    let p = report
        .get(i + 5..i + 5 + n)
        .ok_or(tr!("risposta troncata", "truncated reply"))?;
    let tail = report
        .get(i + 5 + n..i + 8 + n)
        .ok_or(tr!("risposta troncata", "truncated reply"))?;
    if tail[..2] != [0x10, 0x03] {
        return Err(tr!("fine trama mancante", "end of frame missing").into());
    }
    if tail[2] != checksum(p) {
        return Err(t!(
            "checksum sbagliato ({:02x} invece di {:02x})",
            "wrong checksum ({:02x} instead of {:02x})",
            tail[2],
            checksum(p)
        ));
    }
    Ok(p.to_vec())
}

// ---------------------------------------------------------------- scale dei valori

/// Guadagno di ingressi e uscite: raw 0–400, 0,5 dB a passo sotto −20 dB, 0,1 dB sopra
/// (−60…+12 dB; 0 dB = 280, letto sul DSP).
pub fn gain_db(raw: u16) -> f64 {
    let r = raw.min(400) as f64;
    if r < 80.0 {
        r / 2.0 - 60.0
    } else {
        (r - 80.0) / 10.0 - 20.0
    }
}

pub fn gain_raw(db: f64) -> u16 {
    if db < -20.0 {
        ((db + 60.0) * 2.0).round().clamp(0.0, 79.0) as u16
    } else {
        (80.0 + (db + 20.0) * 10.0).round().clamp(80.0, 400.0) as u16
    }
}

/// Frequenza di filtri e PEQ: raw 0–300, logaritmica da 19,7 Hz a 20,16 kHz (30 passi per ottava).
pub fn freq_hz(raw: u16) -> f64 {
    19.70 * (20160.0f64 / 19.70).powf(raw.min(300) as f64 / 300.0)
}

pub fn freq_raw(hz: f64) -> u16 {
    ((hz / 19.70).ln() / (20160.0f64 / 19.70).ln() * 300.0)
        .round()
        .clamp(0.0, 300.0) as u16
}

/// Q delle PEQ: raw 0–100, Q = 0,4·320^(raw/100) (0,4…128).
pub fn q_value(raw: u8) -> f64 {
    0.4 * 320f64.powf(raw.min(100) as f64 / 100.0)
}

/// Guadagno delle PEQ: raw 0–240, 0 dB = 120, passo 0,1 dB (±12 dB).
pub fn peq_gain_db(raw: u16) -> f64 {
    (raw.min(240) as f64 - 120.0) / 10.0
}

/// Ritardo delle uscite in campioni a 48 kHz (0–32640 = 680 ms).
pub const MAX_DELAY: u16 = 32640;

pub fn delay_ms(samples: u16) -> f64 {
    samples as f64 / FS * 1000.0
}

/// Livello dei misuratori (24 bit lineari) in dB sulla scala del programma del produttore
/// (0 dB ≈ 0 dBu, fondo scala dell'ingresso ≈ +10 dB).
pub fn level_db(level24: u32) -> f64 {
    20.0 * (level24.max(1) as f64 / 524_288.0).log10() + 28.0
}

/// Livello oltre il quale il programma del produttore accende «Clip».
pub const LEVEL_CLIP: u32 = 74_058;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trame_come_le_catture() {
        // trame documentate (miniDSP-Linux) e mandate a un DSP vero
        assert_eq!(
            encode(Read::Hello)[..9],
            [0x10, 0x02, 0x00, 0x01, 0x01, 0x10, 0x10, 0x03, 0x11]
        );
        assert_eq!(
            encode(Read::Levels)[..9],
            [0x10, 0x02, 0x00, 0x01, 0x01, 0x40, 0x10, 0x03, 0x41]
        );
        assert_eq!(
            encode(Read::Firmware)[..9],
            [0x10, 0x02, 0x00, 0x01, 0x01, 0x13, 0x10, 0x03, 0x12]
        );
        assert!(encode(Read::ConfigPage(3))[10..].iter().all(|&b| b == 0));
    }

    #[test]
    fn risposte_lette_sul_dsp() {
        // byte veri: dopo la trama restano byte di risposte precedenti
        let hello = "10 02 01 00 02 10 1f 10 03 0d 00 04 00 00 09 00 00 07 00 00 22 00 00 23";
        let fw = "10 02 01 00 10 13 34 78 34 4d 49 4e 49 50 52 4f 20 56 30 31 30 10 03 72 00 00";
        let preset = "10 02 01 00 02 14 01 10 03 17 00 00 00 10 03 0c 20 56 30 31 30 10 03 72";
        let h = |s: &str| {
            s.split(' ')
                .map(|x| u8::from_str_radix(x, 16).unwrap())
                .collect::<Vec<u8>>()
        };
        assert_eq!(decode(&h(hello)).unwrap(), [0x10, 0x1f]);
        assert_eq!(&decode(&h(fw)).unwrap()[1..], b"4x4MINIPRO V010");
        assert_eq!(decode(&h(preset)).unwrap(), [0x14, 0x01]);
        let mut bad = h(preset);
        bad[9] ^= 1;
        assert!(decode(&bad).is_err());
    }

    #[test]
    fn scritture_e_limiti() {
        let w = |x: Write| x.payload().unwrap();
        assert_eq!(w(Write::Delay { out: 3, samples: 32640 }), [0x38, 0x07, 0x80, 0x7f]);
        assert_eq!(w(Write::Gain { out: 0, raw: 280 }), [0x34, 0x04, 0x18, 0x01]);
        assert_eq!(
            w(Write::LowPass {
                out: 2,
                freq_raw: 31,
                slope: 10
            }),
            [0x31, 0x06, 31, 0, 10]
        );
        assert_eq!(
            w(Write::HighPass {
                out: 2,
                freq_raw: 300,
                slope: 0
            }),
            [0x32, 0x06, 0x2c, 0x01, 0]
        );
        assert_eq!(w(Write::Invert { out: 1, on: true }), [0x36, 0x05, 1]);
        assert_eq!(w(Write::StorePreset(4)), [0x21, 4]);
        assert_eq!(w(Write::PresetName("ACT backup".into())).len(), 15);
        // trama del muto documentata: 10 02 00 01 03 35 04 01 10 03 33
        assert_eq!(
            Write::Mute { out: 0, on: true }.encode().unwrap()[..11],
            [0x10, 0x02, 0x00, 0x01, 0x03, 0x35, 0x04, 0x01, 0x10, 0x03, 0x33]
        );
        for bad in [
            Write::StorePreset(0),
            Write::StorePreset(31),
            Write::PresetName("quindici lettere".into()),
            Write::PresetName("città".into()),
            Write::Delay { out: 4, samples: 0 },
            Write::Delay {
                out: 0,
                samples: MAX_DELAY + 1,
            },
            Write::Gain { out: 0, raw: 401 },
            Write::LowPass {
                out: 0,
                freq_raw: 301,
                slope: 1,
            },
            Write::LowPass {
                out: 0,
                freq_raw: 1,
                slope: 11,
            },
        ] {
            assert!(bad.payload().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn scale() {
        assert_eq!(gain_db(280), 0.0);
        assert_eq!(gain_db(400), 12.0);
        assert_eq!(gain_db(0), -60.0);
        for raw in 0..=400 {
            assert_eq!(gain_raw(gain_db(raw)), raw);
        }
        assert!((freq_hz(0) - 19.70).abs() < 1e-9 && (freq_hz(300) - 20160.0).abs() < 1e-6);
        assert!((freq_hz(128) - 379.1).abs() < 0.1, "{}", freq_hz(128));
        for raw in 0..=300 {
            assert_eq!(freq_raw(freq_hz(raw)), raw);
        }
        assert!((q_value(25) - 1.6919).abs() < 1e-3);
        assert_eq!(peq_gain_db(180), 6.0);
        assert!((delay_ms(MAX_DELAY) - 680.0).abs() < 1e-9);
    }
}
