//! Confronto con RoomCurve: stessi ingressi, stessi risultati.
//!
//! I riferimenti (uscite di calmath.js di RoomCurve sulle stesse misure) stanno nella cartella
//! indicata da `ACT_REF`. Senza, la prova viene saltata con un avviso: nascono da misure di una
//! stanza privata, che non stanno nel repo. Li ha chi mantiene il progetto (vedi CONTRIBUTING.md).

use act_core::{F1, F2, deconvolve, grid, make_sweep, onset, response, snr_db};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn ref_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("ACT_REF")?);
    d.join("manifest.json").exists().then_some(d)
}

fn load(dir: &Path, name: &Value) -> Vec<f32> {
    let b = std::fs::read(dir.join(name.as_str().unwrap())).unwrap();
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn nums(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect()
}

/// Massimo scarto assoluto, diviso per `scale`.
fn max_diff(a: &[f32], b: &[f32], scale: f64) -> f64 {
    assert_eq!(a.len(), b.len(), "lunghezze diverse");
    a.iter()
        .zip(b)
        .map(|(x, y)| (*x as f64 - *y as f64).abs())
        .fold(0.0, f64::max)
        / scale
}

/// Confronto di una risposta: modulo in dB dove il livello è significativo
/// (entro 80 dB dal massimo), parte reale e immaginaria rispetto al modulo massimo.
fn check_resp(what: &str, ours: &act_core::Response, js: &Value, tol_db: f64, tol_rel: f64) -> (f64, f64) {
    let (mag, re, im) = (nums(&js["mag"]), nums(&js["re"]), nums(&js["im"]));
    let top = mag.iter().cloned().fold(f64::MIN, f64::max);
    let amax = 10f64.powf(top / 20.0);
    let mut dmag: f64 = 0.0;
    let mut dri: f64 = 0.0;
    for i in 0..mag.len() {
        if mag[i] > top - 80.0 {
            dmag = dmag.max((ours.mag[i] - mag[i]).abs());
        }
        dri = dri.max((ours.re[i] - re[i]).abs().max((ours.im[i] - im[i]).abs()) / amax);
    }
    assert!(dmag < tol_db, "{what}: modulo diverso di {dmag} dB");
    assert!(dri < tol_rel, "{what}: re/im diversi di {dri} (rispetto al massimo)");
    (dmag, dri)
}

#[test]
fn confronto_con_roomcurve() {
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();

    // griglia: identica
    let g = nums(&man["grid"]);
    assert_eq!(g.len(), grid().len(), "griglia: numero di punti");
    let dg = g.iter().zip(grid()).position(|(a, b)| a != b);
    assert!(dg.is_none(), "griglia diversa al punto {dg:?}");

    // sweep: identici (al massimo 1 ulp di f32 per differenze di sin/exp fra le librerie)
    for s in man["sweeps"].as_array().unwrap() {
        let (fs, t) = (s["fs"].as_f64().unwrap(), s["t"].as_f64().unwrap());
        let ours = make_sweep(fs, t, F1, F2);
        let js = load(&dir, &s["file"]);
        let d = max_diff(&ours, &js, 1.0);
        eprintln!("sweep {fs} Hz {t} s: scarto massimo {d:e}");
        assert!(d <= 1.2e-7, "sweep {fs}/{t}: scarto {d}");
    }

    // misure simulate: deconvoluzione, inizio, SNR, risposta
    for m in man["meas"].as_array().unwrap() {
        let fs = m["fs"].as_f64().unwrap();
        let (rec, sw, ir_js) = (load(&dir, &m["rec"]), load(&dir, &m["sweep"]), load(&dir, &m["ir"]));
        let ir = deconvolve(&rec, &sw, fs, F1, F2);
        let amp = m["amp"].as_f64().unwrap();
        let d_ir = max_diff(&ir, &ir_js, amp);
        let o = onset(&ir, fs);
        assert_eq!(o.onset as u64, m["onset"].as_u64().unwrap(), "inizio");
        assert_eq!(o.peak as u64, m["peak"].as_u64().unwrap(), "picco");
        let snr = snr_db(&ir, &o, fs);
        let d_snr = (snr - m["snr"].as_f64().unwrap()).abs();
        let start = m["start"].as_u64().unwrap() as usize;
        // risposta dalla stessa IR di RoomCurve: deve coincidere quasi esattamente
        let (a, b) = check_resp(
            "risposta (IR di RoomCurve)",
            &response(&ir_js, fs, start, 300.0),
            &m["resp"],
            1e-6,
            1e-9,
        );
        // risposta dalla nostra IR: differisce solo per l'arrotondamento a f32 della deconvoluzione
        let (c, d) = check_resp(
            "risposta (IR nostra)",
            &response(&ir, fs, start, 300.0),
            &m["resp"],
            1e-3,
            1e-5,
        );
        eprintln!(
            "misura {fs} Hz: IR scarto {d_ir:.1e} del picco, SNR {snr:.2} dB (scarto {d_snr:.1e}); \
             risposta da IR JS {a:.1e} dB / {b:.1e}, da IR nostra {c:.1e} dB / {d:.1e}"
        );
        assert!(d_ir < 1e-6, "deconvoluzione: scarto {d_ir} del picco");
        assert!(d_snr < 1e-3, "SNR: scarto {d_snr} dB");
    }

    // risposte all'impulso vere
    let mut worst: (f64, f64) = (0.0, 0.0);
    for r in man["real"].as_array().unwrap() {
        let fs = r["fs"].as_f64().unwrap();
        let ir = load(&dir, &r["ir"]);
        let o = onset(&ir, fs);
        let what = format!("IR vera punto {} canale {}", r["pos"], r["ch"]);
        assert_eq!(o.onset as u64, r["onset"].as_u64().unwrap(), "{what}: inizio");
        assert_eq!(o.peak as u64, r["peak"].as_u64().unwrap(), "{what}: picco");
        assert!(
            (snr_db(&ir, &o, fs) - r["snr"].as_f64().unwrap()).abs() < 1e-3,
            "{what}: SNR"
        );
        let (a, b) = check_resp(
            &what,
            &response(&ir, fs, r["start"].as_u64().unwrap() as usize, 300.0),
            &r["resp"],
            1e-6,
            1e-9,
        );
        worst = (worst.0.max(a), worst.1.max(b));
    }
    eprintln!(
        "IR vere ({}): risposta, scarto massimo {:.1e} dB / {:.1e}",
        man["real"].as_array().unwrap().len(),
        worst.0,
        worst.1
    );
}

/// Massimo scarto assoluto fra due curve in dB.
fn curve_diff(what: &str, ours: &[f64], js: &Value) -> f64 {
    let js = nums(js);
    assert_eq!(ours.len(), js.len(), "{what}: lunghezze diverse");
    ours.iter().zip(&js).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
}

#[test]
fn confronto_smussamenti_medie_fdw() {
    use act_core::{average, average_w, band_mean, fdw_delta, fdw_time, main_boost_at, smooth, smooth_hf, spread};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let s = &man["smooth"];
    const TOL: f64 = 1e-9;
    let mut worst = 0f64;
    let mut chk = |what: &str, ours: &[f64], js: &Value| {
        let d = curve_diff(what, ours, js);
        assert!(d < TOL, "{what}: scarto {d} dB");
        worst = worst.max(d);
    };

    let curves: Vec<Vec<f64>> = s["curves"].as_array().unwrap().iter().map(nums).collect();
    let (fracs, bases) = (nums(&s["fracs"]), nums(&s["bases"]));
    for (c, m) in curves.iter().enumerate() {
        for (j, &fr) in fracs.iter().enumerate() {
            chk(&format!("smooth curva {c} 1/{fr}"), &smooth(m, fr), &s["smooth"][c][j]);
        }
        for (j, &b) in bases.iter().enumerate() {
            chk(
                &format!("smoothHF curva {c} base {b}"),
                &smooth_hf(m, b),
                &s["smoothHF"][c][j],
            );
        }
        for (j, band) in s["bands"].as_array().unwrap().iter().enumerate() {
            let (f1, f2) = (band[0].as_f64().unwrap(), band[1].as_f64().unwrap());
            let d = (band_mean(m, f1, f2) - s["bandMean"][c][j].as_f64().unwrap()).abs();
            assert!(d < TOL, "bandMean curva {c} {f1}-{f2}: scarto {d}");
        }
    }
    let g = grid();
    chk(
        "mainBoostAt",
        &g.iter().map(|&f| main_boost_at(f)).collect::<Vec<_>>(),
        &s["mainBoost"],
    );
    chk(
        "fdwTime",
        &g.iter().map(|&f| fdw_time(f)).collect::<Vec<_>>(),
        &s["fdwTime"],
    );

    let list: Vec<&[f64]> = s["avgIdx"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| curves[i.as_u64().unwrap() as usize].as_slice())
        .collect();
    let w = nums(&s["weights"]);
    chk("average (primo ×2)", &average(&list, 2.0), &s["average2"]);
    chk("average (primo ×1,5)", &average(&list, 1.5), &s["average15"]);
    chk("averageW main 0", &average_w(&list, &w, 0), &s["averageW0"]);
    chk("averageW main 3", &average_w(&list, &w, 3), &s["averageW3"]);
    chk(
        "averageW pesi mancanti",
        &average_w(&list, &[1.0, 2.0], 2),
        &s["averageWshort"],
    );
    for (key, frac) in [("spread", 6.0), ("spread3", 3.0)] {
        let (lo, hi) = spread(&list, frac);
        chk(&format!("{key} lo"), &lo, &s[key]["lo"]);
        chk(&format!("{key} hi"), &hi, &s[key]["hi"]);
    }

    // FDW: differenze di arrotondamento delle FFT fra JS e Rust, che nei buchi profondi
    // (dove la differenza fra due curve in dB è grande) si amplificano un poco
    let fs = s["fs"].as_f64().unwrap();
    let mut worst_fdw = 0f64;
    for e in s["fdw"].as_array().unwrap() {
        let ir = load(&dir, &e["ir"]);
        let d = curve_diff("fdwDelta", &fdw_delta(&ir, fs), &e["delta"]);
        assert!(d < 1e-6, "fdwDelta {}: scarto {d} dB", e["ir"]);
        worst_fdw = worst_fdw.max(d);
    }
    eprintln!(
        "smussamenti e medie su {} curve vere: scarto massimo {worst:.1e} dB; FDW su {} IR vere: {worst_fdw:.1e} dB",
        curves.len(),
        s["fdw"].as_array().unwrap().len()
    );
}

#[test]
fn confronto_calibrazione_microfono() {
    use act_core::{interp_log, parse_cal};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let freqs = nums(&man["cal"]["freqs"]);
    let mut worst = 0f64;
    for (n, c) in man["cal"]["cases"].as_array().unwrap().iter().enumerate() {
        let ours = parse_cal(c["text"].as_str().unwrap());
        let pts: Vec<(f64, f64)> = c["pts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
            .collect();
        // numeri letti dal testo: devono coincidere esattamente
        assert_eq!(ours.pts, pts, "caso {n}: punti");
        let sens = match c["sens"].as_str().unwrap() {
            "null" => None,
            s => Some(s.parse::<f64>().unwrap()),
        };
        match (ours.sens, sens) {
            (Some(a), Some(b)) if a.is_nan() && b.is_nan() => {}
            (a, b) => assert_eq!(a, b, "caso {n}: sensibilità"),
        }
        assert_eq!(ours.serial, c["serial"].as_str().unwrap(), "caso {n}: serie");
        let js = nums(&c["interp"]);
        for (i, &f) in freqs.iter().enumerate() {
            let d = (interp_log(&ours.pts, f) - js[i]).abs();
            assert!(d < 1e-12, "caso {n}: interpolazione a {f} Hz, scarto {d}");
            worst = worst.max(d);
        }
    }
    eprintln!(
        "calibrazione: {} file letti come RoomCurve, interpolazione scarto massimo {worst:.1e} dB",
        man["cal"]["cases"].as_array().unwrap().len()
    );
}

fn pts_of(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
        .collect()
}

#[test]
fn confronto_curve_obiettivo() {
    use act_core::{Target, auto_target, target::preset};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let t = &man["target"];
    let freqs = nums(&t["freqs"]);
    let mut worst = 0f64;
    let mut chk = |what: &str, tg: &Target, js: &Value| {
        let js = nums(js);
        for (i, &f) in freqs.iter().enumerate() {
            let d = (tg.at(f) - js[i]).abs();
            assert!(d < 1e-12, "{what} a {f} Hz: scarto {d}");
            worst = worst.max(d);
        }
    };
    for (id, p) in t["ids"]
        .as_array()
        .unwrap()
        .iter()
        .zip(t["presets"].as_array().unwrap())
    {
        let id = id.as_str().unwrap();
        // identificativo sconosciuto: RoomCurve usa "music", ACT la curva piatta (scelta voluta)
        if preset(id).id != id {
            assert_eq!(preset(id).id, "flat", "curva sconosciuta {id}");
            continue;
        }
        assert_eq!(preset(id).pts, pts_of(&p["pts"]).as_slice(), "curva {id}: punti");
        chk(&format!("curva {id}"), &Target::preset(id), &p["vals"]);
    }
    chk(
        "curva personalizzata",
        &Target::resolve("x", Some(&pts_of(&t["custom"]))),
        &t["customVals"],
    );

    for a in t["auto"].as_array().unwrap() {
        let rows: Vec<Vec<f64>> = a["rows"].as_array().unwrap().iter().map(nums).collect();
        let refs: Vec<&[f64]> = rows.iter().map(|r| r.as_slice()).collect();
        let ours = auto_target(&refs);
        let js = pts_of(&a["pts"]);
        assert_eq!(
            ours.pts().len(),
            js.len(),
            "automatica {} {}: numero di punti",
            a["ks"],
            a["db"]
        );
        for (o, j) in ours.pts().iter().zip(&js) {
            assert!(
                o.0 == j.0 && (o.1 - j.1).abs() < 1e-9,
                "automatica {} {}: {o:?} contro {j:?}",
                a["ks"],
                a["db"]
            );
        }
    }
    eprintln!(
        "curve obiettivo: {} predefinite + personalizzata, scarto massimo {worst:.1e} dB; automatica identica in {} casi",
        t["ids"].as_array().unwrap().len(),
        t["auto"].as_array().unwrap().len()
    );
}

#[test]
fn confronto_filtri() {
    use act_core::filters::{Filter, Kind, Side, bw_db, lr4_h, matched_peak, peq_response};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let m = &man["filters"];
    assert!((bw_db() - m["bwdb"].as_f64().unwrap()).abs() < 1e-15, "BW_DB");
    let freqs = nums(&m["freqs"]);
    let (mut wc, mut wh, mut n_matched) = (0f64, 0f64, 0);
    for s in m["specs"].as_array().unwrap() {
        let (ty, f, q, g, fs) = (
            s["type"].as_str().unwrap(),
            s["f"].as_f64().unwrap(),
            s["q"].as_f64().unwrap(),
            s["g"].as_f64().unwrap(),
            s["fs"].as_f64().unwrap(),
        );
        let what = format!("{ty} {f:.1} Hz q {q:.3} {g:.2} dB a {fs}");
        let filt = Filter::from_roomcurve(ty, f, q, g, true).unwrap();
        let c = filt.biquad(fs);
        if filt.kind == Kind::Peaking {
            assert_eq!(
                matched_peak(f, q, g, fs).is_some(),
                s["matched"].as_bool().unwrap(),
                "{what}: forma matched"
            );
            n_matched += usize::from(s["matched"].as_bool().unwrap());
        }
        let js = nums(&s["coefs"]);
        let scale = js.iter().fold(1f64, |a, v| a.max(v.abs()));
        let d = c
            .to_array()
            .iter()
            .zip(&js)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max)
            / scale;
        assert!(
            d < 1e-12,
            "{what}: coefficienti diversi di {d} ({:?} contro {js:?})",
            c.to_array()
        );
        wc = wc.max(d);
        // risposta, in dB e in fase, alle stesse frequenze (sotto Nyquist)
        let fr: Vec<f64> = freqs.iter().copied().filter(|&x| x < fs / 2.0).collect();
        for (k, h) in s["h"].as_array().unwrap().iter().enumerate() {
            let (re, im) = (h[0].as_f64().unwrap(), h[1].as_f64().unwrap());
            let o = c.h(fr[k], fs);
            let mag = (re * re + im * im).sqrt().max(1e-6);
            let dh = ((o.re - re).powi(2) + (o.im - im).powi(2)).sqrt() / mag;
            assert!(dh < 1e-9, "{what}: risposta a {} Hz diversa di {dh}", fr[k]);
            wh = wh.max(dh);
        }
    }
    let mut wp = 0f64;
    for p in m["peq"].as_array().unwrap() {
        let fs = p["fs"].as_f64().unwrap();
        let list: Vec<Filter> = p["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                Filter::from_roomcurve(
                    x["type"].as_str().unwrap(),
                    x["f"].as_f64().unwrap(),
                    x["q"].as_f64().unwrap(),
                    x["g"].as_f64().unwrap(),
                    x["on"].as_bool().unwrap(),
                )
                .unwrap()
            })
            .collect();
        let d = curve_diff("peqResponse", &peq_response(&list, &freqs, fs), &p["resp"]);
        assert!(d < 1e-9, "peqResponse a {fs}: scarto {d} dB");
        wp = wp.max(d);
    }
    let mut wl = 0f64;
    for l in m["lr4"].as_array().unwrap() {
        let side = if l["type"] == "lowpass" { Side::Low } else { Side::High };
        let (fc, fs) = (l["fc"].as_f64().unwrap(), l["fs"].as_f64().unwrap());
        for (k, h) in l["h"].as_array().unwrap().iter().enumerate() {
            let o = lr4_h(side, fc, grid()[k], fs);
            let (re, im) = (h[0].as_f64().unwrap(), h[1].as_f64().unwrap());
            let d = ((o.re - re).powi(2) + (o.im - im).powi(2)).sqrt() / (re * re + im * im).sqrt().max(1e-9);
            assert!(d < 1e-9, "LR4 {side:?} {fc} Hz a {fs}: scarto {d} a {} Hz", grid()[k]);
            wl = wl.max(d);
        }
    }
    eprintln!(
        "filtri: {} casi ({n_matched} campane matched), coefficienti {wc:.1e}, risposta {wh:.1e}; PEQ in serie {wp:.1e} dB; LR4 {wl:.1e}",
        m["specs"].as_array().unwrap().len()
    );
}

