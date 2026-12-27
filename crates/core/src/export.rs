//! Esportazione dei filtri per altri programmi e lettura dei filtri di REW (`rew.js` e
//! `parseREW` di RoomCurve).
//!
//! Formati: FIR in WAV (float 32 bit, con livello, ritardo e polarità), Equalizer APO
//! (convoluzione o PEQ), filtri nel formato di REW, coefficienti biquad per miniDSP (48 e
//! 96 kHz) e per SigmaStudio (ADAU170x, 5.23), configurazione di esempio per CamillaDSP,
//! tabella di livelli e ritardi, istruzioni. Nessun I/O: i file escono come nome + byte; i
//! file di testo hanno righe CRLF, come in RoomCurve (Equalizer APO e REW girano su Windows).
//!
//! Attenzione: le campane di ACT sono "matched" (Vicanek); Equalizer APO, REW e miniDSP
//! usano la formula classica (RBJ), quindi sopra 8–10 kHz il filtro esportato come
//! parametri può risultare un po' più stretto. I FIR e i coefficienti biquad sono invece
//! esattamente i filtri di ACT.

use crate::compute::{Calibration, ChannelResult};
use crate::filters::{Filter, Kind, Q_BUTTERWORTH, peq_response};
use crate::js_round;
use crate::layout::Ch;
use crate::t;

/// Un file da scrivere.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportFile {
    /// Percorso relativo (con `/`).
    pub name: String,
    pub data: Vec<u8>,
}

/// Informazioni per i testi dei file.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportInfo {
    /// Data e ora da scrivere nei file (il chiamante la sceglie: qui non c'è orologio).
    pub date: String,
    /// Nome della curva obiettivo.
    pub target: String,
    /// Incrocio verso il sub (Hz), se c'è.
    pub xover: Option<f64>,
}

/// Nomi dei canali in Equalizer APO.
const APO: [&str; 8] = ["L", "R", "C", "SUB", "SL", "SR", "RL", "RR"];
const NAMES: [&str; 8] = [
    "Sinistro",
    "Destro",
    "Centrale",
    "Subwoofer",
    "Surround sinistro",
    "Surround destro",
    "Posteriore sinistro",
    "Posteriore destro",
];
const NAMES_EN: [&str; 8] = [
    "Left",
    "Right",
    "Centre",
    "Subwoofer",
    "Surround left",
    "Surround right",
    "Rear left",
    "Rear right",
];

/// Numero con `n` decimali come `fx` di rew.js (Math.round, poi toFixed; mai "-0").
pub fn fx(v: f64, n: usize) -> String {
    let p = 10f64.powi(n as i32);
    format!("{:.*}", n, js_round(v * p) / p + 0.0)
}

/// `Number.prototype.toPrecision(p)` di JavaScript.
pub fn js_to_precision(x: f64, p: usize) -> String {
    if x == 0.0 {
        return format!("{:.*}", p - 1, 0.0);
    }
    let s = format!("{:.*e}", p - 1, x); // es. "-1.23400000000000e-7"
    let (mant, exp) = s.split_once('e').unwrap();
    let e: i32 = exp.parse().unwrap();
    if e < -6 || e >= p as i32 {
        return format!("{mant}e{}{}", if e >= 0 { "+" } else { "-" }, e.abs());
    }
    let decimals = (p as i32 - 1 - e).max(0) as usize;
    format!("{:.*}", decimals, x)
}

/// Sigla del tipo di filtro nei file di REW ed Equalizer APO.
fn rew_type(f: &Filter) -> &'static str {
    let bw = (f.q - Q_BUTTERWORTH).abs() < 1e-3;
    match f.kind {
        Kind::Peaking | Kind::PeakingRbj => "PK",
        Kind::LowShelf => "LS",
        Kind::HighShelf => "HS",
        // con un Q diverso da Butterworth si usa la variante con Q (RoomCurve lo perdeva)
        Kind::LowPass if !bw => "LPQ",
        Kind::HighPass if !bw => "HPQ",
        Kind::LowPass => "LP",
        Kind::HighPass => "HP",
        Kind::Notch => "NO",
    }
}

/// Una riga di filtro come la scrivono REW ed Equalizer APO (`rewLine`).
pub fn rew_line(f: &Filter, i: usize) -> String {
    let t = rew_type(f);
    let head = format!("Filter {:>2}: ON  {:<8} Fc {:>7} Hz", i + 1, t, fx(f.f, 1));
    match t {
        "PK" => format!("{head}  Gain {:>5} dB  Q {:>6}", fx(f.g, 1), fx(f.q, 3)),
        "LS" | "HS" => format!("{head}  Gain {:>5} dB", fx(f.g, 1)),
        "LPQ" | "HPQ" => format!("{head}  Q {:>6}", fx(f.q, 3)),
        _ => head,
    }
}

