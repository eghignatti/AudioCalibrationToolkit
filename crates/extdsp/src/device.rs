//! Dialogo con il DSP: richiesta → risposta, lettura dello stato e dei livelli.

use act_core::{t, tr};
use std::fmt;
use std::io;
use std::time::Duration;

use crate::config::{Config, IMAGE_LEN, OutSettings};
use crate::proto::{self, REPORT, Read, Write};

/// Canale verso il DSP (hidraw sul sistema, finto nelle prove).
pub trait Link {
    fn send(&mut self, report: &[u8; REPORT]) -> io::Result<()>;
    /// Un report in arrivo, o None se entro `timeout` non arriva niente.
    fn recv(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>>;
}

#[derive(Debug)]
pub enum Error {
    NotFound,
    Busy,
    Io(io::Error),
    NoReply(Read),
    NoAck(Write),
    Refused(String),
    Mismatch(String),
    Locked,
    Unknown(String),
    Bad(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotFound => f.write_str(&t!(
                "DSP non trovato (collegato via USB? acceso?)",
                "DSP not found (connected by USB? switched on?)"
            )),
            Error::Busy => f.write_str(&t!(
                "DSP già in uso da un altro programma (il programma del produttore in una VM?)",
                "DSP in use by another program (the manufacturer's program in a VM?)"
            )),
            // in Flatpak senza il permesso sui dispositivi il nodo c'è in /sys ma non in /dev
            Error::Io(e) if matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::NotFound) => f
                .write_str(&t!(
                    "nessun permesso sul DSP: serve la regola udev (vedi la guida, «DSP esterno»)",
                    "no permission on the DSP: the udev rule is needed (see the guide, «External DSP»)"
                )),
            Error::Io(e) => f.write_str(&t!(
                "errore di comunicazione col DSP: {e}",
                "communication error with the DSP: {e}"
            )),
            Error::NoReply(r) => f.write_str(&t!("il DSP non risponde ({r:?})", "the DSP does not reply ({r:?})")),
            Error::NoAck(w) => f.write_str(&t!(
                "il DSP non ha confermato la scrittura ({w:?})",
                "the DSP did not confirm the write ({w:?})"
            )),
            Error::Refused(m) => f.write_str(&t!("scrittura rifiutata da ACT: {m}", "write refused by ACT: {m}")),
            Error::Mismatch(m) => f.write_str(&t!(
                "il DSP non ha preso il valore: {m}",
                "the DSP did not take the value: {m}"
            )),
            Error::Locked => f.write_str(&t!(
                "il DSP è bloccato con un PIN: sbloccalo dal programma del produttore",
                "the DSP is locked with a PIN: unlock it from the manufacturer's program"
            )),
            Error::Unknown(m) => f.write_str(&t!("DSP non riconosciuto: {m}", "DSP not recognized: {m}")),
            Error::Bad(m) => f.write_str(&t!(
                "risposta del DSP non valida: {m}",
                "invalid reply from the DSP: {m}"
            )),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::WouldBlock {
            Error::Busy
        } else {
            Error::Io(e)
        }
    }
}

/// Stato letto dal DSP.
#[derive(Clone, Debug)]
pub struct State {
    /// Modello e versione, es. "4x4MINIPRO V010".
    pub firmware: String,
    /// Preset attivo: 0 = F00 (fabbrica), 1..30 = U01..U30.
    pub active_preset: u8,
    /// Nomi dei preset utente U01..U30 ("Default Preset" = vuoto).
    pub preset_names: Vec<String>,
    pub config: Config,
    /// Immagine grezza della configurazione (per salvarla e ripristinarla).
    pub image: Vec<u8>,
}

impl State {
    /// Nome del preset attivo.
    pub fn active_name(&self) -> String {
        match self.active_preset {
            0 => tr!("F00 (fabbrica)", "F00 (factory)").into(),
            n => format!(
                "U{n:02} {}",
                self.preset_names.get(n as usize - 1).map(String::as_str).unwrap_or("?")
            ),
        }
    }

    /// Preset utente non vuoti, es. ["U01 Preset uno", …].
    pub fn used_presets(&self) -> Vec<String> {
        self.preset_names
            .iter()
            .enumerate()
            .filter(|(_, n)| n.as_str() != "Default Preset")
            .map(|(i, n)| format!("U{:02} {n}", i + 1))
            .collect()
    }

