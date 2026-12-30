//! DSP simulato: risponde da un'immagine salvata, con le regole del firmware note. Serve alle prove e a
//! provare ACT senza il DSP (`ACT_DSP_FINTO=stato.json`, il file di `act-engine dsp --json`).

use crate::config::{bypass_at, is_pro};
use crate::device::{Link, State};
use crate::proto::{self, REPORT, gain_db};
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::time::Duration;

const IN: usize = 16;
const OUTS: usize = 112;

pub struct FakeDsp {
    pub image: Vec<u8>,
    pub names: Vec<String>,
    pub firmware: String,
    pub locked: bool,
    pub active: u8,
    /// Scritture che il DSP finto «dimentica» (per provare i controlli).
    pub ignore: Vec<u8>,
    /// Le scritture toccano solo il canale indicato, non quelli collegati.
    pub solo_primo: bool,
    pub sent: Vec<Vec<u8>>,
    stored: BTreeMap<u8, Vec<u8>>,
    queue: VecDeque<Vec<u8>>,
}

fn frame(p: &[u8]) -> Vec<u8> {
    let mut f = vec![0x10, 0x02, 0x01, 0x00, p.len() as u8];
    f.extend_from_slice(p);
    f.extend_from_slice(&[0x10, 0x03, proto::checksum(p)]);
    f.resize(REPORT, 0);
    f
}

/// Inizio del blocco di un canale e posizione della sua maschera di collegamento.
fn block(ch: usize) -> (usize, usize) {
    if ch < 4 {
        (IN + 24 * ch, IN + 24 * ch + 22)
    } else {
        (OUTS + 74 * (ch - 4), OUTS + 74 * (ch - 4) + 72)
    }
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
            solo_primo: false,
            sent: vec![],
            stored: BTreeMap::new(),
            queue: VecDeque::new(),
        }
    }

    pub fn from_state(st: State) -> Self {
        let mut f = FakeDsp::new(st.image, st.preset_names, &st.firmware);
        f.active = st.active_preset;
        f
    }

    /// Scrive `bytes` a `at` nel blocco del canale e di quelli che lo seguono.
    fn put(&mut self, ch: u8, at_in: usize, at_out: usize, bytes: &[u8]) {
        let ch = ch as usize;
        let mask = self.image[block(ch).1];
        let side = ch / 4 * 4;
        for k in side..side + 4 {
            if k == ch || (!self.solo_primo && mask >> (k - side) & 1 == 1) {
                let at = block(k).0 + if k < 4 { at_in } else { at_out };
                self.image[at..at + bytes.len()].copy_from_slice(bytes);
            }
        }
    }

    fn write(&mut self, p: &[u8]) {
        match p[0] {
            0x30 => self.put(p[1], 0, 58, &p[2..10]),
            0x31 => {
                self.put(p[1], 0, 12, &p[2..4]);
                self.put(p[1], 0, 15, &p[4..5]);
            }
            0x32 => {
                self.put(p[1], 0, 10, &p[2..4]);
                self.put(p[1], 0, 14, &p[4..5]);
            }
            0x33 => {
                self.put(p[1], 0, 16 + 6 * p[2] as usize, &p[3..9]);
                let (first, bit) = (p[1] as usize - 4, 1u8 << p[2]);
                let mask = self.image[block(p[1] as usize).1];
                for k in 0..4 {
                    if k == first || (!self.solo_primo && mask >> k & 1 == 1) {
                        let m = &mut self.image[bypass_at(k, is_pro(&self.firmware))];
                        *m = if p[9] != 0 { *m | bit } else { *m & !bit };
                    }
                }
            }
            0x34 => self.put(p[1], 18, 66, &p[2..4]),
            0x35 => {
                let (side, bit) = (p[1] as usize / 4, 1u8 << (p[1] % 4));
                let m = &mut self.image[408 + 2 * side];
                *m = if p[2] != 0 { *m | bit } else { *m & !bit };
            }
            0x36 => self.put(p[1], 20, 68, &p[2..3]),
            0x38 => self.put(p[1], 0, 70, &p[2..4]),
            // gli ingressi sommati non passano alle uscite collegate
            0x3a => {
                let at = block(p[1] as usize).0 + 8;
                self.image[at] = p[2];
            }
            0x3e => self.put(p[1], 10, 0, &p[2..10]),
            0x3b => self.image[block(p[1] as usize).1] = p[2],
            0x3d => {
                let at = block(p[1] as usize).0;
                self.image[at..at + 8].copy_from_slice(&p[2..10]);
            }
            0x2a => {
                // il secondo prende le regolazioni del primo (non nome, ingressi sommati e maschera)
                let (a, b) = (p[1] as usize, p[2] as usize);
                let ((from, end), (to, _)) = (block(a), block(b));
                let x = self.image[from + 10..end].to_vec();
                self.image[to + 10..to + 10 + x.len()].copy_from_slice(&x);
                if a >= 4 {
                    let pro = is_pro(&self.firmware);
                    self.image[bypass_at(b - 4, pro)] = self.image[bypass_at(a - 4, pro)];
                }
            }
            _ => {}
        }
    }

    fn levels(&self) -> Vec<u8> {
        let mut l = vec![0x40];
        for k in 0..8usize {
            let b = block(k).0 + if k < 4 { 18 } else { 66 };
            let g = gain_db(self.image[b] as u16 | (self.image[b + 1] as u16) << 8);
            // il muto non si vede nei livelli, come sul DSP vero
            let v = (1000.0 * (k + 1) as f64 * 10f64.powf(g / 20.0)) as u32;
            l.extend_from_slice(&[(v >> 8) as u8, (v >> 16) as u8, v as u8]);
        }
        l.extend_from_slice(&[0x02, 0, 0]);
        l
    }
}