/// Filtri letti da un file di REW o di Equalizer APO (`parseREW`): righe
/// `Filter N: ON|OFF TIPO Fc x Hz [Gain y dB] [Q z]`; tipi sconosciuti ignorati.
pub fn parse_rew(text: &str) -> Vec<Filter> {
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(f) = parse_rew_line(line) {
            out.push(f);
        }
    }
    out
}

fn parse_rew_line(line: &str) -> Option<Filter> {
    // equivalente a /Filter\s*\d+\s*:\s*(ON|OFF)\s+(\w+)\s+Fc\s+([\d.,]+)\s*(k?)Hz(?:\s+Gain\s+([-\d.,]+)\s*dB)?(?:\s+Q\s+([\d.,]+))?/i
    let low = line.to_ascii_lowercase();
    let mut pos = 0;
    let mut start = None;
    while let Some(i) = low[pos..].find("filter") {
        let s = pos + i + 6;
        let rest = &low[s..];
        let t = rest.trim_start();
        let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 {
            let after = t[digits..].trim_start();
            if after.starts_with(':') {
                start = Some(low.len() - after.len() + 1);
                break;
            }
        }
        pos = s;
    }
    let mut p = Cursor {
        s: &line[start?..],
        low: &low[start?..],
    };
    p.ws();
    let on = if p.word_ci("on") {
        true
    } else if p.word_ci("off") {
        false
    } else {
        return None;
    };
    if !p.ws1() {
        return None;
    }
    let ty = p.take_while(|c| c.is_alphanumeric() || c == '_').to_ascii_uppercase();
    let kind = match ty.as_str() {
        "PK" | "PEQ" => Kind::Peaking,
        "LS" | "LSC" | "LSQ" => Kind::LowShelf,
        "HS" | "HSC" | "HSQ" => Kind::HighShelf,
        "HP" | "HPQ" => Kind::HighPass,
        "LP" | "LPQ" => Kind::LowPass,
        "NO" => Kind::Notch,
        _ => return None,
    };
    if !p.ws1() || !p.word_ci("fc") || !p.ws1() {
        return None;
    }
    let fnum = p.take_while(|c| c.is_ascii_digit() || c == '.' || c == ',');
    if fnum.is_empty() {
        return None;
    }
    p.ws();
    let kilo = p.word_ci("k");
    if !p.word_ci("hz") {
        return None;
    }
    let f = js_parse_float(&fnum.replacen(',', ".", 1))? * if kilo { 1000.0 } else { 1.0 };
    let mut g = 0.0;
    let mut q = 0.707;
    // gruppo facoltativo del guadagno
    let save = (p.s, p.low);
    if p.ws1() && p.word_ci("gain") && p.ws1() {
        let v = p.take_while(|c| c.is_ascii_digit() || c == '.' || c == ',' || c == '-');
        p.ws();
        if !v.is_empty() && p.word_ci("db") {
            g = js_parse_float(&v.replacen(',', ".", 1)).unwrap_or(f64::NAN);
        } else {
            (p.s, p.low) = save;
        }
    } else {
        (p.s, p.low) = save;
    }
    if p.ws1() && p.word_ci("q") && p.ws1() {
        let v = p.take_while(|c| c.is_ascii_digit() || c == '.' || c == ',');
        if !v.is_empty() {
            q = js_parse_float(&v.replacen(',', ".", 1)).unwrap_or(f64::NAN);
        }
    }
    Some(Filter { on, kind, f, q, g })
}

/// Lettura di testo a pezzi per [`parse_rew_line`] (confronti senza maiuscole/minuscole).
struct Cursor<'a> {
    s: &'a str,
    low: &'a str,
}

impl<'a> Cursor<'a> {
    fn ws(&mut self) -> bool {
        let n = self.s.len() - self.s.trim_start().len();
        self.adv(n);
        n > 0
    }
    fn ws1(&mut self) -> bool {
        self.ws()
    }
    fn adv(&mut self, n: usize) {
        self.s = &self.s[n..];
        self.low = &self.low[n..];
    }
    fn word_ci(&mut self, w: &str) -> bool {
        if self.low.starts_with(w) {
            self.adv(w.len());
            true
        } else {
            false
        }
    }
    fn take_while(&mut self, pred: impl Fn(char) -> bool) -> String {
        let n = self.s.len() - self.s.trim_start_matches(|c: char| pred(c)).len();
        let t = self.s[..n].to_string();
        self.adv(n);
        t
    }
}

