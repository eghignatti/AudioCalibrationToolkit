//! Griglia logaritmica 20 Hz – 20 kHz a 1/48 di ottava (`GRID` di calmath.js).

use std::sync::OnceLock;

/// Frequenze della griglia (479 punti). Calcolate come in JavaScript, moltiplicando
/// ogni volta per 2^(1/48), così coincidono bit per bit con quelle di RoomCurve.
pub fn grid() -> &'static [f64] {
    static G: OnceLock<Vec<f64>> = OnceLock::new();
    G.get_or_init(|| {
        let r = 2f64.powf(1.0 / 48.0);
        let mut v = Vec::new();
        let mut f = 20.0;
        while f <= 20001.0 {
            v.push(f);
            f *= r;
        }
        v
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forma() {
        let g = grid();
        assert_eq!(g.len(), 479);
        assert_eq!(g[0], 20.0);
        assert!((g[48] / 40.0 - 1.0).abs() < 1e-12);
        assert!(*g.last().unwrap() <= 20001.0);
    }
}
