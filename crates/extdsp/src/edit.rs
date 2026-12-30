//! Modifica della configurazione: quali scritture portano il DSP da uno stato a un altro.

use crate::config::{Config, Input, Output, Slope, Xover};
use crate::proto::{OUT, Write};

/// Aumento massimo di guadagno per ogni scrittura (raw: 1 dB sopra −20 dB).
const GAIN_STEP: u16 = 10;

impl Config {
    /// Maschere di collegamento di ingressi (`outs` falso) o uscite.
    fn masks(&self, outs: bool) -> [u8; 4] {
        std::array::from_fn(|k| {
            if outs {
                self.outputs[k].link_mask
            } else {
                self.inputs[k].link_mask
            }
        })
    }

    /// Canali del gruppo di `ch` (numerazione comune), lui compreso: maschera dentro il suo lato.
    pub fn group(&self, ch: usize) -> u8 {
        let (outs, k) = (ch >= OUT as usize, ch % 4);
        let to = if outs {
            self.outputs[k].linked_to
        } else {
            self.inputs[k].linked_to
        };
        self.masks(outs)[to.unwrap_or(k)] | 1 << k
    }

    /// Canale che `ch` segue, nella numerazione comune.
    pub fn follows(&self, ch: usize) -> Option<usize> {
        if ch >= OUT as usize {
            self.outputs[ch % 4].linked_to.map(|m| m + OUT as usize)
        } else {
            self.inputs[ch].linked_to
        }
    }

    /// Collega `other` (e chi è già con lui) a `ch`, o lo stacca. Collegando, tutto il gruppo prende le
    /// regolazioni di `ch`; staccando, ognuno tiene quelle che ha. I due canali sono dello stesso lato.
    pub fn link(&mut self, ch: usize, other: usize, on: bool) {
        let outs = ch >= OUT as usize;
        if ch == other || outs != (other >= OUT as usize) {
            return;
        }
        let (k, j) = (ch % 4, other % 4);
        let mut groups: [u8; 4] = std::array::from_fn(|i| self.group(i + if outs { 4 } else { 0 }));
        if on {
            let all = groups[k] | groups[j];
            (0..4).filter(|i| all >> i & 1 == 1).for_each(|i| groups[i] = all);
        } else {
            let rest = groups[k] & !(1 << j);
            (0..4).filter(|i| rest >> i & 1 == 1).for_each(|i| groups[i] = rest);
            groups[j] = 1 << j;
        }
        for (i, g) in groups.into_iter().enumerate() {
            let first = g.trailing_zeros() as usize;
            let mask = if first == i { g } else { 0 };
            let to = (first != i).then_some(first);
            if outs {
                (self.outputs[i].link_mask, self.outputs[i].linked_to) = (mask, to);
            } else {
                (self.inputs[i].link_mask, self.inputs[i].linked_to) = (mask, to);
            }
        }
        if on {
            // le regolazioni di `ch` passano al primo del gruppo, e da lui a tutti
            let first = groups[k].trailing_zeros() as usize;
            if outs {
                let from = self.outputs[k].clone();
                copy_out(&from, &mut self.outputs[first]);
            } else {
                let from = self.inputs[k].clone();
                copy_in(&from, &mut self.inputs[first]);
            }
            self.sync_links();
        }
    }

    /// Porta sui canali collegati le regolazioni del primo del gruppo, come fa il DSP.
    pub fn sync_links(&mut self) {
        for k in 0..4 {
            if let Some(m) = self.outputs[k].linked_to {
                let from = self.outputs[m].clone();
                copy_out(&from, &mut self.outputs[k]);
            }
            if let Some(m) = self.inputs[k].linked_to {
                let from = self.inputs[m].clone();
                copy_in(&from, &mut self.inputs[k]);
            }
        }
    }

    /// Prende i muti da `other` (qualche firmware non li riporta).
    pub fn keep_mutes(&mut self, other: &Config) {
        for k in 0..4 {
            self.inputs[k].muted = other.inputs[k].muted;
            self.outputs[k].muted = other.outputs[k].muted;
        }
    }
}

/// Tutto tranne nome, ingressi sommati (ogni uscita ha i suoi) e collegamento.
fn copy_out(from: &Output, to: &mut Output) {
    *to = Output {
        name: std::mem::take(&mut to.name),
        sources: to.sources,
        link_mask: to.link_mask,
        linked_to: to.linked_to,
        ..from.clone()
    };
}

fn copy_in(from: &Input, to: &mut Input) {
    *to = Input {
        name: std::mem::take(&mut to.name),
        link_mask: to.link_mask,
        linked_to: to.linked_to,
        ..from.clone()
    };
}

