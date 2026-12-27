//! Canali, impianti (2.0, 2.1, 5.1, 7.1), gruppi di casse e gestione dei bassi.
//!
//! Da RoomCurve: `LAYOUTS` e `matrices` di dsp.js, `GROUPS`, `xoFor`, `subTop`, `rangeFor` di
//! calui.js; il percorso del segnale della gestione dei bassi è quello del motore di Windows
//! (`engine/Dsp.cs`): ogni cassa principale (non "grande") passa nel passa-alto LR4 del suo
//! incrocio, i suoi bassi (passa-basso LR4) si sommano, scalati di `sub_gain_db`, al canale LFE
//! passato nel suo passa-basso (`lfe_lpf`); il tutto esce dal sub.
//!
//! In più rispetto a RoomCurve, il modo in cui il sub è collegato ([`SubFeed`]):
//! un sub che prende una copia del segnale delle casse a valle di ACT (con un
//! suo DSP) non si può filtrare da ACT; si misura a parte e i valori si impostano a mano.

use crate::tr;
use std::fmt;

/// Numero di canali di un impianto completo (7.1).
pub const MAX_CH: usize = 8;

/// Canale, con l'indice usato da RoomCurve e dall'ordine dei canali WAV/PipeWire per 7.1
/// (L, R, C, LFE, Ls, Rs, Lr, Rr).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ch {
    L = 0,
    R = 1,
    C = 2,
    Lfe = 3,
    Ls = 4,
    Rs = 5,
    Lr = 6,
    Rr = 7,
}

impl Ch {
    pub const ALL: [Ch; MAX_CH] = [Ch::L, Ch::R, Ch::C, Ch::Lfe, Ch::Ls, Ch::Rs, Ch::Lr, Ch::Rr];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(k: usize) -> Option<Ch> {
        Ch::ALL.get(k).copied()
    }

    /// Sigla breve.
    pub fn label(self) -> &'static str {
        ["L", "R", "C", "LFE", "Ls", "Rs", "Lr", "Rr"][self.index()]
    }

    /// Nome per l'interfaccia.
    pub fn name(self) -> &'static str {
        [
            tr!("Frontale sinistro", "Front left"),
            tr!("Frontale destro", "Front right"),
            tr!("Centrale", "Centre"),
            "Subwoofer",
            tr!("Surround sinistro", "Surround left"),
            tr!("Surround destro", "Surround right"),
            tr!("Posteriore sinistro", "Rear left"),
            tr!("Posteriore destro", "Rear right"),
        ][self.index()]
    }

    pub fn is_sub(self) -> bool {
        self == Ch::Lfe
    }

    pub fn group(self) -> Group {
        match self {
            Ch::L | Ch::R => Group::Front,
            Ch::C => Group::Center,
            Ch::Lfe => Group::Sub,
            Ch::Ls | Ch::Rs => Group::Surround,
            Ch::Lr | Ch::Rr => Group::Rear,
        }
    }
}

impl fmt::Display for Ch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Gruppo di casse che condividono curva obiettivo e incrocio (`GROUPS` di calui.js).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    Front,
    Center,
    Surround,
    Rear,
    Sub,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Front, Group::Center, Group::Surround, Group::Rear, Group::Sub];

    /// Identificativo di RoomCurve.
    pub fn id(self) -> &'static str {
        match self {
            Group::Front => "fr",
            Group::Center => "c",
            Group::Surround => "sur",
            Group::Rear => "rear",
            Group::Sub => "sub",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Group::Front => tr!("Frontali L/R", "Front L/R"),
            Group::Center => tr!("Centrale", "Centre"),
            Group::Surround => "Surround",
            Group::Rear => tr!("Posteriori", "Rear"),
            Group::Sub => "Subwoofer",
        }
    }

    pub fn channels(self) -> &'static [Ch] {
        match self {
            Group::Front => &[Ch::L, Ch::R],
            Group::Center => &[Ch::C],
            Group::Surround => &[Ch::Ls, Ch::Rs],
            Group::Rear => &[Ch::Lr, Ch::Rr],
            Group::Sub => &[Ch::Lfe],
        }
    }
}

