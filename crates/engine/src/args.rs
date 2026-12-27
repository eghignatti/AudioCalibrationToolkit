//! Lettura delle opzioni della riga di comando, uguale per tutti i comandi di `act-engine`.

use act_core::t;
use std::fmt::Display;
use std::ops::RangeInclusive;
use std::str::FromStr;

pub struct Args {
    it: std::vec::IntoIter<String>,
    key: String,
}

impl Args {
    pub fn new(v: Vec<String>) -> Args {
        Args {
            it: v.into_iter(),
            key: String::new(),
        }
    }

    /// Opzione successiva.
    pub fn key(&mut self) -> Option<String> {
        self.key = self.it.next()?;
        Some(self.key.clone())
    }

    /// Valore dell'opzione appena letta.
    pub fn val(&mut self) -> Result<String, String> {
        self.it
            .next()
            .ok_or(t!("manca il valore di {}", "missing value for {}", self.key))
    }

    /// Valore numerico.
    pub fn num<T: FromStr>(&mut self) -> Result<T, String> {
        let v = self.val()?;
        v.parse()
            .map_err(|_| t!("{}: numero non valido: {v}", "{}: invalid number: {v}", self.key))
    }

    /// Valore numerico entro i limiti.
    pub fn num_in<T: FromStr + PartialOrd + Display>(&mut self, r: RangeInclusive<T>) -> Result<T, String> {
        let x = self.num()?;
        if r.contains(&x) {
            Ok(x)
        } else {
            Err(t!("{}: da {} a {}", "{}: from {} to {}", self.key, r.start(), r.end()))
        }
    }

    /// Valore scelto fra nomi: `f` lo riconosce, `names` li elenca per il messaggio.
    pub fn one_of<T>(&mut self, f: impl Fn(&str) -> Option<T>, names: &str) -> Result<T, String> {
        let v = self.val()?;
        f(&v).ok_or(format!("{} «{v}»: {names}", self.key))
    }

    /// Elenco separato da virgole.
    pub fn list(&mut self) -> Result<Vec<String>, String> {
        Ok(self.val()?.split(',').map(|s| s.trim().to_string()).collect())
    }

    /// Errore per un'opzione che non c'è.
    pub fn unknown<T>(&self, usage: &str) -> Result<T, String> {
        Err(t!(
            "opzione sconosciuta: {}\n\n{usage}",
            "unknown option: {}\n\n{usage}",
            self.key
        ))
    }
}

/// Zona di frequenze `LO-HI` (Hz); un lato vuoto o `auto` = trovato dalle misure.
pub fn range(s: &str) -> Result<(Option<f64>, Option<f64>), String> {
    if s == "auto" {
        return Ok((None, None));
    }
    let bad = || {
        t!(
            "zona non valida: {s} (es. 30-20000, 30-, auto)",
            "invalid range: {s} (e.g. 30-20000, 30-, auto)"
        )
    };
    let (lo, hi) = s.split_once('-').ok_or_else(bad)?;
    let num = |x: &str| match x.trim() {
        "" => Ok(None),
        x => x.parse::<f64>().ok().filter(|f| *f > 0.0).map(Some).ok_or_else(bad),
    };
    let r = (num(lo)?, num(hi)?);
    if matches!(r, (Some(a), Some(b)) if a >= b) {
        return Err(bad());
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opzioni_e_zone() {
        let v = |s: &str| Args::new(s.split(' ').map(String::from).collect());
        let mut a = v("--n 7 --x 99 --l a,b --fine");
        assert_eq!(a.key().unwrap(), "--n");
        assert_eq!(a.num_in(1..=10).unwrap(), 7);
        a.key();
        assert!(a.num_in(1.0..=10.0).unwrap_err().starts_with("--x"));
        a.key();
        assert_eq!(a.list().unwrap(), ["a", "b"]);
        a.key();
        assert!(a.val().is_err() && a.key().is_none());
        assert_eq!(range("30-").unwrap(), (Some(30.0), None));
        assert_eq!(range("30-20000").unwrap(), (Some(30.0), Some(20000.0)));
        assert_eq!(range("auto").unwrap(), (None, None));
        assert!(range("300-20").is_err() && range("x").is_err() && range("a-b").is_err());
    }
}
