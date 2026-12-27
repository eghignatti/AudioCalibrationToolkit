//! Lingua dei messaggi: italiano o inglese.
//!
//! I testi stanno in coppia dove si usano, prima l'italiano e poi l'inglese:
//!
//! ```
//! use act_core::{lingua::Testo, t, tr};
//! const AIUTO: Testo = Testo("Ferma la misura", "Stop the measurement");
//! let n = 3;
//! assert_eq!(tr!("chiuso", "closed"), "chiuso");        // testo fisso
//! assert_eq!(t!("{n} punti", "{n} points"), "3 punti"); // come format!
//! assert_eq!(AIUTO.s(), "Ferma la misura");
//! ```
//!
//! Finché il programma non chiama [`set`] o [`init`] i testi sono in italiano (così nelle prove).
//! Non si traducono i dati: chiavi e valori dei file, nomi dei nodi, opzioni della riga di comando.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lingua {
    It,
    En,
}

/// Variabile che decide la lingua (`it` o `en`): la finestra la passa ai programmi che avvia.
pub const ENV: &str = "ACT_LANG";

static ENGLISH: AtomicBool = AtomicBool::new(false);

impl Lingua {
    /// Da un codice come `it`, `it_IT.UTF-8`, `en`: italiano se è italiano, altrimenti inglese.
    pub fn from_code(code: &str) -> Lingua {
        let c = code.split(['_', '-', '.', '@', ':']).next().unwrap_or("");
        if c.eq_ignore_ascii_case("it") {
            Lingua::It
        } else {
            Lingua::En
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Lingua::It => "it",
            Lingua::En => "en",
        }
    }

    /// Quella del sistema: italiano se il sistema è in italiano, altrimenti inglese.
    pub fn system() -> Lingua {
        from_vars(|k| std::env::var(k).ok())
    }
}

/// Le stesse variabili, e nello stesso ordine, di gettext.
fn from_vars(var: impl Fn(&str) -> Option<String>) -> Lingua {
    let get = |k: &str| var(k).filter(|v| !v.is_empty());
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(get);
    let Some(locale) = locale else { return Lingua::En };
    // `LANGUAGE` (elenco di preferenze) vale solo se la lingua del sistema non è "C"
    if matches!(locale.split('.').next(), Some("C" | "POSIX")) {
        return Lingua::En;
    }
    Lingua::from_code(&get("LANGUAGE").unwrap_or(locale))
}

/// Lingua di partenza di un programma: [`ENV`] se c'è, altrimenti quella del sistema.
pub fn init() {
    let l = std::env::var(ENV).ok().filter(|v| !v.is_empty());
    set(l.map_or_else(Lingua::system, |v| Lingua::from_code(&v)));
}

pub fn set(l: Lingua) {
    ENGLISH.store(l == Lingua::En, Ordering::Relaxed);
}

pub fn get() -> Lingua {
    if ENGLISH.load(Ordering::Relaxed) {
        Lingua::En
    } else {
        Lingua::It
    }
}

/// Testo fisso nelle due lingue (italiano, inglese), per le costanti.
#[derive(Clone, Copy, Debug)]
pub struct Testo(pub &'static str, pub &'static str);

impl Testo {
    pub fn s(self) -> &'static str {
        match get() {
            Lingua::It => self.0,
            Lingua::En => self.1,
        }
    }
}

impl std::fmt::Display for Testo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.s())
    }
}

/// Testo fisso: `tr!("italiano", "english")`, `&'static str`.
#[macro_export]
macro_rules! tr {
    ($it:expr, $en:expr $(,)?) => {
        $crate::lingua::Testo($it, $en).s()
    };
}

/// Come `format!`, con i due testi: `t!("{n} punti", "{n} points")`. Gli argomenti dopo i testi
/// valgono per entrambi.
#[macro_export]
macro_rules! t {
    ($it:literal, $en:literal $(, $($arg:tt)*)?) => {
        match $crate::lingua::get() {
            $crate::lingua::Lingua::It => format!($it $(, $($arg)*)?),
            $crate::lingua::Lingua::En => format!($en $(, $($arg)*)?),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lingua_del_sistema() {
        let l = |v: &[(&str, &str)]| from_vars(|k| v.iter().find(|x| x.0 == k).map(|x| x.1.to_string()));
        assert_eq!(l(&[("LANG", "it_IT.UTF-8")]), Lingua::It);
        assert_eq!(l(&[("LANG", "it_CH.UTF-8")]), Lingua::It);
        assert_eq!(l(&[("LANG", "de_DE.UTF-8")]), Lingua::En);
        assert_eq!(l(&[]), Lingua::En);
        assert_eq!(
            l(&[("LANG", "it_IT.UTF-8"), ("LC_MESSAGES", "en_US.UTF-8")]),
            Lingua::En
        );
        assert_eq!(l(&[("LANG", "it_IT.UTF-8"), ("LC_ALL", "C.UTF-8")]), Lingua::En);
        assert_eq!(l(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "it:en")]), Lingua::It);
        assert_eq!(l(&[("LANG", "it_IT.UTF-8"), ("LANGUAGE", "")]), Lingua::It);
    }

    #[test]
    fn testi() {
        let (n, x) = (3, 1.25);
        assert_eq!(t!("{n} punti, {:.1} dB", "{n} points, {:.1} dB", x), "3 punti, 1.2 dB");
        assert_eq!(tr!("sì", "yes"), "sì");
    }
}