impl Link for FakeDsp {
    fn send(&mut self, r: &[u8; REPORT]) -> io::Result<()> {
        // la trama in uscita ha SRC/DST 00 01: la si rilegge come risposta per riusare decode
        let mut x = r.to_vec();
        (x[2], x[3]) = (1, 0);
        let p = proto::decode(&x).map_err(io::Error::other)?;
        self.sent.push(p.clone());
        // prima un residuo di una risposta vecchia, poi la risposta vera
        self.queue.push_back(frame(&[0x01]));
        let rep = match p[0] {
            0x10 => vec![0x10, 0x1f],
            0x13 => [&[0x13u8][..], self.firmware.as_bytes()].concat(),
            0x2c => vec![0x2c, 0, 0x27, 0x0f, 0, 0, self.locked as u8, 0],
            0x14 => vec![0x14, self.active],
            op @ (0x2a | 0x30..=0x36 | 0x38 | 0x3a | 0x3b | 0x3d | 0x3e) => {
                if !self.ignore.contains(&op) {
                    self.write(&p);
                }
                vec![0x01]
            }
            0x26 => {
                // eco del nome, come il DSP vero
                self.image[2..16].copy_from_slice(&p[1..15]);
                [vec![0x01, 0x01], p[1..15].to_vec()].concat()
            }
            0x21 if p[1] >= 1 => {
                self.names[p[1] as usize - 1] = String::from_utf8_lossy(&self.image[2..16]).trim_end().into();
                self.stored.insert(p[1], self.image.clone());
                self.active = p[1];
                vec![0x01]
            }
            0x20 if p[1] >= 1 => {
                // un preset di cui non si conosce il contenuto: resta la configurazione attiva
                if let Some(x) = self.stored.get(&p[1]) {
                    self.image = x.clone();
                }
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
            0x40 => self.levels(),
            _ => return Err(io::Error::other("richiesta non prevista")),
        };
        self.queue.push_back(frame(&rep));
        Ok(())
    }

    fn recv(&mut self, _: Duration) -> io::Result<Option<Vec<u8>>> {
        Ok(self.queue.pop_front())
    }
}
