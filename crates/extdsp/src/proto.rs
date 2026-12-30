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

/// Primo canale di uscita nella numerazione comune: 0–3 = ingressi A–D, 4–7 = uscite 1–4.
pub const OUT: u8 = 4;

/// Scritture permesse: l'elenco chiuso dei comandi che ACT può mandare. `out` = uscita 0..3 (uscita
/// 1..4), `input` = ingresso 0..3 (A..D), `ch` = canale nella numerazione comune ([`OUT`]). Il DSP
/// risponde a ognuna con `01`.
///
/// Non ci sono, e non vanno aggiunti senza una ragione forte: PIN di blocco (`0x2f`, blocca il DSP),
/// preset di fabbrica (`0x21 00`, `0x20 00`), ripristino e riavvio (`0x23`, `0x25`, `0x04`),
/// generatore di prova (`0x39`, suona a tutto volume).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    /// Ritardo di un'uscita in campioni a 48 kHz (`0x38`, fino a [`MAX_DELAY`]).
    Delay { out: u8, samples: u16 },
    /// Guadagno di un canale, raw 0–400 (`0x34`, vedi [`gain_db`]).
    Gain { ch: u8, raw: u16 },
    /// Passa-basso di un'uscita: frequenza raw 0–300 e pendenza (0 = escluso) (`0x31`).
    LowPass { out: u8, freq_raw: u16, slope: u8 },
    /// Passa-alto di un'uscita (`0x32`).
    HighPass { out: u8, freq_raw: u16, slope: u8 },
    /// Polarità di un canale (`0x36`).
    Invert { ch: u8, on: bool },
    /// Muto di un canale (`0x35`; il Mini Pro non lo riporta nella configurazione).
    Mute { ch: u8, on: bool },
    /// Banda PEQ 0..6 di un'uscita (`0x33`).
    Peq {
        out: u8,
        band: u8,
        gain_raw: u16,
        freq_raw: u16,
        q_raw: u8,
        kind: u8,
        bypass: bool,
    },
    /// Compressore/limitatore di un'uscita (`0x30`).
    Comp { out: u8, comp: Comp },
    /// Gate di un ingresso (`0x3e`).
    Gate { input: u8, gate: Gate },
    /// Ingressi sommati in un'uscita (`0x3a`, bit 0 = A).
    Route { out: u8, sources: u8 },
    /// Prima di collegare: `slave` prende le regolazioni di `master` (`0x2a`).
    PrepareLink { master: u8, slave: u8 },
    /// Collegamento di un canale (`0x3b`): la maschera del gruppo per il primo, 0 per chi lo segue, il
    /// proprio bit se è da solo. Va chiuso con [`Write::Activate`].
    Link { ch: u8, mask: u8 },
    /// Nome di un canale (`0x3d`, al massimo 8 caratteri ASCII).
    ChannelName { ch: u8, name: String },
    /// Carica un preset utente U01..U30 (`0x20`): sostituisce la configurazione attiva.
    LoadPreset(u8),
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
        let any = |c: u8| {
            if c < 8 {
                Ok(c)
            } else {
                Err(t!("canale {c} inesistente", "channel {c} does not exist"))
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
            Write::Gain { ch, raw } => {
                if *raw > 400 {
                    return Err(t!("guadagno raw {raw} oltre 400", "raw gain {raw} above 400"));
                }
                [vec![0x34, any(*ch)?], lh(*raw).to_vec()].concat()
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
            Write::Invert { ch, on } => vec![0x36, any(*ch)?, *on as u8],
            Write::Mute { ch, on } => vec![0x35, any(*ch)?, *on as u8],
            Write::Peq {
                out,
                band,
                gain_raw,
                freq_raw,
                q_raw,
                kind,
                bypass,
            } => {
                if *band > 6 || *gain_raw > 240 || *freq_raw > 300 || *q_raw > 100 || *kind > 6 {
                    return Err(t!("banda PEQ fuori scala: {self:?}", "PEQ band out of range: {self:?}"));
                }
                let (g, f) = (lh(*gain_raw), lh(*freq_raw));
                vec![
                    0x33,
                    ch(*out)?,
                    *band,
                    g[0],
                    g[1],
                    f[0],
                    f[1],
                    *q_raw,
                    *kind,
                    *bypass as u8,
                ]
            }
            Write::Comp { out, comp: c } => {
                if c.ratio > 15
                    || c.knee > 12
                    || c.attack_raw > 998
                    || !(9..=2999).contains(&c.release_raw)
                    || c.threshold_raw > 220
                {
                    return Err(t!("compressore fuori scala: {c:?}", "compressor out of range: {c:?}"));
                }
                let mut v = vec![0x30, ch(*out)?, c.ratio, c.knee];
                [c.attack_raw, c.release_raw, c.threshold_raw]
                    .iter()
                    .for_each(|x| v.extend(lh(*x)));
                v
            }
            Write::Gate { input, gate: g } => {
                if *input > 3
                    || g.attack_raw > 998
                    || g.release_raw > 2999
                    || !(9..=998).contains(&g.hold_raw)
                    || g.threshold_raw > 180
                {
                    return Err(t!("gate fuori scala: {g:?}", "gate out of range: {g:?}"));
                }
                let mut v = vec![0x3e, *input];
                [g.attack_raw, g.release_raw, g.hold_raw, g.threshold_raw]
                    .iter()
                    .for_each(|x| v.extend(lh(*x)));
                v
            }
            Write::Route { out, sources } => {
                if *sources > 15 {
                    return Err(t!(
                        "ingressi {sources:#x} inesistenti",
                        "inputs {sources:#x} do not exist"
                    ));
                }
                vec![0x3a, ch(*out)?, *sources]
            }
            Write::PrepareLink { master, slave } => {
                if master == slave || (*master < OUT) != (*slave < OUT) {
                    return Err(t!(
                        "collegamento {master}–{slave} impossibile",
                        "link {master}–{slave} impossible"
                    ));
                }
                vec![0x2a, any(*master)?, any(*slave)?]
            }
            Write::Link { ch, mask } => {
                if *mask > 15 {
                    return Err(t!("gruppo {mask:#x} inesistente", "group {mask:#x} does not exist"));
                }
                vec![0x3b, any(*ch)?, *mask]
            }
            Write::ChannelName { ch, name } => {
                if name.len() > 8 || !name.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                    return Err(t!(
                        "nome «{name}»: al massimo 8 caratteri ASCII",
                        "name «{name}»: at most 8 ASCII characters"
                    ));
                }
                let mut v = vec![0x3d, any(*ch)?];
                v.extend(name.bytes());
                v.resize(10, 0);
                v
            }
            Write::LoadPreset(slot) => {
                if !(1..=30).contains(slot) {
                    return Err(t!(
                        "preset {slot}: si caricano solo U01..U30",
                        "preset {slot}: only U01..U30 can be loaded"
                    ));
                }
                vec![0x20, *slot]
            }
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

pub fn q_raw(q: f64) -> u8 {
    ((q / 0.4).ln() / 320f64.ln() * 100.0).round().clamp(0.0, 100.0) as u8
}

/// Compressore/limitatore di un'uscita, valori come nel DSP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Comp {
    /// Indice in [`RATIOS`]; 0 = 1:1, cioè spento.
    pub ratio: u8,
    /// Ginocchio in dB, 0–12.
    pub knee: u8,
    /// Attacco e rilascio: ms − 1 (0–998 e 9–2999).
    pub attack_raw: u16,
    pub release_raw: u16,
    /// Soglia, 0–220 ([`threshold_db`]).
    pub threshold_raw: u16,
}

/// Rapporti del compressore, nell'ordine del DSP.
pub const RATIOS: [&str; 16] = [
    "1:1.0", "1:1.1", "1:1.3", "1:1.5", "1:1.7", "1:2.0", "1:2.5", "1:3.0", "1:3.5", "1:4.0", "1:5.0", "1:6.0",
    "1:8.0", "1:10", "1:20", "Limit",
];

/// Gate di un ingresso, valori come nel DSP: tempi in ms − 1, soglia 0–180 (0 = −90 dB, spento).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    pub attack_raw: u16,
    pub release_raw: u16,
    pub hold_raw: u16,
    pub threshold_raw: u16,
}