    /// Stato in JSON (per i progetti e `act-engine dsp --json`).
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "firmware": self.firmware,
            "preset_attivo": self.active_preset,
            "nomi_preset": self.preset_names,
            "immagine": self.image.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Result<State, String> {
        let hex = v["immagine"]
            .as_str()
            .ok_or(tr!("immagine mancante", "image missing"))?;
        let image = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|e| e.to_string()))
            .collect::<Result<Vec<u8>, _>>()?;
        Ok(State {
            firmware: v["firmware"].as_str().unwrap_or("").into(),
            active_preset: v["preset_attivo"].as_u64().unwrap_or(0) as u8,
            preset_names: v["nomi_preset"]
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default(),
            config: Config::parse(&image)?,
            image,
        })
    }
}

/// Livelli degli 8 canali (24 bit lineari): ingressi A–D, uscite 1–4.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    pub inputs: [u32; 4],
    pub outputs: [u32; 4],
    /// Uscite col limitatore in azione (bit 0 = uscita 1).
    pub limiting: u8,
}

impl Levels {
    pub fn parse(p: &[u8]) -> Result<Levels, String> {
        if p.len() < 26 || p[0] != 0x40 {
            return Err(tr!("livelli troncati", "levels truncated").into());
        }
        // terne [medio, alto, basso]; ff ff ff = 0 (come il programma del produttore)
        let ch = |k: usize| {
            let t = &p[1 + 3 * k..4 + 3 * k];
            if t == [0xff, 0xff, 0xff] {
                0
            } else {
                t[2] as u32 | (t[0] as u32) << 8 | (t[1] as u32) << 16
            }
        };
        Ok(Levels {
            inputs: std::array::from_fn(ch),
            outputs: std::array::from_fn(|k| ch(4 + k)),
            limiting: p[25] & 0x0f,
        })
    }
}

/// DSP aperto.
pub struct Device<L: Link> {
    link: L,
    /// Attesa massima per una risposta.
    pub timeout: Duration,
}

impl<L: Link> Device<L> {
    pub fn new(link: L) -> Self {
        Device {
            link,
            timeout: Duration::from_millis(500),
        }
    }

    /// Manda una richiesta e aspetta la sua risposta (fino a 3 tentativi); le risposte che non
    /// c'entrano (residui di richieste precedenti) si scartano.
    pub fn ask(&mut self, r: Read) -> Result<Vec<u8>, Error> {
        let want = r.reply_prefix();
        for _ in 0..3 {
            self.link.send(&proto::encode(r))?;
            while let Some(rep) = self.link.recv(self.timeout)? {
                match proto::decode(&rep) {
                    Ok(p) if p.starts_with(&want) => return Ok(p),
                    _ => {}
                }
            }
        }
        Err(Error::NoReply(r))
    }

    /// Modello, blocco, preset e configurazione attiva.
    pub fn state(&mut self) -> Result<State, Error> {
        self.ask(Read::Hello)?;
        let fw = self.ask(Read::Firmware)?;
        let firmware = String::from_utf8_lossy(&fw[1..]).trim().to_string();
        if !firmware.starts_with("4x4MINI") {
            return Err(Error::Unknown(t!(
                "«{firmware}» (ACT conosce il t.racks DSP 4x4 Mini e Mini Pro)",
                "«{firmware}» (ACT knows the t.racks DSP 4x4 Mini and Mini Pro)"
            )));
        }
        let info = self.ask(Read::Info)?;
        if info.get(6).copied().unwrap_or(0) != 0 {
            return Err(Error::Locked);
        }
        let active_preset = *self
            .ask(Read::ActivePreset)?
            .get(1)
            .ok_or(Error::Bad(tr!("preset attivo", "active preset").into()))?;
        let mut preset_names = Vec::new();
        for i in 0..30 {
            let p = self.ask(Read::PresetName(i))?;
            preset_names.push(String::from_utf8_lossy(&p[2..]).trim_end().to_string());
        }
        let (config, image) = self.config()?;
        Ok(State {
            firmware,
            active_preset,
            preset_names,
            config,
            image,
        })
    }