/// Scritture che portano i collegamenti da `cur` a `want` (vuoto se sono uguali), nell'ordine del
/// programma del produttore: preparazione, maschere, attivazione.
pub fn plan_links(cur: &Config, want: &Config) -> Vec<Write> {
    let (mut prep, mut masks) = (Vec::new(), Vec::new());
    for outs in [false, true] {
        let base = if outs { OUT } else { 0 };
        let (a, b) = (cur.masks(outs), want.masks(outs));
        for k in 0..4 {
            if a[k] == b[k] {
                continue;
            }
            let ch = base + k as u8;
            let first = want.follows(ch as usize);
            if let Some(m) = first.filter(|_| cur.follows(ch as usize) != first) {
                prep.push(Write::PrepareLink {
                    master: m as u8,
                    slave: ch,
                });
            }
            masks.push(Write::Link { ch, mask: b[k] });
        }
    }
    if masks.is_empty() {
        return masks;
    }
    prep.append(&mut masks);
    prep.push(Write::Activate);
    prep
}

fn same_xover(a: &Xover, b: &Xover) -> bool {
    // con un filtro escluso la frequenza non conta
    a.slope == b.slope && (a.slope == Slope::Bypass || a.freq_raw == b.freq_raw)
}

/// Scritture che portano i valori da `cur` a `want`, in un ordine che non fa salti di volume: prima ciò
/// che abbassa (muti, guadagni in giù), poi il resto, infine i guadagni in su a passi e i muti tolti.
/// I canali che ne seguono un altro si scrivono solo con `followers` (di norma li aggiorna il DSP).
/// Muti, nomi e ingressi sommati si mandano sempre a ogni canale.
pub fn plan(cur: &Config, want: &Config, followers: bool) -> Vec<Write> {
    let (mut down, mut mid, mut up, mut unmute) = (vec![], vec![], vec![], vec![]);
    let mut level = |ch: u8, a: (u16, bool), b: (u16, bool), skip: bool| {
        if b.1 && !a.1 {
            down.push(Write::Mute { ch, on: true });
        } else if a.1 && !b.1 {
            unmute.push(Write::Mute { ch, on: false });
        }
        if skip {
            return;
        }
        if b.0 < a.0 {
            down.push(Write::Gain { ch, raw: b.0 });
        }
        let mut raw = a.0;
        while raw < b.0 {
            raw = (raw + GAIN_STEP).min(b.0);
            up.push(Write::Gain { ch, raw });
        }
    };
    for (k, (a, b)) in cur.inputs.iter().zip(&want.inputs).enumerate() {
        let ch = k as u8;
        let skip = b.linked_to.is_some() && !followers;
        level(ch, (a.gain_raw, a.muted), (b.gain_raw, b.muted), skip);
        if a.name != b.name {
            mid.push(Write::ChannelName {
                ch,
                name: b.name.clone(),
            });
        }
        if skip {
            continue;
        }
        if a.invert != b.invert {
            mid.push(Write::Invert { ch, on: b.invert });
        }
        if a.gate != b.gate {
            mid.push(Write::Gate {
                input: ch,
                gate: b.gate,
            });
        }
    }
    for (k, (a, b)) in cur.outputs.iter().zip(&want.outputs).enumerate() {
        let (out, ch) = (k as u8, OUT + k as u8);
        let skip = b.linked_to.is_some() && !followers;
        level(ch, (a.gain_raw, a.muted), (b.gain_raw, b.muted), skip);
        if a.name != b.name {
            mid.push(Write::ChannelName {
                ch,
                name: b.name.clone(),
            });
        }
        if a.sources != b.sources {
            mid.push(Write::Route {
                out,
                sources: b.sources,
            });
        }
        if skip {
            continue;
        }
        if a.invert != b.invert {
            mid.push(Write::Invert { ch, on: b.invert });
        }
        if a.delay_samples != b.delay_samples {
            mid.push(Write::Delay {
                out,
                samples: b.delay_samples,
            });
        }
        if !same_xover(&a.hpf, &b.hpf) {
            mid.push(Write::HighPass {
                out,
                freq_raw: b.hpf.freq_raw,
                slope: b.hpf.slope.raw(),
            });
        }
        if !same_xover(&a.lpf, &b.lpf) {
            mid.push(Write::LowPass {
                out,
                freq_raw: b.lpf.freq_raw,
                slope: b.lpf.slope.raw(),
            });
        }
        for (j, (x, y)) in a.peq.iter().zip(&b.peq).enumerate() {
            // un tipo di banda sconosciuto non si tocca
            if let Some(kind) = y.kind.filter(|_| x != y) {
                mid.push(Write::Peq {
                    out,
                    band: j as u8,
                    gain_raw: y.gain_raw,
                    freq_raw: y.freq_raw,
                    q_raw: y.q_raw,
                    kind: kind.raw(),
                    bypass: y.bypassed,
                });
            }
        }
        if a.comp != b.comp {
            mid.push(Write::Comp { out, comp: b.comp });
        }
    }
    [down, mid, up, unmute].concat()
}