#[test]
fn confronto_eq_automatica() {
    use act_core::{AutoPeqOpts, Target, auto_peq, soften};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let cases = man["peq"]["cases"].as_array().unwrap();
    let (mut same, mut worst_pred, mut nfilt) = (0, 0f64, 0);
    let mut diffs = Vec::new();
    for c in cases {
        let o = &c["opts"];
        let opts = AutoPeqOpts {
            fs: o["fs"].as_f64().unwrap(),
            max_filters: o["maxFilters"].as_u64().unwrap() as usize,
            max_boost: o["maxBoost"].as_f64().unwrap(),
            max_cut: o["maxCut"].as_f64().unwrap(),
            is_sub: o["isSub"].as_bool().unwrap(),
            fmin: o["fmin"].as_f64().unwrap(),
            fmax: o["fmax"].as_f64().unwrap(),
            fixed_range: o["fixedRange"].as_bool().unwrap(),
            sub_max: o["subMax"].as_f64().unwrap(),
            tol: o.get("tol").and_then(|v| v.as_f64()).unwrap_or(1.0),
        };
        let target = Target::preset(c["tid"].as_str().unwrap());
        // intensità "delicata": la misura ammorbidita la calcoliamo noi e la confrontiamo
        let curve = c["curve"].as_str().unwrap();
        let meas = match c["soft"].as_f64() {
            Some(k) => {
                let m = soften(&nums(&c["orig"]), &target, k);
                let d = curve_diff("soften", &m, &c["meas"]);
                assert!(d < 1e-9, "{curve}: soften diverso di {d} dB");
                m
            }
            None => nums(&c["meas"]),
        };
        let what = format!("{curve} / {} / {}", c["tid"], o);
        let r = auto_peq(&meas, &target, &opts);
        let js: Vec<(f64, f64, f64)> = c["filters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| (f[0].as_f64().unwrap(), f[1].as_f64().unwrap(), f[2].as_f64().unwrap()))
            .collect();
        let ours: Vec<(f64, f64, f64)> = r.filters.iter().map(|f| (f.f, f.q, f.g)).collect();
        let rg = c["range"].as_array().unwrap();
        assert!(
            (r.range.0 - rg[0].as_f64().unwrap()).abs() < 1e-9 && (r.range.1 - rg[1].as_f64().unwrap()).abs() < 1e-9,
            "{what}: zona"
        );
        assert!(
            (r.offset - c["offset"].as_f64().unwrap()).abs() < 1e-9,
            "{what}: offset"
        );
        assert!(
            curve_diff("target", &r.target, &c["target"]) < 1e-9,
            "{what}: obiettivo"
        );
        assert!(
            curve_diff("smoothed", &r.smoothed, &c["smoothed"]) < 1e-9,
            "{what}: smussata"
        );
        let eq = ours.len() == js.len()
            && ours
                .iter()
                .zip(&js)
                .all(|(a, b)| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9);
        if eq {
            same += 1;
            worst_pred = worst_pred.max(curve_diff("predicted", &r.predicted, &c["predicted"]));
        } else {
            diffs.push(format!("{what}\n  nostri {ours:?}\n  RoomCurve {js:?}"));
        }
        nfilt += js.len();
    }
    eprintln!(
        "EQ automatica: {same}/{} casi identici ({nfilt} campane), previsione {worst_pred:.1e} dB",
        cases.len()
    );
    assert!(diffs.is_empty(), "casi diversi:\n{}", diffs.join("\n"));
}

#[test]
fn confronto_allineamento() {
    use act_core::{
        ReIm, SubAlignOpts, SubPair, Target, XoPair, align_sub, align_sub_multi, arrival_delays, channel_level,
        choose_xover, polarity_check, polarity_sign, recommend_xover, xo_score,
    };
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let a = &man["align"];
    // risposte complesse di L per ogni punto
    let mains: std::collections::HashMap<u64, (Vec<f64>, Vec<f64>)> = a["P"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["pos"].as_u64().unwrap(), (nums(&p["L"]["re"]), nums(&p["L"]["im"]))))
        .collect();
    let close = |x: f64, y: &Value, tol: f64| (x - y.as_f64().unwrap()).abs() < tol;

    // sub su un punto
    let mut worst = 0f64;
    for c in a["single"].as_array().unwrap() {
        let (mr, mi) = &mains[&c["pos"].as_u64().unwrap()];
        let (sr, si) = (nums(&c["sub"]["re"]), nums(&c["sub"]["im"]));
        let o = SubAlignOpts {
            fs: 48000.0,
            xover: c["xo"].as_f64().unwrap(),
            bass_management: c["bm"].as_bool().unwrap(),
        };
        let r = align_sub(ReIm::new(mr, mi), ReIm::new(&sr, &si), &o);
        let js = &c["r"];
        let what = format!("alignSub p{} {} xo {} bm {}", c["pos"], c["sk"], c["xo"], c["bm"]);
        assert!(
            close(r.delay_ms, &js["delayMs"], 1e-9) && r.invert == js["invert"].as_bool().unwrap(),
            "{what}: {r:?} contro {js}"
        );
        worst = worst.max((r.gain_db - js["gainDb"].as_f64().unwrap()).abs());
    }
    assert!(worst < 1e-9, "alignSub: guadagno diverso di {worst} dB");
    eprintln!(
        "alignSub: {} casi identici, guadagno ≤{worst:.1e} dB",
        a["single"].as_array().unwrap().len()
    );

    // sub su tutti i punti
    let mut worst = 0f64;
    for c in a["multi"].as_array().unwrap() {
        let subs: Vec<(Vec<f64>, Vec<f64>, &Value)> = c["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (nums(&l["sub"]["re"]), nums(&l["sub"]["im"]), l))
            .collect();
        let list: Vec<SubPair> = subs
            .iter()
            .map(|(sr, si, l)| {
                let (mr, mi) = &mains[&l["pos"].as_u64().unwrap()];
                SubPair {
                    main: ReIm::new(mr, mi),
                    sub: ReIm::new(sr, si),
                    w: l["w"].as_f64().unwrap(),
                    shift_ms: l["shiftMs"].as_f64().unwrap(),
                }
            })
            .collect();
        let o = SubAlignOpts {
            fs: 48000.0,
            xover: c["xo"].as_f64().unwrap(),
            bass_management: c["bm"].as_bool().unwrap(),
        };
        let r = align_sub_multi(&list, &o);
        let js = &c["r"];
        let what = format!("alignSubMulti {} xo {} bm {}", c["sk"], c["xo"], c["bm"]);
        assert!(
            close(r.delay_ms, &js["delayMs"], 1e-9) && r.invert == js["invert"].as_bool().unwrap(),
            "{what}: {r:?} contro {js}"
        );
        for (x, k) in [
            (r.gain_db, "gainDb"),
            (r.spread_db.unwrap(), "spreadDb"),
            (r.spread_before.unwrap(), "spreadBefore"),
        ] {
            worst = worst.max((x - js[k].as_f64().unwrap()).abs());
        }
    }
    assert!(worst < 1e-9, "alignSubMulti: diverso di {worst} dB");
    eprintln!(
        "alignSubMulti: {} casi identici, valori ≤{worst:.1e} dB",
        a["multi"].as_array().unwrap().len()
    );

    // incroci: punteggi e scelta (stessi "sub" del caso su più punti, ricostruiti qui)
    let rot = |re: &[f64], im: &[f64], ms: f64, g: f64| -> (Vec<f64>, Vec<f64>) {
        grid()
            .iter()
            .enumerate()
            .map(|(i, &f)| {
                let ph = -2.0 * std::f64::consts::PI * f * ms / 1000.0;
                let (c, s) = (ph.cos(), ph.sin());
                (g * (re[i] * c - im[i] * s), g * (re[i] * s + im[i] * c))
            })
            .unzip()
    };
    // la R vera di ogni punto sta nei casi "single" con sk = R (solo i primi punti): la prendo da "multi"
    let r_of: std::collections::HashMap<u64, (Vec<f64>, Vec<f64>)> =
        a["multi"].as_array().unwrap().iter().find(|c| c["sk"] == "R").unwrap()["list"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                (
                    l["pos"].as_u64().unwrap(),
                    (nums(&l["sub"]["re"]), nums(&l["sub"]["im"])),
                )
            })
            .collect();
    let (mut worst, mut nsc) = (0f64, 0);
    for c in a["xo"].as_array().unwrap() {
        let ms = if c["sk"] == "Rlate" { 3.7 } else { 0.0 };
        let mut keys: Vec<u64> = r_of.keys().copied().collect();
        keys.sort();
        let subs: Vec<(u64, Vec<f64>, Vec<f64>)> = keys
            .iter()
            .map(|k| {
                let (re, im) = &r_of[k];
                let (a, b) = rot(re, im, ms, 1.0);
                (*k, a, b)
            })
            .collect();
        let list: Vec<XoPair> = subs
            .iter()
            .map(|(k, sr, si)| {
                let (mr, mi) = &mains[k];
                XoPair {
                    main: ReIm::new(mr, mi),
                    sub: ReIm::new(sr, si),
                    w: if *k == 0 { 2.0 } else { 1.0 },
                    main_ms: c["mainMs"].as_f64().unwrap(),
                    sub_ms: c["subMs"].as_f64().unwrap(),
                }
            })
            .collect();
        let inv = c["inv"].as_bool().unwrap();
        for s in c["scores"].as_array().unwrap() {
            let r = xo_score(&list, s[0].as_f64().unwrap(), 48000.0, inv);
            for (x, j) in [(r.s, 1), (r.sd_seats, 2), (r.sd_freq, 3)] {
                worst = worst.max((x - s[j].as_f64().unwrap()).abs());
            }
            nsc += 1;
        }
        for ch in c["choose"].as_array().unwrap() {
            let ours = choose_xover(&list, ch[0].as_f64().unwrap(), 48000.0, inv).map(|(x, _)| x);
            let js = ch[1].as_array().map(|b| b[0].as_f64().unwrap());
            assert_eq!(ours, js, "scelta dell'incrocio da {} Hz", ch[0]);
        }
    }
    assert!(worst < 1e-9, "xoScore diverso di {worst}");
    eprintln!("xoScore: {nsc} punteggi ≤{worst:.1e}, scelte identiche");

    // polarità
    let real = man["real"].as_array().unwrap();
    let ir_of = |p: u64, k: u64| -> Vec<f32> {
        let e = real
            .iter()
            .find(|r| r["pos"].as_u64() == Some(p) && r["ch"].as_u64() == Some(k))
            .unwrap();
        load(&dir, &e["ir"])
    };
    for c in a["pol"].as_array().unwrap() {
        let ir = ir_of(c["pos"].as_u64().unwrap(), c["ch"].as_u64().unwrap());
        let neg: Vec<f32> = ir.iter().map(|v| -v).collect();
        assert_eq!(
            polarity_sign(&ir, 48000.0) as i64,
            c["s"].as_i64().unwrap(),
            "segno p{} c{}",
            c["pos"],
            c["ch"]
        );
        assert_eq!(
            polarity_sign(&neg, 48000.0) as i64,
            c["sInv"].as_i64().unwrap(),
            "segno invertito"
        );
    }
    let mut keys: Vec<u64> = mains.keys().copied().collect();
    keys.sort();
    for (name, flip) in [
        ("tutti", &(|_: usize| true) as &dyn Fn(usize) -> bool),
        ("meta", &|j| j % 2 == 0),
        ("nessuno", &|_| false),
    ] {
        let irs: Vec<[Vec<f32>; 3]> = keys
            .iter()
            .enumerate()
            .map(|(j, &p)| {
                let l = ir_of(p, 0);
                let c = if flip(j) {
                    l.iter().map(|v| -v).collect()
                } else {
                    l.clone()
                };
                [l, ir_of(p, 1), c]
            })
            .collect();
        // il canale 3 (sub) in RoomCurve è escluso dal controllo: qui non si passa
        let pos: Vec<Vec<(usize, &[f32])>> = irs
            .iter()
            .map(|x| vec![(0, &x[0][..]), (1, &x[1][..]), (2, &x[2][..])])
            .collect();
        let ours: Vec<(u64, u64, u64)> = polarity_check(&pos, 48000.0)
            .iter()
            .map(|f| (f.ch as u64, f.opposite as u64, f.n as u64))
            .collect();
        let js: Vec<(u64, u64, u64)> = a["checks"][name]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| {
                (
                    v["k"].as_u64().unwrap(),
                    v["opp"].as_u64().unwrap(),
                    v["n"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(ours, js, "controllo della polarità ({name})");
    }
    assert!(a["checks"]["solo2"].as_array().unwrap().is_empty());

    // livelli, incrocio consigliato, ritardi
    for c in a["levels"].as_array().unwrap() {
        let t = Target::preset(c["tid"].as_str().unwrap());
        let l = channel_level(&nums(&c["sm"]), &t, c["isSub"].as_bool().unwrap());
        assert!(
            close(l, &c["lvl"], 1e-9),
            "livello {} {} sub {}",
            c["ch"],
            c["tid"],
            c["isSub"]
        );
    }
    for c in a["xoRec"].as_array().unwrap() {
        assert_eq!(
            recommend_xover(&nums(&c["sm"])),
            c["rec"].as_f64().unwrap(),
            "incrocio consigliato {}",
            c["hp"]
        );
    }
    for c in a["delays"].as_array().unwrap() {
        let arr: Vec<Option<f64>> = c["a"].as_array().unwrap().iter().map(|v| v.as_f64()).collect();
        let (d, dist) = arrival_delays(&arr, &[true, true, false]);
        for (x, y) in d.iter().zip(c["d"].as_array().unwrap()) {
            assert!(close(*x, y, 1e-12), "ritardi {arr:?}");
        }
        let js: Vec<Option<f64>> = c["dist"].as_array().unwrap().iter().map(|v| v.as_f64()).collect();
        assert_eq!(dist, js, "distanze {arr:?}");
    }
    eprintln!(
        "polarità: {} segni e 3 controlli identici; livelli {}, incroci consigliati {}, ritardi {} identici",
        a["pol"].as_array().unwrap().len(),
        a["levels"].as_array().unwrap().len(),
        a["xoRec"].as_array().unwrap().len(),
        a["delays"].as_array().unwrap().len()
    );
}

#[test]
fn confronto_matrici() {
    use act_core::{Layout, UpStyle, matrices};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let mats = man["layout"]["mats"].as_array().unwrap();
    for m in mats {
        let lay = Layout::parse(m["lay"].as_str().unwrap()).unwrap();
        let up = match m["up"].as_str().unwrap() {
            "center" => UpStyle::Center,
            "amb" => UpStyle::Ambience,
            _ => UpStyle::Full,
        };
        let chans: Vec<usize> = lay.channels().iter().map(|c| c.index()).collect();
        let js: Vec<usize> = m["chans"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as usize)
            .collect();
        assert_eq!(chans, js, "canali {lay}");
        let (p, u) = matrices(lay, up, m["noSub"].as_bool().unwrap());
        for (ours, key) in [(p, "pass"), (u, "upm")] {
            for (i, row) in m[key].as_array().unwrap().iter().enumerate() {
                for (j, v) in row.as_array().unwrap().iter().enumerate() {
                    assert!(
                        (ours[i][j] - v.as_f64().unwrap()).abs() < 1e-15,
                        "{lay} {} {key}[{i}][{j}]",
                        m["up"]
                    );
                }
            }
        }
    }
    eprintln!("matrici: {} casi identici", mats.len());
}

#[test]
fn confronto_calcolo_completo() {
    use act_core::{
        BassManagement, Ch, ChannelMeas, Crossover, Curve, Group, GroupSettings, Intensity, Kind, Layout, Position,
        Settings, Target, Warning, compute, compute::EqMethod,
    };
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let cm = &man["compute"];
    let group_of = |id: &str| Group::ALL.into_iter().find(|g| g.id() == id).unwrap();
    let positions_of = |lay: &str| -> Vec<Option<Position>> {
        cm["meas"][lay]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                p.as_object().map(|o| {
                    let mut pos = Position::default();
                    for (k, e) in o {
                        pos.set(
                            Ch::from_index(k.parse().unwrap()).unwrap(),
                            ChannelMeas {
                                mag: nums(&e["mag"]),
                                re: nums(&e["re"]),
                                im: nums(&e["im"]),
                                arrival: e["arr"].as_f64(),
                                snr: e["snr"].as_f64().unwrap(),
                                ir: (!e["ir"].is_null()).then(|| load(&dir, &e["ir"])),
                                noise: Vec::new(),
                            },
                        );
                    }
                    pos
                })
            })
            .collect()
    };
    let close = |x: f64, y: &Value, tol: f64| y.as_f64().is_some_and(|y| (x - y).abs() < tol);
    let (mut worst, mut nfil) = (0f64, 0);
    for c in cm["cases"].as_array().unwrap() {
        let lay = c["lay"].as_str().unwrap();
        let what = format!("{lay} {}", c["o"]);
        let cf = &c["conf"];
        let groups = cf["groups"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, g)| {
                let curve = if g["base"] == "auto" {
                    Curve::Auto
                } else {
                    Curve::Fixed(Target::new(
                        g["pts"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|p| (p["f"].as_f64().unwrap(), p["db"].as_f64().unwrap()))
                            .collect(),
                    ))
                };
                (
                    group_of(id),
                    GroupSettings {
                        curve,
                        lo: g["lo"].as_f64(),
                        hi: g["hi"].as_f64(),
                    },
                )
            })
            .collect();
        let per_group = cf["bmx"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, v)| (group_of(id), v.as_f64().map_or(Crossover::Large, Crossover::Hz)))
            .collect();
        let s = Settings {
            layout: Layout::parse(lay).unwrap(),
            fs: 48000.0,
            bm: BassManagement {
                on: cf["bm"]["on"].as_bool().unwrap(),
                xover: cf["bm"]["xover"].as_f64().unwrap(),
                per_group,
                ..Default::default()
            },
            groups,
            same_for_mains: cf["same"].as_bool().unwrap(),
            first_weight: cf["firstWeight"].as_f64().unwrap(),
            fdw: cf["fdw"].as_bool().unwrap(),
            intensity: match cf["intensity"].as_str().unwrap() {
                "soft" => Intensity::Soft,
                "strong" => Intensity::Strong,
                _ => Intensity::Normal,
            },
            max_boost: cf["maxBoost"].as_f64().unwrap(),
            max_cut: cf["maxCut"].as_f64().unwrap(),
            sub_offset: 10.0,
            link_lr: cf["linkLR"].as_bool().unwrap(),
            link_above: None,
            direct: false,
            drizza_amount: 100.0,
            max_filters: 12,
            sub_nudge_ms: cf["subNudge"].as_f64().unwrap(),
            sub_flip: cf["subFlip"].as_bool().unwrap(),
            exclude: Vec::new(),
            eq: EqMethod::RoomCurve,
            mic_calibrated: false,
        };
        let r = compute(&positions_of(lay), &s).unwrap();
        let js_ch = c["ch"].as_object().unwrap();
        assert_eq!(r.channels.len(), js_ch.len(), "{what}: canali");
        for res in &r.channels {
            let j = &js_ch[&res.ch.index().to_string()];
            let w = format!("{what} {}", res.ch);
            assert!(
                close(res.trim_db, &j["trim"], 1e-9),
                "{w}: livello {} contro {}",
                res.trim_db,
                j["trim"]
            );
            assert!(
                close(res.delay_ms, &j["delay"], 1e-9),
                "{w}: ritardo {} contro {}",
                res.delay_ms,
                j["delay"]
            );
            assert_eq!(res.dist_cm, j["dist"].as_f64(), "{w}: distanza");
            assert_eq!(res.invert, j["inv"].as_bool().unwrap(), "{w}: polarità");
            assert_eq!(res.linked, j["linked"].as_bool().unwrap(), "{w}: L/R insieme");
            assert_eq!(res.group.id(), j["g"].as_str().unwrap(), "{w}: gruppo");
            assert!(close(res.snr, &j["snr"], 1e-9), "{w}: snr");
            let rg = j["range"].as_array().unwrap();
            assert!(
                close(res.range.0, &rg[0], 1e-9) && close(res.range.1, &rg[1], 1e-9),
                "{w}: zona {:?} contro {rg:?}",
                res.range
            );
            let ours: Vec<(Kind, f64, f64, f64)> = res.filters.iter().map(|f| (f.kind, f.f, f.q, f.g)).collect();
            let js: Vec<(Kind, f64, f64, f64)> = j["peq"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    let k = Kind::from_roomcurve(f[0].as_str().unwrap()).unwrap();
                    (
                        k,
                        f[1].as_f64().unwrap(),
                        f[2].as_f64().unwrap(),
                        f[3].as_f64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(ours.len(), js.len(), "{w}: filtri\n nostri {ours:?}\n RoomCurve {js:?}");
            for (a, b) in ours.iter().zip(&js) {
                assert!(
                    a.0 == b.0 && (a.1 - b.1).abs() < 1e-9 && (a.2 - b.2).abs() < 1e-9 && (a.3 - b.3).abs() < 1e-9,
                    "{w}: filtro {a:?} contro {b:?}"
                );
            }
            nfil += ours.len();
            for (ours, key) in [(&res.meas, "meas"), (&res.target, "target"), (&res.predicted, "pred")] {
                worst = worst.max(curve_diff(key, ours, &j[key]));
            }
            worst = worst.max(curve_diff("corr", &res.correction(), &j["corr"]));
            match (&res.spread, j["spread"].is_null()) {
                (Some((lo, hi)), false) => {
                    worst = worst.max(curve_diff("lo", lo, &j["spread"]["lo"]).max(curve_diff(
                        "hi",
                        hi,
                        &j["spread"]["hi"],
                    )))
                }
                (None, true) => {}
                _ => panic!("{w}: dispersione"),
            }
        }
        // sub
        match (&r.sub, c["sub"].is_null()) {
            (Some(sb), false) => {
                assert!(
                    close(sb.delay_ms, &c["sub"]["delayMs"], 1e-9),
                    "{what}: ritardo del sub {} contro {}",
                    sb.delay_ms,
                    c["sub"]["delayMs"]
                );
                assert_eq!(
                    sb.invert,
                    c["sub"]["invert"].as_bool().unwrap(),
                    "{what}: polarità del sub"
                );
                worst = worst.max((sb.gain_db - c["sub"]["gainDb"].as_f64().unwrap()).abs());
            }
            (None, true) => {}
            _ => panic!("{what}: allineamento del sub"),
        }
        // incroci
        let xo = c["xoRec"].as_object().unwrap();
        assert_eq!(r.xover.len(), xo.len(), "{what}: incroci");
        for (g, f, sc) in &r.xover {
            assert!(
                close(*f, &xo[g.id()], 1e-9),
                "{what}: incrocio {}: {f} contro {}",
                g.id(),
                xo[g.id()]
            );
            let why = &c["xoWhy"][g.id()];
            match sc {
                Some(sc) => worst = worst.max((sc.s - why["s"].as_f64().unwrap()).abs()),
                None => assert!(why.is_null(), "{what}: valutazione dell'incrocio {}", g.id()),
            }
        }
        // polarità e avvisi
        let pol: Vec<(usize, u64, u64)> = c["pol"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["k"].as_u64().unwrap() as usize,
                    p["opp"].as_u64().unwrap(),
                    p["n"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            r.polarity
                .iter()
                .map(|p| (p.ch, p.opposite as u64, p.n as u64))
                .collect::<Vec<_>>(),
            pol,
            "{what}: polarità"
        );
        let warn: Vec<String> = c["warn"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            r.warnings.len(),
            warn.len(),
            "{what}: avvisi {:?} contro {warn:?}",
            r.warnings
        );
        for (ours, js) in r.warnings.iter().zip(&warn) {
            let ok = match ours {
                Warning::HighsLow { ch, db } => {
                    js.starts_with(&format!("{ch}: sopra i 3 kHz è circa {db} dB più bassa"))
                }
                Warning::HighsHigh { ch, db } => {
                    js.starts_with(&format!("{ch}: sopra i 3 kHz è circa {db} dB più alta"))
                }
                Warning::Polarity(p) => js.starts_with(&format!(
                    "{}: sembra collegata al contrario",
                    Ch::from_index(p.ch).unwrap()
                )),
                Warning::NoDirect(_) => false, // non esiste in RoomCurve
            };
            assert!(ok, "{what}: avviso {ours:?} contro «{js}»");
        }
    }
    assert!(worst < 1e-9, "calcolo completo: curve diverse di {worst} dB");
    eprintln!(
        "calcolo completo: {} casi identici ({nfil} filtri), curve ≤{worst:.1e} dB",
        cm["cases"].as_array().unwrap().len()
    );
}

#[test]
fn confronto_esportazione() {
    use act_core::export::{ExportInfo, export_all};
    use act_core::{Calibration, Ch, ChannelResult, Filter, Group, Kind, parse_rew};
    let Some(dir) = ref_dir() else {
        eprintln!("AVVISO: riferimenti di RoomCurve assenti (ACT_REF): confronto saltato");
        return;
    };
    let man: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let (mut nfiles, mut nbin) = (0, 0);
    for e in man["export"]["cases"].as_array().unwrap() {
        let c = &man["compute"]["cases"][e["ci"].as_u64().unwrap() as usize];
        let channels = c["ch"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| ChannelResult {
                ch: Ch::from_index(k.parse().unwrap()).unwrap(),
                trim_db: v["trim"].as_f64().unwrap(),
                delay_ms: v["delay"].as_f64().unwrap(),
                dist_cm: v["dist"].as_f64(),
                invert: v["inv"].as_bool().unwrap(),
                filters: v["peq"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| Filter {
                        on: true,
                        kind: Kind::from_roomcurve(f[0].as_str().unwrap()).unwrap(),
                        f: f[1].as_f64().unwrap(),
                        q: f[2].as_f64().unwrap(),
                        g: f[3].as_f64().unwrap(),
                    })
                    .collect(),
                meas: vec![],
                spread: None,
                target: vec![],
                smoothed: vec![],
                predicted: vec![],
                range: (0.0, 0.0),
                snr: 0.0,
                group: Group::Front,
                linked: v["linked"].as_bool().unwrap(),
                direct: None,
            })
            .collect();
        let cal = Calibration {
            channels,
            sub: None,
            xover: vec![],
            polarity: vec![],
            warnings: vec![],
            targets: vec![],
        };
        let info = ExportInfo {
            date: "DATA".into(),
            target: "flat".into(),
            xover: if c["lay"] == "2.0" { None } else { Some(80.0) },
        };
        let ours = export_all(&cal, 48000.0, &info).unwrap();
        let js = e["files"].as_array().unwrap();
        assert_eq!(ours.len(), js.len(), "caso {}: numero di file", e["ci"]);
        for (o, j) in ours.iter().zip(js) {
            let jname = j["name"].as_str().unwrap().replace("RoomCurve", "ACT");
            assert_eq!(o.name, jname, "caso {}: nome", e["ci"]);
            if o.name.contains("LEGGIMI") {
                continue; // istruzioni riscritte per ACT
            }
            if let Some(t) = j["text"].as_str() {
                let t = t.replace("RoomCurve", "ACT").replace("rc_", "act_");
                let ot = String::from_utf8(o.data.clone()).unwrap();
                if o.name.starts_with("miniDSP") {
                    // coefficienti a 15 cifre: il filtro "matched" differisce al più di qualche ulp,
                    // che può spostare l'ultima cifra; si confrontano i numeri
                    let (a, b): (Vec<&str>, Vec<&str>) = (ot.split("\r\n").collect(), t.split("\r\n").collect());
                    assert_eq!(a.len(), b.len(), "{}", o.name);
                    for (x, y) in a.iter().zip(&b) {
                        match (x.split_once('='), y.split_once('=')) {
                            (Some((n1, v1)), Some((n2, v2))) => {
                                let (v1, v2): (f64, f64) = (
                                    v1.trim_end_matches(',').parse().unwrap(),
                                    v2.trim_end_matches(',').parse().unwrap(),
                                );
                                assert!(n1 == n2 && (v1 - v2).abs() < 2e-15, "{}: {x} contro {y}", o.name);
                            }
                            _ => assert_eq!(x, y, "{}", o.name),
                        }
                    }
                } else {
                    assert_eq!(ot, t, "caso {}: {}", e["ci"], o.name);
                }
            } else {
                let head: String = o.data[..44].iter().map(|b| format!("{b:02x}")).collect();
                assert_eq!(head, j["head"].as_str().unwrap(), "{}: intestazione WAV", o.name);
                let samples: Vec<f32> = o.data[44..]
                    .chunks_exact(4)
                    .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect();
                assert_eq!(samples, load(&dir, &j["bin"]), "caso {}: {}", e["ci"], o.name);
                nbin += 1;
            }
            nfiles += 1;
        }
    }
    // lettura dei filtri di REW
    let rew = &man["export"]["rew"];
    let ours = parse_rew(rew["text"].as_str().unwrap());
    let js = rew["parsed"].as_array().unwrap();
    assert_eq!(ours.len(), js.len(), "parseREW: numero di filtri");
    for (o, j) in ours.iter().zip(js) {
        let jf = Filter::from_roomcurve(
            j["type"].as_str().unwrap(),
            j["f"].as_f64().unwrap(),
            j["q"].as_f64().unwrap(),
            j["g"].as_f64().unwrap(),
            j["on"].as_bool().unwrap(),
        )
        .unwrap();
        assert!(
            o.on == jf.on && o.kind == jf.kind && o.f == jf.f && o.g == jf.g && (o.q - jf.q).abs() < 1e-12,
            "parseREW: {o:?} contro {jf:?}"
        );
    }
    eprintln!(
        "esportazione: {nfiles} file identici ({nbin} WAV); parseREW: {} filtri identici",
        ours.len()
    );
}