    /// Manda una scrittura e aspetta la conferma (`01`; al nome del preset il DSP risponde con
    /// `01 01` (Mini Pro) o `01 02` (Mini) e l'eco del nome, che si controlla). Senza ripetere: una scrittura non confermata si
    /// controlla rileggendo la configurazione.
    pub fn write(&mut self, w: &Write) -> Result<(), Error> {
        let report = w.encode().map_err(Error::Bad)?;
        // il salvataggio di un preset scrive nella flash: il DSP conferma dopo ~2 s
        let wait = if matches!(w, Write::StorePreset(_)) {
            Duration::from_secs(5)
        } else {
            self.timeout
        };
        self.link.send(&report)?;
        let t0 = std::time::Instant::now();
        while t0.elapsed() < wait {
            match self.link.recv(wait.saturating_sub(t0.elapsed()))? {
                Some(rep) => {
                    if let Ok(p) = proto::decode(&rep) {
                        match w {
                            // 4x4 Mini: `01 02` + nome (miniDSP-Linux); Mini Pro: `01 01` + nome (letto sul DSP)
                            Write::PresetName(n) if p.len() == 16 && p[0] == 0x01 => {
                                let echo = String::from_utf8_lossy(&p[2..]).trim_end().to_string();
                                if echo != n.trim_end() {
                                    return Err(Error::Mismatch(t!(
                                        "nome «{echo}» invece di «{n}»",
                                        "name «{echo}» instead of «{n}»"
                                    )));
                                }
                                return Ok(());
                            }
                            Write::PresetName(_) => {}
                            _ if p == [0x01] => return Ok(()),
                            _ => {}
                        }
                    }
                }
                None => break,
            }
        }
        Err(Error::NoAck(w.clone()))
    }

    /// Porta un'uscita alle regolazioni `want`: una scrittura per parametro cambiato, poi rilegge la
    /// configurazione e controlla l'uscita e quelle collegate (il DSP le aggiorna da solo).
    ///
    /// Rifiuta: un'uscita che ne segue un'altra (si scrive sulla prima del gruppo) e, se l'uscita
    /// riceve segnale, un guadagno più alto di quello attuale senza `allow_louder`.
    pub fn set_output(&mut self, out: usize, want: &OutSettings, allow_louder: bool) -> Result<Config, Error> {
        let (cfg, _) = self.config()?;
        let o = cfg.outputs.get(out).ok_or(Error::Bad(t!(
            "uscita {} inesistente",
            "output {} does not exist",
            out + 1
        )))?;
        if let Some(m) = o.linked_to {
            return Err(Error::Refused(t!(
                "l'uscita {} segue la {}: si regola la {}",
                "output {} follows {}: set {}",
                out + 1,
                m + 1,
                m + 1
            )));
        }
        let cur = o.settings();
        if o.sources != 0 && want.gain_raw > cur.gain_raw && !allow_louder {
            return Err(Error::Refused(t!(
                "l'uscita {} suona: il guadagno salirebbe da {:+.1} a {:+.1} dB (serve la conferma)",
                "output {} is playing: the gain would rise from {:+.1} to {:+.1} dB (confirmation needed)",
                out + 1,
                proto::gain_db(cur.gain_raw),
                proto::gain_db(want.gain_raw)
            )));
        }
        let n = out as u8;
        let mut todo = Vec::new();
        // prima ciò che abbassa o non cambia il livello, il guadagno per ultimo se sale
        if want.gain_raw < cur.gain_raw {
            todo.push(Write::Gain {
                out: n,
                raw: want.gain_raw,
            });
        }
        if want.invert != cur.invert {
            todo.push(Write::Invert {
                out: n,
                on: want.invert,
            });
        }
        if want.delay_samples != cur.delay_samples {
            todo.push(Write::Delay {
                out: n,
                samples: want.delay_samples,
            });
        }
        if want.hpf != cur.hpf {
            todo.push(Write::HighPass {
                out: n,
                freq_raw: want.hpf.freq_raw,
                slope: want.hpf.slope.raw(),
            });
        }
        if want.lpf != cur.lpf {
            todo.push(Write::LowPass {
                out: n,
                freq_raw: want.lpf.freq_raw,
                slope: want.lpf.slope.raw(),
            });
        }
        if want.gain_raw > cur.gain_raw {
            todo.push(Write::Gain {
                out: n,
                raw: want.gain_raw,
            });
        }
        for w in &todo {
            self.write(w)?;
        }
        let (after, _) = self.config()?;
        let o2 = &after.outputs[out];
        for k in std::iter::once(out).chain(o2.followers(out)) {
            let got = after.outputs[k].settings();
            if !same(&got, want) {
                return Err(Error::Mismatch(t!(
                    "uscita {}: chiesto {want:?}, il DSP ha {got:?}",
                    "output {}: asked for {want:?}, the DSP has {got:?}",
                    k + 1
                )));
            }
        }
        Ok(after)
    }

