//! Confronto del gemello di Drizza (`act_core::drizza`) con il codice originale di Drizza
//! (`DrizzaCommon.cpp` compilato con JUCE 8.0.10). Un programma di riferimento scrive
//! `out.json`: bande, Q, quantità, rumore atteso, campane,
//! aumento massimo, e i profili che Drizza calcola da rumore marrone passato per stanze note (più
//! giri, rumore diverso ogni volta). `ACT_DRIZZA_REF` indica il file, `ACT_PUNTI` la cartella dei
//! punti misurati usati per due delle stanze. Se ne manca uno la prova si salta con un avviso.

use act_core::drizza::{self, BANDS, Channel};
use act_core::filters::{Filter, Kind, peq_response};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Riferimento e cartella dei punti.
fn load() -> Option<(Value, PathBuf)> {
    let (Some(p), Some(points)) = (std::env::var_os("ACT_DRIZZA_REF"), std::env::var_os("ACT_PUNTI")) else {
        eprintln!("AVVISO: ACT_DRIZZA_REF o ACT_PUNTI non indicati: confronto con Drizza saltato");
        return None;
    };
    let text = std::fs::read_to_string(p).unwrap();
    Some((serde_json::from_str(&text).unwrap(), points.into()))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn rbj(fr: f64, q: f64, g: f64) -> Filter {
    Filter {
        on: true,
        kind: Kind::PeakingRbj,
        f: fr,
        q,
        g,
    }
}

/// Risposta all'impulso (WAV float) → potenza |H(f)|² alla frequenza f.
fn ir_power(path: &Path, fs: f64) -> impl Fn(f64) -> f64 + use<> {
    let r = hound::WavReader::open(path).unwrap();
    let h: Vec<f64> = r.into_samples::<f32>().map(|x| x.unwrap() as f64).collect();
    move |fr: f64| {
        let w = 2.0 * std::f64::consts::PI * fr / fs;
        let (mut re, mut im) = (0.0, 0.0);
        for (n, x) in h.iter().enumerate() {
            re += x * (w * n as f64).cos();
            im -= x * (w * n as f64).sin();
        }
        re * re + im * im
    }
}

/// Caso di prova: nome, potenza |H(f)|², tolleranza (dB efficaci).
type Case<'a> = (&'a str, Box<dyn Fn(f64) -> f64 + 'a>, f64);

/// Media e deviazione standard fra i giri di Drizza, per banda.
fn runs(v: &Value) -> ([f64; BANDS], [f64; BANDS], f64) {
    let list = v.as_array().unwrap();
    let n = list.len() as f64;
    let mut mean = [0.0; BANDS];
    let mut sq = [0.0; BANDS];
    let mut auto = 0.0;
    for r in list {
        for (i, g) in r["gains"].as_array().unwrap().iter().enumerate() {
            mean[i] += f(g) / n;
            sq[i] += f(g) * f(g) / n;
        }
        auto += f(&r["auto"]) / n;
    }
    let sd = std::array::from_fn(|i| (sq[i] - mean[i] * mean[i]).max(0.0).sqrt());
    (mean, sd, auto)
}

#[test]
fn confronto_con_drizza() {
    let Some((d, points)) = load() else { return };
    let fs = 48000.0;
    // blocchi
    let fr = drizza::band_freqs();
    for (a, b) in fr.iter().zip(d["freqs"].as_array().unwrap()) {
        assert!((a - f(b)).abs() / a < 1e-9, "banda {a} / {}", f(b));
    }
    assert!((drizza::band_q() - f(&d["q"])).abs() < 1e-6);
    for p in d["amount"].as_array().unwrap() {
        let (pc, s) = (f(&p[0]), f(&p[1]));
        assert!((drizza::amount_scale(pc) - s).abs() < 1e-6, "quantità {pc}: {s}");
    }
    let mut worst = 0.0f64;
    for p in d["brown"].as_array().unwrap() {
        worst = worst.max((drizza::brown_db(f(&p[0]), fs) - f(&p[1])).abs());
    }
    // JUCE calcola i coefficienti del passa-alto a 25 Hz in float: fino a 0,016 dB vicino al taglio
    // (lo spettro del rumore pesa solo le sonde dentro una banda: non conta)
    assert!(worst < 0.03, "rumore atteso: scarto {worst} dB");
    let gs = [
        -10.0, 6.0, -3.0, 12.0, -24.0, 2.0, 0.0, -5.0, 8.0, 1.0, -2.0, 4.0, -7.0, 3.0, 9.0, -1.0,
    ];
    let eq = drizza::filters(&gs, 1.0, fs);
    // JUCE calcola i coefficienti delle campane in float: sotto ~45 Hz (campane a 25–40 Hz, Q 2,26)
    // la precisione non basta e le campane di Drizza escono un poco spostate, fino a 0,17 dB
    // (verificato anche con l'RBJ esatto in Python). ACT resta esatto.
    let (mut lo, mut hi) = (0.0f64, 0.0f64);
    for p in d["peak"].as_array().unwrap() {
        let x = f(&p[0]);
        let e = (peq_response(&eq, &[x], fs)[0] - f(&p[1])).abs();
        if x < 45.0 { lo = lo.max(e) } else { hi = hi.max(e) }
    }
    eprintln!("campane: scarto massimo {lo:.3} dB sotto 45 Hz, {hi:.3} dB sopra");
    assert!(lo < 0.25 && hi < 0.05, "campane: scarto {lo} / {hi} dB");
    let pb = drizza::peak_boost_db(&gs, fs);
    assert!(
        (pb - f(&d["peak_boost"])).abs() < 0.05,
        "aumento massimo {pb} / {}",
        f(&d["peak_boost"])
    );

    // analisi: valore atteso del gemello contro la media dei giri di Drizza
    let room_l = [rbj(60.0, 0.7, 6.0), rbj(2000.0, 1.0, -8.0), rbj(10000.0, 0.8, 4.0)];
    let room_r = [rbj(120.0, 0.9, -5.0), rbj(800.0, 0.6, 3.0), rbj(6000.0, 1.2, -4.0)];
    let pw = |fl: &[Filter], x: f64| 10f64.powf(peq_response(fl, &[x], fs)[0] / 10.0);
    let irl = ir_power(&points.join("p1/ir_FL.wav"), fs);
    let irr = ir_power(&points.join("p1/ir_FR.wav"), fs);
    let cases: [Case; 3] = [
        ("stanza finta, L+R", Box::new(|x| pw(&room_l, x) + pw(&room_r, x)), 0.35),
        ("risposta vera di FL", Box::new(&irl), 1.0),
        ("risposte vere FL+FR", Box::new(|x| irl(x) + irr(x)), 1.0),
    ];
    for (i, (name, power, tol)) in cases.into_iter().enumerate() {
        let twin = Channel::new(power, fs);
        let (mean, sd, auto) = runs(&d[format!("analisi{i}")]);
        let n = d[format!("analisi{i}")].as_array().unwrap().len() as f64;
        let diff: Vec<f64> = (0..BANDS).map(|b| twin.gains[b] - mean[b]).collect();
        let max = diff.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let rms = (diff.iter().map(|x| x * x).sum::<f64>() / BANDS as f64).sqrt();
        let sd_mean = sd.iter().sum::<f64>() / BANDS as f64;
        eprintln!(
            "{name}: gemello − media di {n} giri di Drizza: max {max:.2} dB, efficace {rms:.2} dB; \
             variazione di Drizza fra un giro e l'altro (dev. st. media) {sd_mean:.2} dB; \
             guadagno automatico {:.2} / {auto:.2} dB",
            twin.auto_gain_db
        );
        eprintln!(
            "  gemello {:?}\n  Drizza  {:?}",
            twin.gains.map(|x| (x * 10.0).round() / 10.0),
            mean.map(|x| (x * 10.0).round() / 10.0)
        );
        // la media di n giri ha un errore casuale di circa sd/√n
        assert!(rms < tol, "{name}: scarto efficace {rms} dB");
    }
}