/// `parseFloat` di JavaScript sul prefisso numerico.
fn js_parse_float(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == ds || (i == ds + 1 && b[ds] == b'.') {
        return None;
    }
    s[..i].parse().ok()
}

/// Coefficienti biquad per miniDSP ("Advanced biquad programming"), a `fs` Hz.
pub fn minidsp(filters: &[Filter], fs: f64) -> String {
    let on: Vec<&Filter> = filters.iter().filter(|f| f.on).collect();
    if on.is_empty() {
        return "# nessun filtro / no filters\n".into();
    }
    let p = |v: f64| js_to_precision(v, 15);
    let parts: Vec<String> = on
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let c = f.biquad(fs);
            format!(
                "biquad{},\nb0={},\nb1={},\nb2={},\na1={},\na2={}{}",
                i + 1,
                p(c.b0),
                p(c.b1),
                p(c.b2),
                p(-c.a1),
                p(-c.a2),
                if i < on.len() - 1 { "," } else { "" }
            )
        })
        .collect();
    parts.join("\n") + "\n"
}

/// Coefficiente nel formato 5.23 di SigmaDSP (esadecimale a 32 bit), se ci sta.
pub fn sigma_hex(v: f64) -> Option<String> {
    if !v.is_finite() || !(-16.0..16.0).contains(&v) {
        return None;
    }
    let q = js_round(v * 8388608.0);
    if !(-134217728.0..=134217727.0).contains(&q) {
        return None;
    }
    Some(format!("0x{:08X}", q as i64 as i32 as u32))
}

/// Margine consigliato all'ingresso di un DSP (dB): aumento massimo dei filtri più il
/// livello, più 3 dB.
pub fn sigma_headroom(filters: &[Filter], fs: f64, level: f64) -> f64 {
    let top = 20000f64.min(fs / 2.0 - 1.0);
    let mut freqs: Vec<f64> = (0..=1024)
        .map(|i| 10.0 * (top / 10.0).powf(i as f64 / 1024.0))
        .collect();
    let on: Vec<Filter> = filters.iter().copied().filter(|f| f.on).collect();
    freqs.extend(on.iter().map(|f| f.f).filter(|&f| (10.0..=top).contains(&f)));
    let peak = peq_response(&on, &freqs, fs).into_iter().fold(0.0, f64::max);
    (peak + level).max(0.0) + 3.0
}

/// Gruppo di canali che condividono i filtri nell'esportazione (L+R se calcolati insieme).
struct ExportGroup {
    chans: Vec<Ch>,
    first: Ch,
    lbl: String,
    apo: String,
    en: String,
    it: String,
}

fn export_groups(cal: &Calibration) -> Vec<ExportGroup> {
    let ks: Vec<Ch> = sorted_channels(cal);
    let linked = cal.channel(Ch::L).is_some_and(|c| c.linked) && cal.channel(Ch::R).is_some_and(|c| c.linked);
    let mut out = Vec::new();
    for k in ks {
        if linked && k == Ch::R {
            continue;
        }
        if linked && k == Ch::L {
            out.push(ExportGroup {
                chans: vec![Ch::L, Ch::R],
                first: Ch::L,
                lbl: "L+R".into(),
                apo: "L R".into(),
                en: "Left + Right".into(),
                it: "Sinistro + Destro".into(),
            });
        } else {
            let i = k.index();
            out.push(ExportGroup {
                chans: vec![k],
                first: k,
                lbl: k.label().into(),
                apo: APO[i].into(),
                en: NAMES_EN[i].into(),
                it: NAMES[i].into(),
            });
        }
    }
    out
}

fn sorted_channels(cal: &Calibration) -> Vec<Ch> {
    let mut ks: Vec<Ch> = cal.channels.iter().map(|c| c.ch).collect();
    ks.sort();
    ks
}