    /// Salva la configurazione attiva nel preset utente `slot` (1..30) con il nome `name`, come il
    /// programma del produttore (nome, salvataggio, attivazione), e controlla il nome salvato.
    /// Rifiuta un preset già usato se non `overwrite`. Il nome della configurazione attiva diventa
    /// `name` e il preset attivo diventa `slot`.
    pub fn store_preset(&mut self, slot: u8, name: &str, overwrite: bool) -> Result<(), Error> {
        if !(1..=30).contains(&slot) {
            return Err(Error::Refused(t!(
                "preset {slot}: solo U01..U30",
                "preset {slot}: only U01..U30"
            )));
        }
        let old = self.ask(Read::PresetName(slot - 1))?;
        let old = String::from_utf8_lossy(&old[2..]).trim_end().to_string();
        if old != "Default Preset" && !overwrite {
            return Err(Error::Refused(t!(
                "U{slot:02} contiene già «{old}»",
                "U{slot:02} already contains «{old}»"
            )));
        }
        self.write(&Write::PresetName(name.into()))?;
        self.write(&Write::StorePreset(slot))?;
        self.write(&Write::Activate)?;
        let got = self.ask(Read::PresetName(slot - 1))?;
        let got = String::from_utf8_lossy(&got[2..]).trim_end().to_string();
        if got != name.trim_end() {
            return Err(Error::Mismatch(t!(
                "U{slot:02} si chiama «{got}» invece di «{name}»",
                "U{slot:02} is called «{got}» instead of «{name}»"
            )));
        }
        Ok(())
    }

    /// Solo la configurazione attiva (per controllare una scrittura).
    pub fn config(&mut self) -> Result<(Config, Vec<u8>), Error> {
        let mut image = Vec::with_capacity(IMAGE_LEN);
        for pg in 0..9 {
            let p = self.ask(Read::ConfigPage(pg))?;
            if p.len() < 52 {
                return Err(Error::Bad(t!(
                    "pagina {pg} di {} byte",
                    "page {pg} of {} bytes",
                    p.len()
                )));
            }
            image.extend_from_slice(&p[2..52]);
        }
        Ok((Config::parse(&image).map_err(Error::Bad)?, image))
    }

    pub fn levels(&mut self) -> Result<Levels, Error> {
        Levels::parse(&self.ask(Read::Levels)?).map_err(Error::Bad)
    }
}

fn same(a: &OutSettings, b: &OutSettings) -> bool {
    // con un filtro escluso la frequenza non conta
    let xo = |x: &crate::config::Xover, y: &crate::config::Xover| {
        x.slope == y.slope && (x.slope == crate::config::Slope::Bypass || x.freq_raw == y.freq_raw)
    };
    a.delay_samples == b.delay_samples
        && a.gain_raw == b.gain_raw
        && a.invert == b.invert
        && xo(&a.hpf, &b.hpf)
        && xo(&a.lpf, &b.lpf)
}

#[cfg(test)]
pub(crate) mod fake {
    //! DSP finto che risponde da un'immagine di esempio (formato letto su un DSP vero).
    use super::*;
    use std::collections::VecDeque;

    pub struct FakeDsp {
        pub image: Vec<u8>,
        pub names: Vec<String>,
        pub firmware: String,
        pub locked: bool,
        pub active: u8,
        /// Scritture che il DSP finto «dimentica» (per provare i controlli).
        pub ignore: Vec<u8>,
        pub sent: Vec<Vec<u8>>,
        queue: VecDeque<Vec<u8>>,
    }

    fn frame(p: &[u8]) -> Vec<u8> {
        let mut f = vec![0x10, 0x02, 0x01, 0x00, p.len() as u8];
        f.extend_from_slice(p);
        f.extend_from_slice(&[0x10, 0x03, proto::checksum(p)]);
        f.resize(REPORT, 0);
        f
    }

    impl FakeDsp {
        pub fn new(image: Vec<u8>, names: Vec<String>, firmware: &str) -> Self {
            FakeDsp {
                image,
                names,
                firmware: firmware.into(),
                locked: false,
                active: 1,
                ignore: vec![],
                sent: vec![],
                queue: VecDeque::new(),
            }
        }
    }

