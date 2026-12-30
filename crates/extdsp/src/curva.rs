//! Risposta di un'uscita del DSP (tagli, PEQ e guadagno), per il grafico.
//!
//! È una stima: il produttore non documenta i suoi filtri. I tagli sono i prototipi analogici di
//! `act_core::subfit`, le bande PEQ le formule consuete; i passa-tutto cambiano solo la fase.

use crate::config::{Band, Output, PeqType};
use crate::proto::FS;
use act_core::filters::{Filter, Kind, peq_response};
use act_core::subfit::XoFilter;

/// Il filtro di una banda (None se è un passa-tutto o un tipo sconosciuto).
pub fn band_filter(b: &Band) -> Option<Filter> {
    let kind = match b.kind? {
        PeqType::Peak => Kind::PeakingRbj,
        PeqType::LowShelf => Kind::LowShelf,
        PeqType::HighShelf => Kind::HighShelf,
        PeqType::LowPass => Kind::LowPass,
        PeqType::HighPass => Kind::HighPass,
        PeqType::AllPass1 | PeqType::AllPass2 => return None,
    };
    Some(Filter {
        on: true,
        kind,
        f: b.hz(),
        q: b.q(),
        g: b.gain_db(),
    })
}

/// Modulo in dB alle frequenze `f`, guadagno dell'uscita compreso.
pub fn response_db(o: &Output, f: &[f64]) -> Vec<f64> {
    let bands: Vec<Filter> = o.peq.iter().filter(|b| b.effective()).filter_map(band_filter).collect();
    let peq = peq_response(&bands, f, FS);
    let xo = |x: &crate::config::Xover| x.slope.family().and_then(|(fam, n)| XoFilter::new(fam, n, x.hz()));
    let (hp, lp) = (xo(&o.hpf), xo(&o.lpf));
    f.iter()
        .zip(peq)
        .map(|(&f, p)| {
            let h = hp.map_or(1.0, |x| x.highpass(f).norm()) * lp.map_or(1.0, |x| x.lowpass(f).norm());
            p + 20.0 * h.max(1e-12).log10() + o.gain_db()
        })
        .collect()
}