/// Testo SigmaStudio di un canale (o di un gruppo con gli stessi filtri).
fn sigma_studio_text(
    cal: &Calibration,
    g: &ExportGroup,
    fs: f64,
    info: &ExportInfo,
    trim: f64,
) -> Result<String, String> {
    let ch = cal.channel(g.first).unwrap();
    let on: Vec<Filter> = ch.filters.iter().copied().filter(|f| f.on).collect();
    let mut lines = vec![
        format!("# IMPORTANT: Coefficients are valid ONLY at {fs} Hz. Recalculate for any other DSP sample rate."),
        "# ACT - SigmaStudio / ADAU biquad parameters".to_string(),
        format!("# Channel: {} ({} / {})", g.lbl, g.en, g.it),
    ];
    if g.chans.len() > 1 {
        lines.push("# Same filters for all channels of this sheet; level and delay stay per channel:".into());
        for &k in &g.chans {
            let c = cal.channel(k).unwrap();
            lines.push(format!(
                "#   {}: level {} dB, delay {} ms",
                k.label(),
                fx(c.trim_db, 1),
                fx(c.delay_ms, 2)
            ));
        }
    }
    lines.extend([
        format!("# Sample rate: {fs} Hz"),
        format!("# Number of sections: {}", on.len()),
        format!(
            "# Channel delay: {} ms / {} samples (nearest sample)",
            fx(ch.delay_ms, 2),
            js_round(ch.delay_ms * fs / 1000.0) + 0.0
        ),
        format!("# Channel level: {} dB", fx(trim, 1)),
        format!(
            "# Crossover: {}",
            info.xover.map_or("none".to_string(), |x| format!("{} Hz", fx(x, 1)))
        ),
        format!(
            "# Suggested input attenuation: at least {} dB (estimated PEQ boost + 3 dB safety margin).",
            fx(sigma_headroom(&on, fs, trim), 1)
        ),
        "# Estimate covers this channel PEQ and level only; source peaks and other processing may need more headroom."
            .into(),
        "# Target: ADAU170x SigmaDSP, signed 5.23 Q23 in 32-bit two's-complement hexadecimal".into(),
        "# ADAU recurrence: y=b0*x+b1*x1+b2*x2+a1*y1+a2*y2; a1/a2 = negative normalized denominator terms.".into(),
        "# Use Filters > Second Order > Single Precision > 1/2/N Ch > General (2nd order).".into(),
        "# Not compatible with SigmaDSP families or projects using another fixed-point format.".into(),
        "# Manual parameter sheet; not a native SigmaStudio project/XML import.".into(),
        String::new(),
    ]);
    for (i, f) in on.iter().enumerate() {
        let c = f.biquad(fs);
        lines.push(format!("[Section {}]", i + 1));
        for (name, v) in [("b0", c.b0), ("b1", c.b1), ("b2", c.b2), ("a1", -c.a1), ("a2", -c.a2)] {
            let h = sigma_hex(v).ok_or_else(|| {
                t!(
                    "SigmaStudio {} sezione {} {name}: coefficiente fuori dal formato 5.23",
                    "SigmaStudio {} section {} {name}: coefficient outside the 5.23 format",
                    g.lbl,
                    i + 1
                )
            })?;
            lines.push(format!("{name}={h}"));
        }
        lines.push(String::new());
    }
    Ok(lines.join("\n"))
}

const SIGMA_README: &str = "ACT - SIGMASTUDIO / ADAU170x

ITALIANO
Un file per canale, con le sezioni biquad in cascata e i coefficienti 5.23 esadecimali alla frequenza di campionamento della calibrazione. Inserisci i cinque valori in un blocco SigmaStudio Filters > Second Order > Single Precision > General (2nd order) per ogni sezione, nell'ordine indicato nel file. I coefficienti a1 e a2 sono negati rispetto al denominatore normalizzato: così rispettano la ricorrenza ADAU con segno positivo sui campioni d'uscita precedenti.
I coefficienti valgono SOLO al sample rate indicato in ogni scheda: se il DSP usa un'altra frequenza, i filtri devono essere ricalcolati.
Formato supportato: ADAU170x SigmaDSP 5.23. Non usare questi valori con famiglie o progetti SigmaDSP configurati per altri formati fixed-point.
Ritardo e livello sono riportati come riferimento da impostare nei blocchi del progetto.

ENGLISH
One file per channel, with cascaded biquad sections and hexadecimal 5.23 coefficients at the calibration sample rate. Enter the five values into a SigmaStudio Filters > Second Order > Single Precision > General (2nd order) block for each section, in the order shown. a1 and a2 are negated with respect to the normalized denominator, to match the ADAU recurrence with a positive sign on previous outputs.
The coefficients are valid ONLY at the sample rate stated in each sheet: if the DSP runs at another rate, the filters must be recalculated.
Supported format: ADAU170x SigmaDSP 5.23. Do not use these values with SigmaDSP families or projects set up for other fixed-point formats.
Delay and level are given as a reference to set in the project's blocks.
";