/// Soglia di compressore e gate: 0,5 dB a passo da −90 dB.
pub fn threshold_db(raw: u16) -> f64 {
    raw as f64 / 2.0 - 90.0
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
        assert_eq!(w(Write::Gain { ch: OUT, raw: 280 }), [0x34, 0x04, 0x18, 0x01]);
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
        assert_eq!(w(Write::Invert { ch: OUT + 1, on: true }), [0x36, 0x05, 1]);
        assert_eq!(w(Write::StorePreset(4)), [0x21, 4]);
        assert_eq!(w(Write::PresetName("ACT backup".into())).len(), 15);
        // payload catturati dal programma del produttore (miniDSP-Linux, `analysis/protocol.md`)
        let peq = |gain_raw, freq_raw, q_raw, kind, bypass| Write::Peq {
            out: 0,
            band: 0,
            gain_raw,
            freq_raw,
            q_raw,
            kind,
            bypass,
        };
        assert_eq!(w(peq(120, 0, 25, 0, false)), [0x33, 4, 0, 0x78, 0, 0, 0, 0x19, 0, 0]);
        assert_eq!(w(peq(120, 0, 10, 1, true)), [0x33, 4, 0, 0x78, 0, 0, 0, 0x0a, 1, 1]);
        assert_eq!(w(Write::Route { out: 0, sources: 3 }), [0x3a, 4, 3]);
        assert_eq!(w(Write::PrepareLink { master: 4, slave: 5 }), [0x2a, 4, 5]);
        assert_eq!(w(Write::Link { ch: 4, mask: 3 }), [0x3b, 4, 3]);
        assert_eq!(w(Write::LoadPreset(30)), [0x20, 0x1e]);
        let name = |ch, n: &str| Write::ChannelName { ch, name: n.into() };
        assert_eq!(w(name(6, "AUSGANG3")), *b"\x3d\x06AUSGANG3");
        assert_eq!(w(name(0, "InA")), *b"\x3d\x00InA\0\0\0\0\0");
        let comp = Comp {
            ratio: 0,
            knee: 0,
            attack_raw: 49,
            release_raw: 499,
            threshold_raw: 220,
        };
        assert_eq!(w(Write::Comp { out: 2, comp }), [0x30, 6, 0, 0, 49, 0, 0xf3, 1, 220, 0]);
        let gate = Gate {
            attack_raw: 998,
            release_raw: 2999,
            hold_raw: 9,
            threshold_raw: 180,
        };
        assert_eq!(
            w(Write::Gate { input: 2, gate }),
            [0x3e, 2, 0xe6, 3, 0xb7, 0x0b, 9, 0, 180, 0]
        );
        for bad in [
            peq(241, 0, 0, 0, false),
            peq(0, 301, 0, 0, false),
            peq(0, 0, 101, 0, false),
            peq(0, 0, 0, 7, false),
            Write::Route { out: 4, sources: 1 },
            Write::Route { out: 0, sources: 16 },
            Write::PrepareLink { master: 3, slave: 4 },
            Write::PrepareLink { master: 4, slave: 4 },
            Write::Link { ch: 8, mask: 1 },
            Write::LoadPreset(0),
            Write::LoadPreset(31),
            name(0, "novelette"),
            Write::Comp {
                out: 0,
                comp: Comp { release_raw: 8, ..comp },
            },
            Write::Gate {
                input: 0,
                gate: Gate { hold_raw: 8, ..gate },
            },
            Write::Gate { input: 4, gate },
        ] {
            assert!(bad.payload().is_err(), "{bad:?}");
        }
        // trama del muto documentata: 10 02 00 01 03 35 04 01 10 03 33
        assert_eq!(
            Write::Mute { ch: OUT, on: true }.encode().unwrap()[..11],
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
            Write::Gain { ch: OUT, raw: 401 },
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
        for raw in 0..=100 {
            assert_eq!(q_raw(q_value(raw)), raw);
        }
        assert_eq!((threshold_db(0), threshold_db(220)), (-90.0, 20.0));
        assert_eq!(peq_gain_db(180), 6.0);
        assert!((delay_ms(MAX_DELAY) - 680.0).abs() < 1e-9);
    }
}
