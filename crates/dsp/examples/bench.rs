//! Prova di velocità: `cargo run --release -p act-dsp --example bench`.
//! 7.1 con 12 campane per canale, gestione dei bassi, limitatore e (facoltativo) FIR.

use act_core::filters::Filter;
use act_dsp::{BassConfig, Core, Graph, GraphConfig, LimiterConfig};
use std::time::Instant;

fn main() {
    let fs = 48000.0;
    let ch = 8;
    let block = 256;
    for fir in [None, Some(65536usize)] {
        let mut cfg = GraphConfig::passthrough(fs, ch);
        cfg.bass = Some(BassConfig {
            sub: 3,
            xover: vec![Some(80.0); ch],
            sub_gain_db: -10.0,
            lfe_lpf: 120.0,
        });
        for (k, c) in cfg.channels.iter_mut().enumerate() {
            c.delay_ms = 1.37 * k as f64;
            c.filters = (0..12)
                .map(|i| Filter::peak(30.0 * 1.6f64.powi(i), 4.0, -3.0))
                .collect();
            if let Some(n) = fir.filter(|_| k < 2) {
                c.fir = Some(
                    (0..n)
                        .map(|i| (-(i as f32) / 3000.0).exp() * if i % 2 == 0 { 0.01 } else { -0.01 })
                        .collect(),
                );
            }
        }
        let mut g = Graph::new(fs, ch, block, Some(LimiterConfig::default()));
        g.install(Box::new(Core::new(&cfg, block)));
        let secs = 20.0;
        let n = (secs * fs) as usize / block;
        let x: Vec<f32> = (0..block).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        let ins: Vec<&[f32]> = (0..ch).map(|_| &x[..]).collect();
        let mut o = vec![vec![0f32; block]; ch];
        let t = Instant::now();
        for _ in 0..n {
            let mut outs: Vec<&mut [f32]> = o.iter_mut().map(|v| &mut v[..]).collect();
            g.process(&ins, &mut outs);
        }
        let el = t.elapsed().as_secs_f64();
        println!(
            "FIR {:?}: {secs} s di audio 7.1 in {el:.3} s ({:.1}× il tempo reale, {:.2}% di un core)",
            fir,
            secs / el,
            100.0 * el / secs
        );
    }
}