/// File SigmaStudio di tutti i canali, più le istruzioni.
pub fn sigma_studio_files(cal: &Calibration, fs: f64, info: &ExportInfo, dir: &str) -> Result<Vec<ExportFile>, String> {
    let root = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    let mut files = Vec::new();
    for g in export_groups(cal) {
        let trim = if g.chans.len() > 1 {
            g.chans
                .iter()
                .map(|&k| cal.channel(k).unwrap().trim_db)
                .fold(f64::NEG_INFINITY, f64::max)
        } else {
            cal.channel(g.first).unwrap().trim_db
        };
        files.push(text_file(
            format!("{root}{}.txt", g.lbl),
            &sigma_studio_text(cal, &g, fs, info, trim)?,
        ));
    }
    files.push(text_file(format!("{root}LEGGIMI.txt"), SIGMA_README));
    Ok(files)
}

/// Risposta all'impulso dei filtri di un canale, `n` campioni (`peqImpulse`: ogni filtro in
/// forma diretta I in doppia precisione, risultato di ogni filtro in float 32 come in RoomCurve).
pub fn peq_impulse(filters: &[Filter], fs: f64, n: usize) -> Vec<f32> {
    let mut h = vec![0f32; n];
    if n > 0 {
        h[0] = 1.0;
    }
    for f in filters.iter().filter(|f| f.on) {
        let c = f.biquad(fs);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for v in h.iter_mut() {
            let x = *v as f64;
            let y = c.b0 * x + c.b1 * x1 + c.b2 * x2 - c.a1 * y1 - c.a2 * y2;
            x2 = x1;
            x1 = x;
            y2 = y1;
            y1 = y;
            *v = y as f32;
        }
    }
    h
}

/// FIR completo di un canale (`fullFir`): filtri (16384 campioni) con livello, ritardo (al
/// campione) e polarità.
pub fn full_fir(ch: &ChannelResult, fs: f64) -> Vec<f32> {
    let base = peq_impulse(&ch.filters, fs, 16384);
    let d = js_round(ch.delay_ms / 1000.0 * fs).max(0.0) as usize;
    let g = 10f64.powf(ch.trim_db / 20.0) * if ch.invert { -1.0 } else { 1.0 };
    let mut h = vec![0f32; d + base.len()];
    for (i, v) in base.iter().enumerate() {
        h[d + i] = (*v as f64 * g) as f32;
    }
    h
}