    impl Link for FakeDsp {
        fn send(&mut self, r: &[u8; REPORT]) -> io::Result<()> {
            let p = proto::decode(&{
                // la trama in uscita ha SRC/DST 00 01: la si rilegge come risposta per riusare decode
                let mut x = r.to_vec();
                x[2] = 1;
                x[3] = 0;
                x
            })
            .map_err(io::Error::other)?;
            self.sent.push(p.clone());
            // prima un residuo di una risposta vecchia, poi la risposta vera
            self.queue.push_back(frame(&[0x01]));
            let rep = match p[0] {
                0x10 => vec![0x10, 0x1f],
                0x13 => [&[0x13u8][..], self.firmware.as_bytes()].concat(),
                0x2c => vec![0x2c, 0, 0x27, 0x0f, 0, 0, self.locked as u8, 0],
                0x14 => vec![0x14, self.active],
                op @ (0x31 | 0x32 | 0x34 | 0x36 | 0x38) => {
                    // scrive nell'uscita e in quelle che la seguono, come il firmware
                    let out = (p[1] - 4) as usize;
                    let at = |k: usize| 112 + 74 * k;
                    let mask = self.image[at(out) + 72];
                    if !self.ignore.contains(&op) {
                        for k in (0..4).filter(|&k| k == out || (mask >> k & 1 == 1)) {
                            let b = at(k);
                            match op {
                                0x31 => {
                                    self.image[b + 12..b + 14].copy_from_slice(&p[2..4]);
                                    self.image[b + 15] = p[4];
                                }
                                0x32 => {
                                    self.image[b + 10..b + 12].copy_from_slice(&p[2..4]);
                                    self.image[b + 14] = p[4];
                                }
                                0x34 => self.image[b + 66..b + 68].copy_from_slice(&p[2..4]),
                                0x36 => self.image[b + 68] = p[2],
                                _ => self.image[b + 70..b + 72].copy_from_slice(&p[2..4]),
                            }
                        }
                    }
                    vec![0x01]
                }
                0x26 => {
                    // eco del nome, come il DSP vero
                    self.image[2..16].copy_from_slice(&p[1..15]);
                    [vec![0x01, 0x01], p[1..15].to_vec()].concat()
                }
                0x21 => {
                    assert!(p[1] >= 1, "salvataggio sul preset di fabbrica");
                    self.names[p[1] as usize - 1] = String::from_utf8_lossy(&self.image[2..16]).trim_end().into();
                    self.active = p[1];
                    vec![0x01]
                }
                0x12 => vec![0x01],
                0x29 => {
                    let mut n = format!("{:<14}", self.names[p[1] as usize]).into_bytes();
                    n.truncate(14);
                    [vec![0x29, p[1]], n].concat()
                }
                0x27 => [vec![0x24, p[1]], self.image[50 * p[1] as usize..][..50].to_vec()].concat(),
                0x40 => {
                    let mut l = vec![0x40];
                    for k in 0..8u32 {
                        let v = 1000 * (k + 1);
                        l.extend_from_slice(&[(v >> 8) as u8, (v >> 16) as u8, v as u8]);
                    }
                    l.extend_from_slice(&[0x02, 0, 0]);
                    l
                }
                _ => return Err(io::Error::other("richiesta non prevista")),
            };
            self.queue.push_back(frame(&rep));
            Ok(())
        }

