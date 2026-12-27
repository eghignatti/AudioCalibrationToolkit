//! Calibrazione del microfono di misura (`parseCal`, `interpLog`, `splOf` di calmath.js).
//!
//! **La calibrazione è facoltativa.** Senza file ([`None`] nelle funzioni che prendono
//! `Option<&MicCal>`) la correzione vale 0 dB a ogni frequenza: le misure restano valide nella
//! forma e nei confronti fra canali, solo non sono corrette per la risposta del microfono.
//! Anche la sensibilità (per i livelli in dB SPL) può mancare: allora il livello assoluto non
//! si conosce e [`MicCal::spl`] restituisce `None`.
//!
//! Formati letti (come RoomCurve): file UMIK-1 / miniDSP (`"Sens Factor =-1.23dB, SERNO: 7000123"`),
//! REW / `.frd` / `.txt` con frequenza e correzione in dB separate da spazi, tabulazioni,
//! virgole o punti e virgola; colonne in più (fase) ignorate; righe con testo ignorate.

use crate::t;
use std::fmt;

/// Punti minimi perché un file sia preso per una calibrazione (come RoomCurve).
pub const MIN_POINTS: usize = 10;

/// File di calibrazione letto.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicCal {
    /// (frequenza in Hz, correzione in dB), in ordine di frequenza.
    pub pts: Vec<(f64, f64)>,
    /// Sensibilità ("Sens Factor", dB), se il file la riporta.
    pub sens: Option<f64>,
    /// Numero di serie ("SERNO"), vuoto se manca.
    pub serial: String,
}

/// File di calibrazione non riconosciuto.
#[derive(Clone, Debug, PartialEq)]
pub enum CalError {
    /// Meno di [`MIN_POINTS`] righe con frequenza e correzione.
    TooFewPoints(usize),
}

impl fmt::Display for CalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CalError::TooFewPoints(n) => f.write_str(&t!(
                "file di calibrazione non riconosciuto: {n} punti validi (ne servono almeno {MIN_POINTS})",
                "calibration file not recognized: {n} valid points (at least {MIN_POINTS} are needed)"
            )),
        }
    }
}

impl std::error::Error for CalError {}

impl MicCal {
    /// Legge un file di calibrazione e lo accetta solo se ha almeno [`MIN_POINTS`] punti.
    pub fn parse(text: &str) -> Result<MicCal, CalError> {
        let c = parse_cal(text);
        if c.pts.len() < MIN_POINTS {
            Err(CalError::TooFewPoints(c.pts.len()))
        } else {
            Ok(c)
        }
    }

    /// Correzione in dB alla frequenza `f` (interpolata in ottave, costante oltre gli estremi).
    pub fn db_at(&self, f: f64) -> f64 {
        interp_log(&self.pts, f)
    }

    /// Livello in dB SPL da un valore efficace in dBFS, se la sensibilità è nota.
    pub fn spl(&self, rms_dbfs: f64) -> Option<f64> {
        self.sens.map(|s| spl_of(rms_dbfs, s))
    }
}

/// Correzione del microfono in dB alla frequenza `f`; 0 senza calibrazione.
pub fn cal_db(cal: Option<&MicCal>, f: f64) -> f64 {
    cal.map_or(0.0, |c| c.db_at(f))
}

/// Correzione del microfono sulla griglia; tutti zeri senza calibrazione.
pub fn cal_on_grid(cal: Option<&MicCal>) -> Vec<f64> {
    crate::grid().iter().map(|&f| cal_db(cal, f)).collect()
}

/// Toglie la correzione del microfono da una curva sulla griglia (in RoomCurve:
/// `mag - interpLog(cal, f)`); senza calibrazione la curva resta com'è.
pub fn apply_cal(mag: &[f64], cal: Option<&MicCal>) -> Vec<f64> {
    match cal {
        None => mag.to_vec(),
        Some(c) => mag.iter().zip(crate::grid()).map(|(m, &f)| m - c.db_at(f)).collect(),
    }
}

/// Livello in dB SPL da un valore efficace in dBFS e dalla sensibilità del microfono
/// (dBFS a 94 dB SPL).
pub fn spl_of(rms_dbfs: f64, sens: f64) -> f64 {
    rms_dbfs - sens + 94.0
}

/// Interpolazione lineare in ottave fra i punti (`interpLog`): costante oltre gli estremi,
/// 0 senza punti. `pts` deve essere in ordine di frequenza.
pub fn interp_log(pts: &[(f64, f64)], f: f64) -> f64 {
    let Some((first, last)) = pts.first().zip(pts.last()) else {
        return 0.0;
    };
    if f <= first.0 {
        return first.1;
    }
    if f >= last.0 {
        return last.1;
    }
    let (mut lo, mut hi) = (0, pts.len() - 1);
    while hi - lo > 1 {
        let m = (lo + hi) >> 1;
        if pts[m].0 <= f {
            lo = m;
        } else {
            hi = m;
        }
    }
    let t = (f.log2() - pts[lo].0.log2()) / (pts[hi].0.log2() - pts[lo].0.log2());
    pts[lo].1 + t * (pts[hi].1 - pts[lo].1)
}