/// Impianto (`LAYOUTS` di dsp.js).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layout {
    Stereo,
    Stereo1,
    Surround51,
    Surround71,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::Stereo, Layout::Stereo1, Layout::Surround51, Layout::Surround71];

    pub fn name(self) -> &'static str {
        match self {
            Layout::Stereo => "2.0",
            Layout::Stereo1 => "2.1",
            Layout::Surround51 => "5.1",
            Layout::Surround71 => "7.1",
        }
    }

    pub fn parse(s: &str) -> Option<Layout> {
        Layout::ALL.into_iter().find(|l| l.name() == s.trim())
    }

    /// Canali usati, in ordine di indice.
    pub fn channels(self) -> &'static [Ch] {
        use Ch::*;
        match self {
            Layout::Stereo => &[L, R],
            Layout::Stereo1 => &[L, R, Lfe],
            Layout::Surround51 => &[L, R, C, Lfe, Ls, Rs],
            Layout::Surround71 => &[L, R, C, Lfe, Ls, Rs, Lr, Rr],
        }
    }

    /// Casse principali (tutti i canali tranne il sub).
    pub fn mains(self) -> Vec<Ch> {
        self.channels().iter().copied().filter(|c| !c.is_sub()).collect()
    }

    pub fn has_sub(self) -> bool {
        self.channels().contains(&Ch::Lfe)
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Incrocio di una cassa principale verso il sub.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crossover {
    /// Cassa "grande": gamma intera, nessun basso mandato al sub.
    Large,
    /// Passa-alto LR4 alla cassa e passa-basso LR4 verso il sub a questa frequenza (Hz).
    Hz(f64),
}

impl Crossover {
    pub fn hz(self) -> Option<f64> {
        match self {
            Crossover::Hz(f) => Some(f),
            Crossover::Large => None,
        }
    }
}

/// Come arriva il segnale al sub.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SubFeed {
    /// Il sub è un'uscita di ACT: incrocio, livello, ritardo e polarità li applica ACT.
    #[default]
    Output,
    /// Il sub prende una copia del segnale delle casse a valle di ACT (ingresso di linea o di
    /// potenza, con un suo DSP o filtro): ACT non può filtrare il sub da solo, le casse restano
    /// a gamma intera, e ogni correzione di L/R arriva anche al sub. Livello, ritardo, polarità
    /// e frequenza di taglio del sub si calcolano dalle misure e si impostano a mano sul suo
    /// DSP; l'EQ si calcola sulla somma casse + sub misurata con tutto acceso.
    External,
}

/// Gestione dei bassi (`bm` del preset di RoomCurve, più le scelte per il sub).
#[derive(Clone, Debug, PartialEq)]
pub struct BassManagement {
    /// Bassi delle casse principali mandati al sub.
    pub on: bool,
    /// Incrocio generale (Hz).
    pub xover: f64,
    /// Incroci dei gruppi diversi da quello generale (`bmx` di calui.js).
    pub per_group: Vec<(Group, Crossover)>,
    /// Livello dei bassi reindirizzati verso il sub, rispetto al canale LFE (dB).
    pub sub_gain_db: f64,
    /// Passa-basso del canale LFE (Hz).
    pub lfe_lpf: f64,
    /// Livello in più del canale LFE (dB, +10 da norma).
    pub lfe_trim: f64,
    /// Impianto con il canale LFE ma senza sub: LFE a tutte le casse, a gamma intera.
    pub no_sub: bool,
    pub feed: SubFeed,
}

impl Default for BassManagement {
    fn default() -> Self {
        BassManagement {
            on: false,
            xover: 80.0,
            per_group: Vec::new(),
            sub_gain_db: -10.0,
            lfe_lpf: 120.0,
            lfe_trim: 10.0,
            no_sub: false,
            feed: SubFeed::Output,
        }
    }
}

impl BassManagement {
    /// Gestione dei bassi davvero attiva nel DSP (`BmOn` di engineConfig): accesa, con un sub,
    /// e con il sub collegato ad ACT.
    pub fn active(&self, layout: Layout) -> bool {
        self.on && layout != Layout::Stereo && layout.has_sub() && !self.no_sub && self.feed == SubFeed::Output
    }

