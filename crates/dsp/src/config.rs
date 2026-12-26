//! Dalla calibrazione calcolata (`act_core::compute`) alla configurazione del grafo.

use crate::graph::{BassConfig, ChannelConfig, GraphConfig};
use act_core::compute::{Calibration, Settings};
use act_core::filters::peq_response;
use act_core::layout::{Ch, Crossover, MAX_CH, UpStyle, matrices};

/// Configurazione del grafo per una calibrazione: ingressi nell'ordine dei canali 7.1 (L R C
/// LFE Ls Rs Lr Rr; una sorgente stereo usa solo i primi due), uscite = canali dell'impianto.
/// Matrice di riduzione/passaggio di RoomCurve, gestione dei bassi se attiva, livello,
/// polarità, ritardo ed EQ di ogni canale calcolati. I canali non calibrati passano così come
/// sono.
pub fn graph_config(cal: &Calibration, s: &Settings) -> GraphConfig {
    let chans = s.layout.channels();
    let (pass, _) = matrices(s.layout, UpStyle::Full, s.bm.no_sub);
    let matrix = chans.iter().map(|c| pass[c.index()][..MAX_CH].to_vec()).collect();
    let channels = chans
        .iter()
        .map(|&c| match cal.channel(c) {
            Some(r) => ChannelConfig {
                gain_db: r.trim_db,
                invert: r.invert,
                mute: false,
                delay_ms: r.delay_ms,
                filters: r.filters.clone(),
                fir: None,
            },
            None => ChannelConfig {
                mute: c.is_sub() && s.bm.no_sub,
                ..Default::default()
            },
        })
        .collect();
    let bass = s.bm.active(s.layout).then(|| BassConfig {
        sub: chans.iter().position(|c| *c == Ch::Lfe).unwrap(),
        xover: chans
            .iter()
            .map(|&c| {
                if let Crossover::Hz(f) = s.bm.xover_for(c, s.layout) {
                    Some(f)
                } else {
                    None
                }
            })
            .collect(),
        sub_gain_db: s.bm.sub_gain_db,
        lfe_lpf: s.bm.lfe_lpf,
    });
    GraphConfig {
        fs: s.fs,
        matrix,
        bass,
        channels,
        fractional_delay: true,
        fir_block: 1024,
    }
}

/// Margine automatico contro la saturazione (`headroomDb` di RoomCurve): il punto più alto
/// sopra 0 dB di livello + EQ (+ FIR) delle casse principali, a passi di 0,5 dB, al più 6 dB
/// (oltre, i picchi rari li prende il limitatore). Il sub non conta: spesso ha un livello alto
/// voluto (+10 dB) e il suo limitatore basta. Da togliere al volume generale.
pub fn headroom_db(cfg: &GraphConfig) -> f64 {
    let mut freqs = Vec::new();
    let mut f = 20.0;
    while f <= 20001.0 {
        freqs.push(f);
        f *= 2f64.powf(1.0 / 6.0);
    }
    let sub = cfg.bass.as_ref().map(|b| b.sub);
    let mut top = 0.0f64;
    for (k, c) in cfg.channels.iter().enumerate() {
        if c.mute || Some(k) == sub {
            continue;
        }
        let eq = peq_response(&c.filters, &freqs, cfg.fs);
        let fir: Option<Vec<f64>> = c.fir.as_ref().map(|h| {
            freqs
                .iter()
                .map(|&f| {
                    let w = 2.0 * std::f64::consts::PI * f / cfg.fs;
                    let (mut re, mut im) = (0.0, 0.0);
                    for (n, x) in h.iter().enumerate() {
                        if *x != 0.0 {
                            re += *x as f64 * (w * n as f64).cos();
                            im -= *x as f64 * (w * n as f64).sin();
                        }
                    }
                    10.0 * (re * re + im * im + 1e-30).log10()
                })
                .collect()
        });
        for (i, e) in eq.iter().enumerate() {
            top = top.max(c.gain_db + e + fir.as_ref().map_or(0.0, |v| v[i]));
        }
    }
    ((top * 2.0).ceil() / 2.0).min(6.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::compute::{ChannelMeas, Position, compute};
    use act_core::filters::Filter;
    use act_core::grid;
    use act_core::layout::Layout;

    fn meas(gain: f64, arrival: f64) -> ChannelMeas {
        let mag = peq_response(&[Filter::peak(60.0, 5.0, 8.0)], grid(), 48000.0)
            .iter()
            .map(|v| v + gain)
            .collect::<Vec<_>>();
        let (re, im) = grid()
            .iter()
            .zip(&mag)
            .map(|(&f, m)| {
                let a = 10f64.powf(m / 20.0);
                let ph = -2.0 * std::f64::consts::PI * f * arrival;
                (a * ph.cos(), a * ph.sin())
            })
            .unzip();
        ChannelMeas {
            mag,
            re,
            im,
            arrival: Some(arrival),
            snr: 40.0,
            ir: None,
            noise: Vec::new(),
        }
    }

    #[test]
    fn da_calibrazione_a_grafo() {
        let mut p = Position::default();
        p.set(Ch::L, meas(1.0, 0.010));
        p.set(Ch::R, meas(-1.0, 0.009));
        p.set(Ch::Lfe, meas(10.0, 0.012));
        let s = Settings {
            layout: Layout::Stereo1,
            ..Default::default()
        };
        let cal = compute(&[Some(p)], &s).unwrap();
        let g = graph_config(&cal, &s);
        assert_eq!(g.outputs(), 3);
        assert_eq!(g.inputs(), 8);
        // 2.1: L riceve L, C e surround ridotti; LFE va al sub
        assert!(g.matrix[0][0] > 0.7 && g.matrix[2][3] == 1.0);
        let b = g.bass.as_ref().unwrap();
        assert_eq!((b.sub, b.xover.clone()), (2, vec![Some(80.0), Some(80.0), None]));
        let r = cal.channel(Ch::R).unwrap();
        assert_eq!((g.channels[1].gain_db, g.channels[1].delay_ms), (r.trim_db, r.delay_ms));
        assert_eq!(g.channels[0].filters, cal.channel(Ch::L).unwrap().filters);
        // il grafo si costruisce e gira
        let mut graph = crate::Graph::new(48000.0, 3, 256, Some(Default::default()));
        graph.install(Box::new(crate::Core::new(&g, 256)));
        let x = vec![0.1f32; 1000];
        let ins: Vec<&[f32]> = (0..8).map(|_| &x[..]).collect();
        let mut o = vec![vec![0f32; 1000]; 3];
        let mut outs: Vec<&mut [f32]> = o.iter_mut().map(|v| &mut v[..]).collect();
        graph.process(&ins, &mut outs);
    }

    #[test]
    fn margine() {
        let mut g = GraphConfig::passthrough(48000.0, 2);
        assert_eq!(headroom_db(&g), 0.0);
        g.channels[0].filters = vec![Filter::peak(1000.0, 1.0, 2.2)];
        assert_eq!(headroom_db(&g), 2.5);
        g.channels[1].gain_db = 9.0;
        assert_eq!(headroom_db(&g), 6.0);
        // FIR con guadagno 2 (+6 dB)
        let mut g = GraphConfig::passthrough(48000.0, 1);
        g.channels[0].fir = Some(vec![2.0]);
        assert_eq!(headroom_db(&g), 6.0);
    }
}