/// Lettura di un file di calibrazione (`parseCal`), senza controllare quanti punti ha.
/// Riproduce le espressioni regolari di RoomCurve:
/// - sensibilità: `/Sens\s*Factor\s*=\s*([-\d.]+)/i` (vale l'ultima trovata);
/// - serie: `/SERNO:\s*(\S+)/i`, senza `"` e `,`;
/// - dati: `/^\s*([\d.]+(?:e[-+]?\d+)?)[\s,;]+([-\d.]+(?:e[-+]?\d+)?)/i`, solo se la riga, tolti
///   gli esponenti, non ha altre lettere che `e`; frequenza > 0 e correzione finita.
pub fn parse_cal(text: &str) -> MicCal {
    let mut c = MicCal::default();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let ch: Vec<char> = line.chars().collect();
        if let Some(s) = find_sens(&ch) {
            c.sens = Some(s);
        }
        if let Some(s) = find_serno(&ch) {
            c.serial = s;
        }
        if let Some((f, d)) = data_line(&ch)
            && !has_letters(&ch)
            && f > 0.0
            && d.is_finite()
        {
            c.pts.push((f, d));
        }
    }
    // ordinamento stabile come Array.prototype.sort (a parità di frequenza resta l'ordine del file)
    c.pts
        .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    c
}

/// `\s` di JavaScript: spazi Unicode più il BOM (U+FEFF), che `char::is_whitespace` esclude.
fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

fn skip_spaces(ch: &[char], mut i: usize) -> usize {
    while i < ch.len() && js_space(ch[i]) {
        i += 1;
    }
    i
}

/// `word` (minuscolo ASCII) a partire da `i`, senza distinguere maiuscole: indice dopo la parola.
fn word_at(ch: &[char], i: usize, word: &str) -> Option<usize> {
    let n = word.chars().count();
    (i + n <= ch.len()
        && ch[i..i + n]
            .iter()
            .zip(word.chars())
            .all(|(a, b)| a.to_ascii_lowercase() == b))
    .then_some(i + n)
}

/// Il più lungo tratto di caratteri che rispettano `ok` da `i`: indice di fine.
fn run(ch: &[char], i: usize, ok: impl Fn(char) -> bool) -> usize {
    let mut j = i;
    while j < ch.len() && ok(ch[j]) {
        j += 1;
    }
    j
}

fn find_sens(ch: &[char]) -> Option<f64> {
    (0..ch.len()).find_map(|i| {
        let j = word_at(ch, i, "sens")?;
        let j = word_at(ch, skip_spaces(ch, j), "factor")?;
        let j = skip_spaces(ch, j);
        if ch.get(j) != Some(&'=') {
            return None;
        }
        let a = skip_spaces(ch, j + 1);
        let b = run(ch, a, |c| c == '-' || c == '.' || c.is_ascii_digit());
        (b > a).then(|| js_parse_float(&ch[a..b]))
    })
}

fn find_serno(ch: &[char]) -> Option<String> {
    (0..ch.len()).find_map(|i| {
        let j = word_at(ch, i, "serno:")?;
        let a = skip_spaces(ch, j);
        let b = run(ch, a, |c| !js_space(c));
        (b > a).then(|| ch[a..b].iter().filter(|&&c| c != '"' && c != ',').collect())
    })
}

/// Esponente `e[-+]?\d+` (maiuscole o minuscole) da `i`: indice dopo, o `i` se non c'è.
fn exponent(ch: &[char], i: usize) -> usize {
    if !matches!(ch.get(i), Some('e' | 'E')) {
        return i;
    }
    let mut j = i + 1;
    if matches!(ch.get(j), Some('-' | '+')) {
        j += 1;
    }
    let k = run(ch, j, |c| c.is_ascii_digit());
    if k > j { k } else { i }
}

fn data_line(ch: &[char]) -> Option<(f64, f64)> {
    let a = skip_spaces(ch, 0);
    let b = run(ch, a, |c| c == '.' || c.is_ascii_digit());
    if b == a {
        return None;
    }
    let b = exponent(ch, b);
    let s = run(ch, b, |c| js_space(c) || c == ',' || c == ';');
    if s == b {
        return None;
    }
    let e = run(ch, s, |c| c == '-' || c == '.' || c.is_ascii_digit());
    if e == s {
        return None;
    }
    let e = exponent(ch, e);
    Some((js_parse_float(&ch[a..b]), js_parse_float(&ch[s..e])))
}

/// Dopo aver tolto `e[-+]?\d` (gli esponenti), restano lettere ASCII diverse da `e`?
fn has_letters(ch: &[char]) -> bool {
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        if c == 'e' || c == 'E' {
            let mut j = i + 1;
            if matches!(ch.get(j), Some('-' | '+')) {
                j += 1;
            }
            if ch.get(j).is_some_and(|d| d.is_ascii_digit()) {
                i = j + 1;
                continue;
            }
        } else if c.is_ascii_alphabetic() {
            return true;
        }
        i += 1;
    }
    false
}