/// WAV in virgola mobile a 32 bit (formato 3, intestazione di 44 byte), canali della stessa
/// lunghezza (i più corti si completano con zeri).
pub fn wav_f32(chans: &[Vec<f32>], fs: u32) -> Vec<u8> {
    let nc = chans.len() as u32;
    let n = chans.iter().map(|c| c.len()).max().unwrap_or(0) as u32;
    let data = n * nc * 4;
    let mut v = Vec::with_capacity(44 + data as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&3u16.to_le_bytes());
    v.extend_from_slice(&(nc as u16).to_le_bytes());
    v.extend_from_slice(&fs.to_le_bytes());
    v.extend_from_slice(&(fs * nc * 4).to_le_bytes());
    v.extend_from_slice(&((nc * 4) as u16).to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for i in 0..n as usize {
        for c in chans {
            v.extend_from_slice(&c.get(i).copied().unwrap_or(0.0).to_le_bytes());
        }
    }
    v
}

fn text_file(name: String, text: &str) -> ExportFile {
    ExportFile {
        name,
        data: text.replace("\r\n", "\n").replace('\n', "\r\n").into_bytes(),
    }
}

/// Equalizer APO, solo filtri parametrici, livelli e ritardi.
pub fn apo_peq(cal: &Calibration, date: &str) -> String {
    let mut s = format!("# ACT - Equalizer APO, solo PEQ / PEQ only ({date})\n");
    for g in export_groups(cal) {
        for &k in &g.chans {
            let r = cal.channel(k).unwrap();
            let a = APO[k.index()];
            s += &format!(
                "\nChannel: {a}\nPreamp: {} dB\nDelay: {} ms\n",
                fx(r.trim_db, 1),
                fx(r.delay_ms, 2)
            );
            if r.invert {
                s += &format!("Copy: {a}=-1*{a}\n");
            }
        }
        if g.chans.len() > 1 {
            s += &format!(
                "\n# Stessi filtri per {} / same filters for {}\nChannel: {}\n",
                g.it, g.en, g.apo
            );
        }
        let first = cal.channel(g.first).unwrap();
        let lines: Vec<String> = first
            .filters
            .iter()
            .filter(|f| f.on)
            .enumerate()
            .map(|(i, f)| rew_line(f, i))
            .collect();
        s += &(lines.join("\n") + "\n");
    }
    s
}

/// File dei filtri nel formato di REW (EQ › Import filter settings).
pub fn rew_filter_file(filters: &[Filter], notes: &str, date: &str) -> String {
    let lines: Vec<String> = filters
        .iter()
        .filter(|f| f.on)
        .enumerate()
        .map(|(i, f)| rew_line(f, i))
        .collect();
    format!(
        "Filter Settings file\n\nRoom EQ V5.40\nDated: {date}\n\nNotes: {notes}\n\nEqualiser: Generic\n{}\n",
        lines.join("\n")
    )
}

/// Tabella di livelli, ritardi e polarità.
pub fn levels_table(cal: &Calibration, info: &ExportInfo) -> String {
    let xo = info.xover.map_or("-".to_string(), |x| format!("{} Hz", num(x)));
    let mut s = format!(
        "ACT - livelli, ritardi, polarità / levels, delays, polarity ({})\nModo / mode: peq · Curva / target: {} · Incrocio sub / sub crossover: {xo}\n\nCanale      Livello dB  Ritardo ms  Polarità  Diff. dist. cm\n",
        info.date, info.target
    );
    for k in sorted_channels(cal) {
        let r = cal.channel(k).unwrap();
        s += &format!(
            "{:<w$}{:>10}  {:>10}  {:<8}  {}\n",
            k.label(),
            fx(r.trim_db, 1),
            fx(r.delay_ms, 2),
            if r.invert { "invertita" } else { "normale" },
            r.dist_cm.map_or("        -".to_string(), |d| format!("{:>9}", num(d))),
            // come (sigla + 10 spazi).slice(0, 12) di RoomCurve
            w = (k.label().len() + 10).min(12)
        );
    }
    s
}

/// Numero come `String(x)` di JavaScript per i valori usati qui (interi o pochi decimali).
fn num(x: f64) -> String {
    let x = x + 0.0;
    if x == x.trunc() && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

fn readme(fs: f64) -> String {
    format!(
        "ACT - FILTRI PER ALTRI PROGRAMMI / FILTERS FOR OTHER PROGRAMS
==============================================================

ITALIANO
FIR\\*.wav            Un FIR per canale, già con livello, ritardo e polarità ({fs} Hz, float 32 bit).
                      Per JRiver, Roon, HQPlayer, Equalizer APO, CamillaDSP e altri programmi di convoluzione.
FIR\\ACT-multicanale-multichannel.wav  Gli stessi FIR in un solo file multicanale.
EqualizerAPO-FIR.txt  Copia questa cartella nella cartella config di Equalizer APO e aggiungi a config.txt:
                      Include: <nome cartella>\\EqualizerAPO-FIR.txt
EqualizerAPO-PEQ.txt  Solo filtri parametrici, livelli e ritardi (per chi non vuole la convoluzione).
PEQ\\*.txt             Filtri parametrici nel formato di REW (in REW: EQ > Import filter settings).
miniDSP\\48kHz, 96kHz  Coefficienti biquad per miniDSP (Advanced biquad programming), scegli la frequenza del tuo modello.
SigmaStudio\\*.txt     Coefficienti biquad 5.23 per ADAU, un file per canale, alla frequenza di calibrazione.
CamillaDSP.yml        Configurazione di esempio (convoluzione); completa la sezione devices.
Livelli e ritardi     Tabella da copiare a mano su processori o amplificatori.
Nota: i FIR e i coefficienti biquad sono esattamente i filtri di ACT; i filtri parametrici (APO, REW) usano
la formula classica e sopra gli 8-10 kHz possono risultare un po' più stretti.
La gestione dei bassi (incrocio verso il sub) NON è dentro i FIR: impostala nel tuo processore o programma.
I FIR sono a {fs} Hz: se il tuo programma lavora a un'altra frequenza, lascia che li ricampioni o rifai la calibrazione a quella frequenza.

ENGLISH
FIR\\*.wav            One FIR per channel, level, delay and polarity included ({fs} Hz, 32-bit float).
                      For JRiver, Roon, HQPlayer, Equalizer APO, CamillaDSP and other convolution programs.
FIR\\ACT-multicanale-multichannel.wav  The same FIRs in one multichannel file.
EqualizerAPO-FIR.txt  Copy this folder into Equalizer APO's config folder and add to config.txt:
                      Include: <folder name>\\EqualizerAPO-FIR.txt
EqualizerAPO-PEQ.txt  Parametric filters, levels and delays only (no convolution).
PEQ\\*.txt             Parametric filters in REW format (in REW: EQ > Import filter settings).
miniDSP\\48kHz, 96kHz  Biquad coefficients for miniDSP (Advanced biquad programming): pick your model's sample rate.
SigmaStudio\\*.txt     ADAU 5.23 biquad coefficients, one file per channel, at the calibration sample rate.
CamillaDSP.yml        Example configuration (convolution); fill in the devices section.
Levels and delays     Table to copy by hand into processors or AVRs.
Note: the FIRs and biquad coefficients are exactly ACT's filters; parametric files (APO, REW) use the classic
formula and above 8-10 kHz may come out slightly narrower.
Bass management (crossover to the sub) is NOT inside the FIRs: set it in your processor or program.
The FIRs are at {fs} Hz: if your program runs at another rate, let it resample them or calibrate again at that rate.
"
    )
}

/// Tutti i file dell'esportazione (`exportFilters`), con i FIR a `fs` Hz.
pub fn export_all(cal: &Calibration, fs: f64, info: &ExportInfo) -> Result<Vec<ExportFile>, String> {
    let ks = sorted_channels(cal);
    let mut files = Vec::new();
    let mut firs = Vec::new();
    for &k in &ks {
        let h = full_fir(cal.channel(k).unwrap(), fs);
        files.push(ExportFile {
            name: format!("FIR/{}.wav", k.label()),
            data: wav_f32(std::slice::from_ref(&h), fs as u32),
        });
        firs.push(h);
    }
    files.push(ExportFile {
        name: "FIR/ACT-multicanale-multichannel.wav".into(),
        data: wav_f32(&firs, fs as u32),
    });
    let mut apo = format!(
        "# ACT - Equalizer APO ({})\n# Convoluzione con i FIR completi (livello, ritardo e polarità già dentro) / full FIR convolution (level, delay, polarity included)\n# Frequenza di campionamento dei FIR / FIR sample rate: {fs} Hz\n",
        info.date
    );
    for &k in &ks {
        apo += &format!("\nChannel: {}\nConvolution: FIR\\{}.wav\n", APO[k.index()], k.label());
    }
    files.push(text_file("EqualizerAPO-FIR.txt".into(), &apo));
    files.push(text_file("EqualizerAPO-PEQ.txt".into(), &apo_peq(cal, &info.date)));
    for g in export_groups(cal) {
        let first = cal.channel(g.first).unwrap();
        let note: Vec<String> = g
            .chans
            .iter()
            .map(|&k| {
                let r = cal.channel(k).unwrap();
                format!(
                    "{}level {} dB, delay {} ms{}",
                    if g.chans.len() > 1 {
                        format!("{} ", k.label())
                    } else {
                        String::new()
                    },
                    fx(r.trim_db, 1),
                    fx(r.delay_ms, 2),
                    if r.invert { ", inverted polarity" } else { "" }
                )
            })
            .collect();
        let notes = format!("ACT - {} / {} - {}", g.en, g.it, note.join("; "));
        files.push(text_file(
            format!("PEQ/{}.txt", g.lbl),
            &rew_filter_file(&first.filters, &notes, &info.date),
        ));
        files.push(text_file(
            format!("miniDSP/48kHz/{}.txt", g.lbl),
            &minidsp(&first.filters, 48000.0),
        ));
        files.push(text_file(
            format!("miniDSP/96kHz/{}.txt", g.lbl),
            &minidsp(&first.filters, 96000.0),
        ));
    }
    files.extend(sigma_studio_files(cal, fs, info, "SigmaStudio")?);
    let order: Vec<(usize, Ch)> = ks.iter().copied().enumerate().collect();
    let mut cdsp = format!(
        "# ACT - CamillaDSP (v4), {}\n# Completa la sezione devices con le tue schede / fill in devices for your sound cards.\n# I numeri dei canali seguono l'ordine dell'uscita / channel numbers follow the output order: {}\ndevices:\n  samplerate: {fs}\n  chunksize: 4096\n  capture: {{type: Stdin, channels: {n}, format: F32_LE}}\n  playback: {{type: Stdout, channels: {n}, format: F32_LE}}\nfilters:\n",
        info.date,
        order
            .iter()
            .map(|(i, k)| format!("{i}={}", k.label()))
            .collect::<Vec<_>>()
            .join(", "),
        n = order.len()
    );
    for (_, k) in &order {
        cdsp += &format!(
            "  act_{l}:\n    type: Conv\n    parameters:\n      type: Wav\n      filename: FIR/{l}.wav\n",
            l = k.label()
        );
    }
    cdsp += "pipeline:\n";
    for (i, k) in &order {
        cdsp += &format!(
            "  - type: Filter\n    channels: [{i}]\n    names: [act_{}]\n",
            k.label()
        );
    }
    files.push(text_file("CamillaDSP.yml".into(), &cdsp));
    files.push(text_file(
        "Livelli e ritardi - Levels and delays.txt".into(),
        &levels_table(cal, info),
    ));
    let mut rd = readme(fs);
    if export_groups(cal).iter().any(|g| g.chans.len() > 1) {
        rd += "\nSTESSI FILTRI PER SINISTRA E DESTRA / SAME FILTERS FOR LEFT AND RIGHT\nI file PEQ, miniDSP e SigmaStudio \"L+R\" valgono per tutte e due le casse; livello e ritardo di ciascuna sono nelle note e nella tabella.\nThe \"L+R\" PEQ, miniDSP and SigmaStudio files apply to both speakers; each one's level and delay are in the notes and in the table.\n";
    }
    files.push(text_file("LEGGIMI - README.txt".into(), &rd));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeri_come_javascript() {
        assert_eq!(fx(-0.04, 1), "0.0");
        assert_eq!(fx(2.25, 1), "2.3");
        assert_eq!(fx(-2.25, 1), "-2.2");
        assert_eq!(js_to_precision(0.5, 15), "0.500000000000000");
        assert_eq!(js_to_precision(-1.99987654321, 15), "-1.99987654321000");
        assert_eq!(js_to_precision(1.7e-6, 15), "0.00000170000000000000");
        assert_eq!(js_to_precision(1.7e-7, 15), "1.70000000000000e-7");
        assert_eq!(js_to_precision(0.0, 3), "0.00");
        assert_eq!(sigma_hex(1.0).unwrap(), "0x00800000");
        assert_eq!(sigma_hex(-1.0).unwrap(), "0xFF800000");
        assert_eq!(sigma_hex(16.0), None);
    }

    #[test]
    fn righe_rew_e_lettura() {
        let fl = [
            Filter::peak(63.25, 4.5, -7.04),
            Filter {
                on: true,
                kind: Kind::HighShelf,
                f: 8000.0,
                q: Q_BUTTERWORTH,
                g: 2.0,
            },
            Filter {
                on: true,
                kind: Kind::HighPass,
                f: 30.0,
                q: Q_BUTTERWORTH,
                g: 0.0,
            },
            Filter {
                on: true,
                kind: Kind::LowPass,
                f: 80.0,
                q: 0.5,
                g: 0.0,
            },
        ];
        let lines: Vec<String> = fl.iter().enumerate().map(|(i, f)| rew_line(f, i)).collect();
        assert_eq!(
            lines[0],
            "Filter  1: ON  PK       Fc    63.3 Hz  Gain  -7.0 dB  Q  4.500"
        );
        assert_eq!(lines[1], "Filter  2: ON  HS       Fc  8000.0 Hz  Gain   2.0 dB");
        assert_eq!(lines[2], "Filter  3: ON  HP       Fc    30.0 Hz");
        assert_eq!(lines[3], "Filter  4: ON  LPQ      Fc    80.0 Hz  Q  0.500");
        let back = parse_rew(&lines.join("\r\n"));
        assert_eq!(back.len(), 4);
        assert_eq!(
            (back[0].kind, back[0].f, back[0].g, back[0].q),
            (Kind::Peaking, 63.3, -7.0, 4.5)
        );
        assert_eq!((back[2].kind, back[2].q), (Kind::HighPass, 0.707));
        assert_eq!((back[3].kind, back[3].q), (Kind::LowPass, 0.5));
        // varianti: kHz, virgola decimale, OFF, tipo sconosciuto
        let t = "Filter 5: OFF PK Fc 1,5 kHz Gain -3,5 dB Q 2\nFilter 6: ON XX Fc 100 Hz\nnon un filtro";
        let f = parse_rew(t);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].on, f[0].f, f[0].g, f[0].q), (false, 1500.0, -3.5, 2.0));
    }

    #[test]
    fn fir_e_wav() {
        let h = peq_impulse(&[], 48000.0, 8);
        assert_eq!(h, vec![1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let w = wav_f32(&[vec![1.0, 0.5], vec![-1.0]], 48000);
        assert_eq!(w.len(), 44 + 16);
        let (fs, ch) = crate::import::parse_wav(&w).unwrap();
        assert_eq!(
            (fs, ch[0].clone(), ch[1].clone()),
            (48000.0, vec![1.0, 0.5], vec![-1.0, 0.0])
        );
    }
}
