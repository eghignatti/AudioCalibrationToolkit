//! Dialogo con il DSP: richiesta → risposta, lettura dello stato e dei livelli.

use act_core::{t, tr};
use std::fmt;
use std::io;
use std::time::Duration;

use crate::config::{Config, IMAGE_LEN, OutSettings, is_pro};
use crate::edit::{plan, plan_links};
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
        let firmware = v["firmware"].as_str().unwrap_or("");
        Ok(State {
            firmware: firmware.into(),
            active_preset: v["preset_attivo"].as_u64().unwrap_or(0) as u8,
            preset_names: v["nomi_preset"]
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_default(),
            config: Config::parse(&image, is_pro(firmware))?,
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

impl Link for Box<dyn Link> {
    fn send(&mut self, report: &[u8; REPORT]) -> io::Result<()> {
        (**self).send(report)
    }
    fn recv(&mut self, timeout: Duration) -> io::Result<Option<Vec<u8>>> {
        (**self).recv(timeout)
    }
}

/// DSP aperto.
pub struct Device<L: Link> {
    link: L,
    /// Attesa massima per una risposta.
    pub timeout: Duration,
    /// Letto dal firmware all'inizio: è un Mini Pro.
    pro: Option<bool>,
}

impl<L: Link> Device<L> {
    pub fn new(link: L) -> Self {
        Device {
            link,
            timeout: Duration::from_millis(500),
            pro: None,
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

    /// Saluto e modello. Va fatto per primo: senza saluto il DSP non risponde alle altre richieste.
    fn hello(&mut self) -> Result<String, Error> {
        self.ask(Read::Hello)?;
        let fw = self.ask(Read::Firmware)?;
        let firmware = String::from_utf8_lossy(&fw[1..]).trim().to_string();
        if !firmware.starts_with("4x4MINI") {
            return Err(Error::Unknown(t!(
                "«{firmware}» (ACT conosce il t.racks DSP 4x4 Mini e Mini Pro)",
                "«{firmware}» (ACT knows the t.racks DSP 4x4 Mini and Mini Pro)"
            )));
        }
        self.pro = Some(is_pro(&firmware));
        Ok(firmware)
    }

    /// Modello, blocco, preset e configurazione attiva.
    pub fn state(&mut self) -> Result<State, Error> {
        let firmware = self.hello()?;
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
        // salvare o caricare un preset tiene occupato il DSP: conferma dopo ~2 s
        let wait = if matches!(w, Write::StorePreset(_) | Write::LoadPreset(_)) {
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

    /// Porta un'uscita alle regolazioni `want` e controlla rileggendo, anche le uscite collegate.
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
        // anche un'uscita collegata, che ha i suoi ingressi, cambia volume
        let group = cfg.group(out + proto::OUT as usize);
        let playing = (0..4).any(|k| group >> k & 1 == 1 && cfg.outputs[k].sources != 0);
        if playing && want.gain_raw > o.gain_raw && !allow_louder {
            return Err(Error::Refused(t!(
                "l'uscita {} suona: il guadagno salirebbe da {:+.1} a {:+.1} dB (serve la conferma)",
                "output {} is playing: the gain would rise from {:+.1} to {:+.1} dB (confirmation needed)",
                out + 1,
                proto::gain_db(o.gain_raw),
                proto::gain_db(want.gain_raw)
            )));
        }
        let mut new = cfg.clone();
        let o = &mut new.outputs[out];
        o.delay_samples = want.delay_samples;
        o.gain_raw = want.gain_raw;
        o.hpf = want.hpf;
        o.lpf = want.lpf;
        o.invert = want.invert;
        new.sync_links();
        self.apply(&cfg, &new)?;
        self.verify(&new)
    }

    /// Porta il DSP da `cur` a `want`, scrivendo solo ciò che cambia: prima i collegamenti, poi i valori
    /// ([`plan`]). Non rilegge: dopo l'ultima modifica si chiama [`Device::verify`].
    pub fn apply(&mut self, cur: &Config, want: &Config) -> Result<(), Error> {
        let links = plan_links(cur, want);
        if links.is_empty() {
            return self.write_all(&plan(cur, want, false));
        }
        self.write_all(&links)?;
        // chi entra in un gruppo ha preso le regolazioni del primo: si riparte da ciò che c'è
        let (now, _) = self.config()?;
        if !plan_links(&now, want).is_empty() {
            return Err(Error::Mismatch(tr!("collegamenti", "links").into()));
        }
        self.write_all(&plan(&now, want, false))
    }

    /// Rilegge la configurazione e la confronta con `want`, comprese le uscite che seguono un'altra;
    /// ciò che manca si scrive ancora una volta. Restituisce la configurazione del DSP, con i muti di
    /// `want` (il DSP può non riportarli).
    pub fn verify(&mut self, want: &Config) -> Result<Config, Error> {
        let mut missing = Vec::new();
        for again in [true, false] {
            let (mut got, _) = self.config()?;
            got.keep_mutes(want);
            missing = plan_links(&got, want);
            missing.extend(plan(&got, want, true));
            if missing.is_empty() {
                return Ok(got);
            }
            if again {
                self.write_all(&missing)?;
            }
        }
        let list: Vec<String> = missing.iter().map(|w| format!("{w:?}")).collect();
        Err(Error::Mismatch(list.join(", ")))
    }

    fn write_all(&mut self, list: &[Write]) -> Result<(), Error> {
        for w in list {
            self.write(w)?;
            if matches!(w, Write::Gain { .. }) {
                // un aumento è diviso in passi: il volume sale in una frazione di secondo, non di colpo
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(())
    }

    /// Carica il preset utente `slot` (1..30, non vuoto): sostituisce la configurazione attiva.
    pub fn load_preset(&mut self, slot: u8) -> Result<(), Error> {
        if !(1..=30).contains(&slot) {
            return Err(Error::Refused(t!(
                "preset {slot}: solo U01..U30",
                "preset {slot}: only U01..U30"
            )));
        }
        let name = self.ask(Read::PresetName(slot - 1))?;
        if String::from_utf8_lossy(&name[2..]).trim_end() == "Default Preset" {
            return Err(Error::Refused(t!("U{slot:02} è vuoto", "U{slot:02} is empty")));
        }
        // come il programma del produttore: carica, rilegge, attiva
        self.write(&Write::LoadPreset(slot))?;
        self.config()?;
        self.write(&Write::Activate)?;
        std::thread::sleep(Duration::from_millis(100));
        match self.ask(Read::ActivePreset)?.get(1) {
            Some(&n) if n == slot => Ok(()),
            n => Err(Error::Mismatch(t!(
                "preset attivo {n:?} invece di {slot}",
                "active preset {n:?} instead of {slot}"
            ))),
        }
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
        if self.pro.is_none() {
            self.hello()?;
        }
        let pro = self.pro == Some(true);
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
        Ok((Config::parse(&image, pro).map_err(Error::Bad)?, image))
    }

    pub fn levels(&mut self) -> Result<Levels, Error> {
        Levels::parse(&self.ask(Read::Levels)?).map_err(Error::Bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PeqType, Slope, Xover};
    use crate::finto::FakeDsp;
    use crate::proto::OUT;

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
    fn modifica_tutto_e_torna_indietro() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img.clone(), names, "4x4MINIPRO V010"));
        let (start, _) = d.config().unwrap();
        let mut w = start.clone();
        // 3 da sola con regolazioni sue, 1+2 restano insieme, A+B collegati
        w.link(OUT as usize + 2, OUT as usize + 3, false);
        w.link(0, 1, true);
        w.inputs[0].gain_raw = 200;
        w.inputs[0].gate.threshold_raw = 60;
        w.inputs[2].name = "Sub".into();
        let o = &mut w.outputs[0];
        o.peq[2] = crate::config::Band {
            gain_raw: 90,
            freq_raw: 60,
            q_raw: 40,
            kind: Some(PeqType::LowShelf),
            bypassed: false,
        };
        o.comp.ratio = 15;
        o.comp.threshold_raw = 170;
        o.sources = 1;
        o.muted = true;
        w.outputs[2].gain_raw = 150;
        w.outputs[2].sources = 8;
        w.sync_links();
        d.apply(&start, &w).unwrap();
        assert_eq!(d.verify(&w).unwrap(), w);
        assert_eq!(w.outputs[1].peq[2], w.outputs[0].peq[2], "la 2 segue la 1");
        assert_eq!(w.inputs[1].gain_raw, 200, "B segue A");
        assert_eq!((w.outputs[3].linked_to, w.outputs[3].gain_raw), (None, 280));
        assert_eq!(
            w.outputs[1].sources, start.outputs[1].sources,
            "gli ingressi restano suoi"
        );
        // si torna com'era, byte per byte
        d.apply(&w, &start).unwrap();
        d.verify(&start).unwrap();
        assert_eq!(d.config().unwrap().1, img);
        // niente di diverso: non si scrive niente
        let n = d.link.sent.len();
        d.apply(&start, &start.clone()).unwrap();
        assert_eq!(d.link.sent.len(), n);
        assert!(
            !d.link
                .sent
                .iter()
                .any(|p| [0x2f, 0x23, 0x25, 0x04, 0x39].contains(&p[0]))
        );
    }

    #[test]
    fn aumenti_a_passi_e_collegate_ostinate() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img, names, "4x4MINIPRO V010"));
        let (start, _) = d.config().unwrap();
        let mut w = start.clone();
        w.outputs[0].gain_raw = 315;
        w.outputs[0].muted = true;
        w.sync_links();
        let n = d.link.sent.len();
        d.apply(&start, &w).unwrap();
        let g: Vec<u16> = d.link.sent[n..]
            .iter()
            .filter(|p| p[0] == 0x34)
            .map(|p| p[2] as u16 | (p[3] as u16) << 8)
            .collect();
        assert_eq!(g, [290, 300, 310, 315], "al massimo 1 dB per volta");
        assert_eq!(d.link.sent[n][0], 0x35, "prima il muto");
        // un firmware che non porta la PEQ sulle collegate: ci pensa la verifica
        d.link.solo_primo = true;
        let mut w2 = w.clone();
        w2.outputs[0].peq[0].gain_raw = 100;
        w2.sync_links();
        d.apply(&w, &w2).unwrap();
        assert_ne!(d.config().unwrap().0.outputs[1].peq[0].gain_raw, 100);
        assert_eq!(d.verify(&w2).unwrap().outputs[1].peq[0].gain_raw, 100);
    }

    #[test]
    fn esclusioni_per_modello() {
        // Mini Pro: due byte per uscita (letto sul DSP: 126 0 126 0 127 0 127 0); Mini: uno
        let (mut img, _) = fixture();
        img[412..420].copy_from_slice(&[126, 0, 126, 0, 127, 0, 127, 0]);
        let on = |pro: bool| -> Vec<usize> {
            let c = Config::parse(&img, pro).unwrap();
            let n = |o: &crate::config::Output| o.peq.iter().filter(|b| !b.bypassed).count();
            c.outputs.iter().map(n).collect()
        };
        assert_eq!(on(true), [1, 1, 0, 0]);
        assert_eq!(on(false), [1, 7, 1, 7]);
        // il firmware si legge anche se si comincia dalla configurazione, dopo il saluto
        let mut d = Device::new(FakeDsp::new(img.clone(), vec![String::new(); 30], "4x4MINIPRO V010"));
        assert!(d.config().unwrap().0.outputs[3].peq.iter().all(|b| b.bypassed));
        assert_eq!(d.link.sent[0][0], 0x10);
    }

    #[test]
    fn carica_un_preset() {
        let (img, names) = fixture();
        let mut d = Device::new(FakeDsp::new(img, names, "4x4MINIPRO V010"));
        let (c, _) = d.config().unwrap();
        d.store_preset(4, "Prova", false).unwrap();
        let mut w = c.clone();
        w.outputs[0].delay_samples = 480;
        w.sync_links();
        d.apply(&c, &w).unwrap();
        d.load_preset(4).unwrap();
        let st = d.state().unwrap();
        assert_eq!(st.active_name(), "U04 Prova");
        assert_eq!(st.config.outputs[0].delay_samples, c.outputs[0].delay_samples);
        assert!(matches!(d.load_preset(0), Err(Error::Refused(_))));
        assert!(matches!(d.load_preset(9), Err(Error::Refused(_))), "vuoto");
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