/// `parseFloat` di JavaScript sul testo già isolato: il più lungo prefisso che sia un numero
/// decimale (segno, cifre, punto, esponente); NaN se non ce n'è. Qui il testo arriva dalle
/// espressioni sopra, quindi niente spazi iniziali né `Infinity`.
fn js_parse_float(ch: &[char]) -> f64 {
    let mut i = 0;
    let mut s = String::new();
    if matches!(ch.first(), Some('-' | '+')) {
        if ch[0] == '-' {
            s.push('-');
        }
        i = 1;
    }
    let int_end = run(ch, i, |c| c.is_ascii_digit());
    let int: String = ch[i..int_end].iter().collect();
    let (mut frac, mut j) = (String::new(), int_end);
    if ch.get(j) == Some(&'.') {
        let fe = run(ch, j + 1, |c| c.is_ascii_digit());
        frac = ch[j + 1..fe].iter().collect();
        j = fe;
    }
    if int.is_empty() && frac.is_empty() {
        return f64::NAN;
    }
    s.push_str(if int.is_empty() { "0" } else { &int });
    s.push('.');
    s.push_str(if frac.is_empty() { "0" } else { &frac });
    let k = exponent(ch, j);
    if k > j {
        s.push('e');
        s.extend(ch[j + 1..k].iter().filter(|&&c| c != '+'));
    }
    s.parse().unwrap_or(f64::NAN)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UMIK: &str = "\"Sens Factor =-1.378dB, AGain =18dB, SERNO: 7103946\"\n\
        10.054\t-0.37\n20.0\t-0.2\n100\t0\n1000\t0.0\n5000\t0.5\n10000\t1.2\n15000\t2.0\n\
        18000\t1.5\n19000\t0.0\n20000\t-1.0\n";

    #[test]
    fn file_umik() {
        let c = MicCal::parse(UMIK).unwrap();
        assert_eq!(c.sens, Some(-1.378));
        assert_eq!(c.serial, "7103946");
        assert_eq!(c.pts.len(), 10);
        assert_eq!(c.pts[0], (10.054, -0.37));
        assert!((c.spl(-30.0).unwrap() - 65.378).abs() < 1e-12);
    }

    #[test]
    fn formati_vari() {
        let t = "\u{feff}* REW calibration file\r\n; commento\r\nFreq(Hz) dB Phase\r\n\
                 20,-1.5,0\r\n2.0E+02;  -0.5\r\n2e3 0.25 12.5\r\n.5 9\r\nabc 1\r\n0 3\r\n30 x\r\n";
        let c = parse_cal(t);
        assert_eq!(c.pts, vec![(0.5, 9.0), (20.0, -1.5), (200.0, -0.5), (2000.0, 0.25)]);
        assert_eq!(c.sens, None);
        assert_eq!(c.serial, "");
        assert_eq!(MicCal::parse(t), Err(CalError::TooFewPoints(4)));
    }

    #[test]
    fn bom_e_spazi_davanti() {
        // il BOM per JavaScript è uno spazio: la prima riga resta un dato
        let c = parse_cal("\u{feff}  20 1\n");
        assert_eq!(c.pts, vec![(20.0, 1.0)]);
    }

    #[test]
    fn numeri_come_parse_float() {
        let p = |s: &str| js_parse_float(&s.chars().collect::<Vec<_>>());
        assert_eq!(p("1.2.3"), 1.2);
        assert_eq!(p("-.5"), -0.5);
        assert_eq!(p("5."), 5.0);
        assert_eq!(p("1e3"), 1000.0);
        assert_eq!(p("1.5E-2"), 0.015);
        assert!(p("-").is_nan() && p(".").is_nan() && p("--1").is_nan());
        assert_eq!(p("3-4"), 3.0);
    }

    #[test]
    fn interpolazione() {
        let pts = [(100.0, 0.0), (400.0, 2.0), (1600.0, -2.0)];
        assert_eq!(interp_log(&[], 1000.0), 0.0);
        assert_eq!(interp_log(&pts, 10.0), 0.0);
        assert_eq!(interp_log(&pts, 20000.0), -2.0);
        assert!((interp_log(&pts, 200.0) - 1.0).abs() < 1e-12); // a metà in ottave
        assert!((interp_log(&pts, 800.0) - 0.0).abs() < 1e-12);
        assert_eq!(interp_log(&pts, 400.0), 2.0);
    }

    #[test]
    fn senza_calibrazione() {
        assert_eq!(cal_db(None, 1000.0), 0.0);
        assert!(cal_on_grid(None).iter().all(|&v| v == 0.0));
        let m: Vec<f64> = crate::grid().iter().map(|f| f.log10()).collect();
        assert_eq!(apply_cal(&m, None), m);
        let c = MicCal::parse(UMIK).unwrap();
        let k = crate::grid().iter().position(|&f| f >= 10000.0).unwrap();
        assert!((apply_cal(&m, Some(&c))[k] - (m[k] - c.db_at(crate::grid()[k]))).abs() < 1e-15);
        // calibrazione senza sensibilità: niente livello assoluto
        let mut c2 = c.clone();
        c2.sens = None;
        assert_eq!(c2.spl(-30.0), None);
    }
}