    /// Incrocio di un canale (`xoFor`): `Large` per il sub, senza gestione dei bassi e in 2.0.
    pub fn xover_for(&self, ch: Ch, layout: Layout) -> Crossover {
        if !self.on || ch.is_sub() || layout == Layout::Stereo {
            return Crossover::Large;
        }
        self.per_group
            .iter()
            .find(|(g, _)| *g == ch.group())
            .map_or(Crossover::Hz(self.xover), |(_, x)| *x)
    }

    /// Limite alto della correzione del sub (`subTop`): 1,8 volte l'incrocio più alto fra
    /// le casse `mains` (senza incroci: quello generale, o 90 Hz con la gestione spenta).
    pub fn sub_top(&self, mains: &[Ch], layout: Layout) -> f64 {
        let xs = mains
            .iter()
            .filter(|c| !c.is_sub())
            .filter_map(|&c| self.xover_for(c, layout).hz())
            .fold(f64::NEG_INFINITY, f64::max);
        let top = if xs.is_finite() {
            xs
        } else if self.on {
            self.xover
        } else {
            90.0
        };
        top * 1.8
    }

    /// Zona di correzione dell'EQ automatica per un canale (`rangeFor`, parte non fissa): sub
    /// da 15 Hz a [`sub_top`](Self::sub_top); casse da 0,7 volte l'incrocio (20 Hz se a gamma
    /// intera) a 20 kHz.
    pub fn eq_range(&self, ch: Ch, mains: &[Ch], layout: Layout) -> (f64, f64) {
        if ch.is_sub() {
            return (15.0, self.sub_top(mains, layout));
        }
        match self.xover_for(ch, layout) {
            Crossover::Large => (20.0, 20000.0),
            Crossover::Hz(x) => (x * 0.7, 20000.0),
        }
    }
}

/// Come si ricavano canali in più da una sorgente stereo (upmix).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum UpStyle {
    /// Centrale e ambienza.
    #[default]
    Full,
    /// Solo il centrale (voce davanti).
    Center,
    /// Solo l'ambienza nei surround.
    Ambience,
}

/// Matrice di canali: `m[uscita][ingresso]`.
pub type Matrix = [[f64; MAX_CH]; MAX_CH];