        fn recv(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
            Ok(self.queue.pop_front())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::FakeDsp;
    use super::*;
    use crate::config::{PeqType, Slope, Xover};

    pub(crate) fn fixture() -> (Vec<u8>, Vec<String>) {
        let v: serde_json::Value = serde_json::from_str(include_str!("../tests/data/4x4minipro.json")).unwrap();
        let st = State::from_json(&v).unwrap();
        (st.image, st.preset_names)
    }

    #[test]
    fn legge_configurazione_e_livelli() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img.clone(), names, "4x4MINIPRO V010"));
        let st = d.state().unwrap();
        assert_eq!(st.image, img);
        assert_eq!(st.active_name(), "U01 Preset uno");
        assert_eq!(
            st.used_presets(),
            ["U01 Preset uno", "U02 Preset due", "U03 Preset tre"]
        );
        let c = &st.config;
        assert_eq!(c.name, "ACT prova");
        assert!(c.inputs.iter().all(|i| i.gain_db() == 0.0 && !i.invert));
        let o = &c.outputs[0];
        assert_eq!(o.name, "Out1");
        assert_eq!(o.sources_text(), "C+D");
        assert_eq!((o.hpf.slope, o.lpf.slope), (Slope::Bw18, Slope::Bw24));
        assert!((o.hpf.hz() - 19.7).abs() < 0.05 && (o.lpf.hz() - 78.8).abs() < 0.2);
        assert_eq!((o.gain_db(), o.invert, o.delay_samples), (0.0, false, 48));
        assert!(!o.compressor_on());
        let b = o.peq[0];
        assert_eq!(b.kind, Some(PeqType::Peak));
        assert!((b.hz() - 39.4).abs() < 0.2 && b.gain_db() == 3.0 && (b.q() - 1.27).abs() < 0.01);
        assert!(b.effective() && o.peq[1..].iter().all(|b| b.bypassed));
        assert_eq!(c.outputs[2].sources_text(), "nessuno");
        // uscite collegate a coppie (1=2, 3=4): la seconda segue la prima, anche nelle esclusioni
        assert_eq!((o.link_mask, o.linked_to), (0x03, None));
        assert_eq!((c.outputs[1].link_mask, c.outputs[1].linked_to), (0, Some(0)));
        assert_eq!(c.outputs[3].linked_to, Some(2));
        assert!(c.outputs[1].peq[0].effective() && c.outputs[1].peq[1..].iter().all(|b| b.bypassed));
        // solo richieste di lettura, nell'ordine del programma del produttore
        let codes: Vec<u8> = d.link.sent.iter().map(|p| p[0]).collect();
        assert_eq!(&codes[..5], [0x10, 0x13, 0x2c, 0x14, 0x29]);
        assert!(codes.iter().all(|c| [0x10, 0x13, 0x2c, 0x14, 0x29, 0x27].contains(c)));
        let l = d.levels().unwrap();
        assert_eq!((l.inputs[0], l.outputs[3], l.limiting), (1000, 8000, 2));
    }

    #[test]
    fn rifiuta_bloccato_e_sconosciuto() {
        let (img, names) = fixture();
        let mut f = FakeDsp::new(img.clone(), names.clone(), "4x4MINIPRO V010");
        f.locked = true;
        assert!(matches!(Device::new(f).state(), Err(Error::Locked)));
        let f = FakeDsp::new(img, names, "DSP408 V100");
        assert!(matches!(Device::new(f).state(), Err(Error::Unknown(_))));
    }

    #[test]
    fn scrive_controlla_e_rifiuta() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img, names, "4x4MINIPRO V010"));
        let (c, _) = d.config().unwrap();
        // uscita 3 (muta, collegata alla 4): ritardo con un byte 0x10, taglio, polarità, guadagno su
        let mut w = c.outputs[2].settings();
        w.delay_samples = 0x0110;
        w.lpf = Xover {
            freq_raw: 31,
            slope: Slope::Lr24,
        };
        w.invert = true;
        w.gain_raw = 300;
        let after = d.set_output(2, &w, false).unwrap();
        assert_eq!(after.outputs[3].settings(), w, "la 4 segue la 3");
        // uscita 4: segue la 3, si rifiuta
        assert!(matches!(d.set_output(3, &w, false), Err(Error::Refused(_))));
        // uscita 1 suona: guadagno più alto solo con la conferma
        let mut s1 = c.outputs[0].settings();
        s1.gain_raw += 10;
        assert!(matches!(d.set_output(0, &s1, false), Err(Error::Refused(_))));
        assert!(d.set_output(0, &s1, true).is_ok());
        // un valore che il DSP non prende viene scoperto
        d.link.ignore = vec![0x38];
        s1.delay_samples = 50;
        assert!(matches!(d.set_output(0, &s1, false), Err(Error::Mismatch(_))));
        // preset: U01 è occupato, U00 non esiste per ACT, U04 libero
        assert!(matches!(d.store_preset(1, "ACT backup", false), Err(Error::Refused(_))));
        assert!(matches!(d.store_preset(0, "ACT backup", true), Err(Error::Refused(_))));
        d.store_preset(4, "ACT backup", false).unwrap();
        let st = d.state().unwrap();
        assert_eq!(st.active_name(), "U04 ACT backup");
        assert_eq!(st.config.name, "ACT backup");
        assert!(!d.link.sent.iter().any(|p| p[0] == 0x2f || p == &[0x21, 0]));
    }

    #[test]
    fn json_andata_e_ritorno() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img, names, "4x4MINIPRO V010"));
        let st = d.state().unwrap();
        let back = State::from_json(&st.to_json()).unwrap();
        assert_eq!(back.image, st.image);
        assert_eq!(back.config, st.config);
        assert_eq!(back.preset_names, st.preset_names);
    }
}