/// Matrici di ingresso (`matrices` di dsp.js): `pass` per il segnale così com'è (riduzione a
/// stereo per 2.0/2.1, surround laterali nei posteriori se mancano), `up` per l'upmix fisso.
/// Con `no_sub` (impianto con LFE ma senza sub, come engineConfig) il canale LFE, con i suoi
/// +10 dB, va diviso fra tutte le casse principali.
pub fn matrices(layout: Layout, up_style: UpStyle, no_sub: bool) -> (Matrix, Matrix) {
    let mut pass = [[0.0; MAX_CH]; MAX_CH];
    let mut up = [[0.0; MAX_CH]; MAX_CH];
    let g = std::f64::consts::FRAC_1_SQRT_2;
    match layout {
        Layout::Stereo | Layout::Stereo1 => {
            pass[0][0] = g;
            pass[1][1] = g;
            pass[0][2] = g * g;
            pass[1][2] = g * g;
            pass[0][4] = g * g;
            pass[1][5] = g * g;
            pass[0][6] = g * 0.5;
            pass[1][7] = g * 0.5;
            if layout == Layout::Stereo1 {
                pass[3][3] = 1.0;
            } else {
                pass[0][3] = g * 0.5;
                pass[1][3] = g * 0.5;
            }
            up[0][0] = 1.0;
            up[1][1] = 1.0;
            if layout == Layout::Stereo1 {
                up[3][3] = 1.0;
            }
        }
        Layout::Surround51 | Layout::Surround71 => {
            let n7 = layout == Layout::Surround71;
            for (k, row) in pass.iter_mut().enumerate().take(if n7 { 8 } else { 6 }) {
                row[k] = 1.0;
            }
            if !n7 {
                pass[4][6] = g;
                pass[5][7] = g;
            }
            let cen = up_style != UpStyle::Ambience;
            let amb = up_style != UpStyle::Center;
            if cen {
                up[0][0] = 0.75;
                up[1][1] = 0.75;
                up[0][1] = -0.25;
                up[1][0] = -0.25;
                up[2][0] = 0.6;
                up[2][1] = 0.6;
            } else {
                up[0][0] = 1.0;
                up[1][1] = 1.0;
            }
            if amb {
                up[4][0] = 0.5;
                up[5][0] = 0.5;
                up[4][1] = -0.5;
                up[5][1] = -0.5;
                if n7 {
                    up[6][0] = 0.35;
                    up[7][0] = 0.35;
                    up[6][1] = -0.35;
                    up[7][1] = -0.35;
                }
            }
        }
    }
    if no_sub && layout.has_sub() {
        let mains = layout.mains();
        let sc = if matches!(layout, Layout::Stereo | Layout::Stereo1) {
            g
        } else {
            1.0
        };
        let gl = sc * 10f64.powf((10.0 - 20.0 * (mains.len() as f64).log10()) / 20.0);
        for c in &mains {
            pass[c.index()][3] = gl;
        }
        pass[3] = [0.0; MAX_CH];
    }
    (pass, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canali_e_impianti() {
        assert_eq!(Layout::parse("5.1"), Some(Layout::Surround51));
        assert_eq!(Layout::parse("3.0"), None);
        assert_eq!(Layout::Stereo1.channels(), &[Ch::L, Ch::R, Ch::Lfe]);
        assert_eq!(Layout::Surround71.mains().len(), 7);
        assert!(!Layout::Stereo.has_sub() && Layout::Stereo1.has_sub());
        for c in Ch::ALL {
            assert_eq!(Ch::from_index(c.index()), Some(c));
            assert!(c.group().channels().contains(&c));
        }
        assert_eq!(Ch::Lfe.label(), "LFE");
    }

    #[test]
    fn incroci_e_zone() {
        let mut bm = BassManagement {
            on: true,
            ..Default::default()
        };
        bm.per_group.push((Group::Surround, Crossover::Hz(110.0)));
        bm.per_group.push((Group::Center, Crossover::Large));
        let l = Layout::Surround51;
        assert_eq!(bm.xover_for(Ch::L, l), Crossover::Hz(80.0));
        assert_eq!(bm.xover_for(Ch::Ls, l), Crossover::Hz(110.0));
        assert_eq!(bm.xover_for(Ch::C, l), Crossover::Large);
        assert_eq!(bm.xover_for(Ch::Lfe, l), Crossover::Large);
        assert_eq!(bm.xover_for(Ch::L, Layout::Stereo), Crossover::Large);
        assert!((bm.sub_top(&l.mains(), l) - 198.0).abs() < 1e-12);
        assert_eq!(bm.eq_range(Ch::L, &l.mains(), l), (56.0, 20000.0));
        assert_eq!(bm.eq_range(Ch::C, &l.mains(), l), (20.0, 20000.0));
        assert_eq!(bm.eq_range(Ch::Lfe, &l.mains(), l).0, 15.0);
        assert!(bm.active(l) && !bm.active(Layout::Stereo));
        // sub esterno: ACT non può fare l'incrocio
        let ext = BassManagement {
            feed: SubFeed::External,
            ..bm.clone()
        };
        assert!(!ext.active(l));
        // gestione spenta: niente incroci, sub fino a 90·1,8 Hz
        let off = BassManagement::default();
        assert!((off.sub_top(&l.mains(), l) - 162.0).abs() < 1e-12);
    }

    #[test]
    fn matrici() {
        let (p, u) = matrices(Layout::Stereo, UpStyle::Full, false);
        // in 2.0 un segnale 5.1 si riduce a stereo: L riceve L, C, Ls, LFE e Lr
        assert!((p[0][0] - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-15 && p[0][3] > 0.0 && p[3][3] == 0.0);
        assert_eq!((u[0][0], u[3][3]), (1.0, 0.0));
        let (p, _) = matrices(Layout::Stereo1, UpStyle::Full, false);
        assert_eq!((p[3][3], p[0][3]), (1.0, 0.0));
        // 5.1 senza sub: LFE +10 dB diviso fra le 5 casse (+3 dB ciascuna in ampiezza 10^(3,01/20))
        let (p, _) = matrices(Layout::Surround51, UpStyle::Full, true);
        assert!((p[0][3] - 10f64.powf((10.0 - 20.0 * 5f64.log10()) / 20.0)).abs() < 1e-12);
        assert!(p[3].iter().all(|&v| v == 0.0));
    }
}
