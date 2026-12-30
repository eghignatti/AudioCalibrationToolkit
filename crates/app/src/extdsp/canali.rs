//! Canali del DSP: strisce col fader, e regolazioni del canale scelto.
//!
//! Qui si cambia solo una [`Config`]; a mandarla al DSP pensa il pannello. I comandi di un canale che ne
//! segue un altro agiscono sul primo del gruppo, quindi valgono per tutti e due.

use super::Ask;
use crate::plot::{self, SERIES};
use crate::stile::{self, Aiuto};
use act_core::{t, tr};
use act_extdsp::config::{BANDS, Band, Config, PeqType, Slope, Xover};
use act_extdsp::curva::response_db;
use act_extdsp::proto::{
    LEVEL_CLIP, MAX_DELAY, RATIOS, delay_ms, freq_hz, freq_raw, gain_db, gain_raw, level_db, peq_gain_db, q_raw,
    q_value, threshold_db,
};
use eframe::egui;
use egui::{Color32, RichText, Ui, vec2};
use egui_plot::{Line, LineStyle, PlotPoint, PlotPoints, Points};
use std::time::{Duration, Instant};

/// Altezza di fader e misuratori.
const FADER: f32 = 150.0;
/// Scala dei misuratori (dB del programma del produttore).
const METER_LO: f64 = -60.0;
const METER_HI: f64 = 12.0;
/// Q massimo di scaffali e filtri nel programma del produttore (3,0).
const Q_MAX_SHELF: u8 = 35;
/// Frequenze delle bande PEQ dopo un azzeramento, come il programma del produttore.
const PEQ_FREQS: [u16; BANDS] = [31, 71, 118, 161, 200, 240, 270];

/// Nome breve di un canale: A–D per gli ingressi, 1–4 per le uscite.
pub fn short(ch: usize) -> &'static str {
    ["A", "B", "C", "D", "1", "2", "3", "4"][ch]
}

/// Livello di un canale col picco trattenuto.
#[derive(Clone, Copy, Default)]
pub struct Meter {
    peak: f64,
    since: Option<Instant>,
}

/// Le strisce degli otto canali.
pub fn strips(ui: &mut Ui, c: &mut Config, sel: &mut usize, levels: &[u32; 8], limiting: u8, meters: &mut [Meter; 8]) {
    egui::ScrollArea::horizontal().id_salt("dsp_strisce").show(ui, |ui| {
        ui.horizontal_top(|ui| {
            for (title, range) in [(tr!("Ingressi", "Inputs"), 0..4), (tr!("Uscite", "Outputs"), 4..8)] {
                ui.vertical(|ui| {
                    ui.label(stile::tenue(title));
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for ch in range {
                            let lim = ch >= 4 && limiting >> (ch - 4) & 1 == 1;
                            ui.push_id(ch, |ui| strip(ui, c, ch, sel, levels[ch], lim, &mut meters[ch]));
                        }
                    });
                });
                ui.add_space(10.0);
            }
        });
    });
}

fn strip(ui: &mut Ui, c: &mut Config, ch: usize, sel: &mut usize, level: u32, limiting: bool, m: &mut Meter) {
    let first = c.follows(ch).unwrap_or(ch);
    let (name, sources) = if ch < 4 {
        (c.inputs[ch].name.clone(), String::new())
    } else {
        (c.outputs[ch - 4].name.clone(), c.outputs[ch - 4].sources_text())
    };
    let stroke = if *sel == ch {
        egui::Stroke::new(1.5_f32, ui.visuals().hyperlink_color)
    } else {
        egui::Stroke::new(1.5_f32, Color32::TRANSPARENT)
    };
    let frame = egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .stroke(stroke)
        .corner_radius(8)
        .inner_margin(6);
    frame.show(ui, |ui| {
        ui.set_width(80.0);
        ui.vertical_centered(|ui| {
            let r = ui.add(
                egui::Button::selectable(*sel == ch, format!("{} · {name}", short(ch))).min_size(vec2(80.0, 24.0)),
            );
            if r.clicked() {
                *sel = ch;
            }
            r.aiuto(tr!(
                "Mostra sotto le regolazioni di questo canale",
                "Shows the settings of this channel below"
            ));
            let (gain, invert, muted) = if first < 4 {
                let i = &mut c.inputs[first];
                (&mut i.gain_raw, &mut i.invert, &mut i.muted)
            } else {
                let o = &mut c.outputs[first - 4];
                (&mut o.gain_raw, &mut o.invert, &mut o.muted)
            };
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                meter(ui, level, limiting, m);
                ui.spacing_mut().slider_width = FADER;
                let r = ui.add(egui::Slider::new(gain, 0..=400).vertical().show_value(false));
                // tacca a 0 dB
                let y = r.rect.bottom() - 8.0 - (r.rect.height() - 16.0) * 280.0 / 400.0;
                let col = ui.visuals().weak_text_color();
                ui.painter()
                    .hline(r.rect.right() - 2.0..=r.rect.right() + 5.0, y, (1.0_f32, col));
                r.aiuto(tr!(
                    "Guadagno\nDa −60 a +12 dB; la tacca è 0 dB. Si sente subito.",
                    "Gain\nFrom −60 to +12 dB; the mark is 0 dB. You hear it at once."
                ));
            });
            let mut db = gain_db(*gain);
            if ui
                .add_sized(
                    [72.0, 22.0],
                    egui::DragValue::new(&mut db)
                        .speed(0.1)
                        .range(-60.0..=12.0)
                        .fixed_decimals(1)
                        .suffix(" dB"),
                )
                .aiuto(tr!(
                    "Guadagno: clic per scrivere il valore",
                    "Gain: click to type the value"
                ))
                .changed()
            {
                *gain = gain_raw(db);
            }
            ui.horizontal(|ui| {
                ui.add_space(3.0);
                let mut t = RichText::new("M");
                if *muted {
                    t = t.color(stile::errore(ui)).strong();
                }
                if ui
                    .add(egui::Button::selectable(*muted, t).min_size(vec2(32.0, 24.0)))
                    .aiuto(tr!(
                        "Muto\nIl misuratore continua a muoversi.",
                        "Mute\nThe meter keeps moving."
                    ))
                    .clicked()
                {
                    *muted = !*muted;
                }
                if ui
                    .add(egui::Button::selectable(*invert, "Ø").min_size(vec2(32.0, 24.0)))
                    .aiuto(tr!("Polarità invertita", "Inverted polarity"))
                    .clicked()
                {
                    *invert = !*invert;
                }
            });
            let mut under = vec![];
            if ch >= 4 {
                under.push(if c.outputs[ch - 4].sources == 0 {
                    "–".into()
                } else {
                    sources
                });
            }
            if first != ch {
                under.push(t!("segue {}", "follows {}", short(first)));
            }
            ui.label(stile::tenue(under.join(" · ")));
        });
    });
}

/// Misuratore verticale con picco trattenuto.
fn meter(ui: &mut Ui, level: u32, limiting: bool, m: &mut Meter) {
    let db = if level == 0 {
        METER_LO
    } else {
        level_db(level).max(METER_LO)
    };
    if m.since.is_none_or(|t| t.elapsed() > Duration::from_millis(1500)) || db > m.peak {
        (m.peak, m.since) = (db, Some(Instant::now()));
    }
    let (rect, r) = ui.allocate_exact_size(vec2(9.0, FADER), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, stile::incavo(ui));
    let y = |v: f64| rect.bottom() - rect.height() * (((v - METER_LO) / (METER_HI - METER_LO)).clamp(0.0, 1.0) as f32);
    let col = if level >= LEVEL_CLIP {
        Color32::from_rgb(0xd0, 0x30, 0x30)
    } else if limiting || db > 5.0 {
        Color32::from_rgb(0xd9, 0xb0, 0x00)
    } else {
        Color32::from_rgb(0x30, 0xa0, 0x50)
    };
    if db > METER_LO {
        p.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), y(db)), rect.max),
            2.0,
            col,
        );
    }
    if m.peak > METER_LO {
        p.hline(rect.x_range(), y(m.peak), (2.0_f32, ui.visuals().strong_text_color()));
    }
    p.hline(rect.x_range(), y(0.0), (1.0_f32, ui.visuals().weak_text_color()));
    let val = if level == 0 {
        "–".into()
    } else {
        format!("{:+.1} dB", level_db(level))
    };
    r.aiuto(&t!(
        "Livello: {val}{}\nCome nel programma del produttore: 0 ≈ 0 dBu, «Clip» da +11. Le uscite sono dopo filtri, PEQ \
         e guadagno; il muto non si vede.",
        "Level: {val}{}\nAs in the manufacturer's program: 0 ≈ 0 dBu, «Clip» from +11. The outputs are after filters, \
         PEQ and gain; mute does not show.",
        if limiting {
            tr!(", limitatore in azione", ", limiter working")
        } else {
            ""
        }
    ));
}

/// Regolazioni del canale scelto.
pub fn detail(ui: &mut Ui, c: &mut Config, ch: usize, band: &mut usize, ask: &mut Option<Ask>) {
    let first = c.follows(ch).unwrap_or(ch);
    ui.horizontal(|ui| {
        let title = if ch < 4 {
            t!("Ingresso {}", "Input {}", short(ch))
        } else {
            t!("Uscita {}", "Output {}", short(ch))
        };
        stile::sezione(ui, &title, "");
        let others: Vec<&str> = (0..4)
            .map(|k| k + ch / 4 * 4)
            .filter(|&k| k != ch && c.group(ch) >> (k % 4) & 1 == 1)
            .map(short)
            .collect();
        if !others.is_empty() {
            ui.label(stile::tenue(t!(
                "collegato con {}: le regolazioni valgono per tutti",
                "linked with {}: the settings apply to all of them",
                others.join(", ")
            )));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(18.0, 8.0);
        stile::campo(
            ui,
            90.0,
            tr!("Nome", "Name"),
            tr!(
                "Nome del canale nel DSP: al massimo 8 caratteri senza accenti",
                "Name of the channel in the DSP: at most 8 characters, no accents"
            ),
            |ui| {
                let n = if ch < 4 {
                    &mut c.inputs[ch].name
                } else {
                    &mut c.outputs[ch - 4].name
                };
                if ui
                    .add(egui::TextEdit::singleline(n).char_limit(8).desired_width(74.0))
                    .changed()
                {
                    n.retain(|x| (' '..='~').contains(&x));
                }
            },
        );
        stile::campo(
            ui,
            140.0,
            tr!("Collegato con", "Linked with"),
            tr!(
                "Canali collegati\nUn gruppo ha le stesse regolazioni (tranne nome e ingressi sommati). Collegando un canale, prende \
                 quelle di questo.",
                "Linked channels\nA group shares the same settings (except name and summed inputs). A channel that you link takes \
                 those of this one."
            ),
            |ui| {
                let base = ch / 4 * 4;
                for other in (base..base + 4).filter(|&k| k != ch) {
                    let on = c.group(ch) >> (other - base) & 1 == 1;
                    if ui.add(egui::Button::selectable(on, short(other))).clicked() {
                        if on {
                            c.link(ch, other, false);
                        } else {
                            *ask = Some(Ask::Link { ch, other });
                        }
                    }
                }
            },
        );
        if ch < 4 {
            return;
        }
        // gli ingressi sommati sono di ogni uscita, anche collegata
        let o = &mut c.outputs[ch - 4];
        stile::campo(
            ui,
            170.0,
            tr!("Ingressi", "Inputs"),
            tr!(
                "Ingressi sommati in questa uscita\nDue ingressi con lo stesso segnale danno 6 dB in più.",
                "Inputs summed in this output\nTwo inputs with the same signal give 6 dB more."
            ),
            |ui| {
                for k in 0..4 {
                    if ui
                        .add(egui::Button::selectable(o.sources >> k & 1 == 1, short(k)))
                        .clicked()
                    {
                        o.sources ^= 1 << k;
                    }
                }
            },
        );
        let o = &mut c.outputs[first - 4];
        let cm = delay_ms(o.delay_samples) * 34.3;
        stile::campo(
            ui,
            240.0,
            &t!("Ritardo · {cm:.0} cm", "Delay · {cm:.0} cm"),
            &t!(
                "Ritardo dell'uscita: {} campioni a 48 kHz\nFino a 680 ms, a passi di 0,021 ms. In cm: la strada che il \
                 suono fa in quel tempo.",
                "Delay of the output: {} samples at 48 kHz\nUp to 680 ms, in steps of 0.021 ms. In cm: how far sound \
                 travels in that time.",
                o.delay_samples
            ),
            |ui| {
                ui.add(
                    egui::Slider::new(&mut o.delay_samples, 0..=MAX_DELAY)
                        .logarithmic(true)
                        .show_value(false),
                );
                let mut ms = delay_ms(o.delay_samples);
                if ui
                    .add(
                        egui::DragValue::new(&mut ms)
                            .speed(0.02)
                            .range(0.0..=680.0)
                            .fixed_decimals(2)
                            .suffix(" ms"),
                    )
                    .changed()
                {
                    o.delay_samples = (ms * 48.0).round() as u16;
                }
            },
        );
        // i due tagli insieme, sulla riga sotto
        ui.end_row();
        xover(
            ui,
            "hpf",
            tr!("Passa-alto", "High-pass"),
            tr!(
                "Passa-alto\nToglie ciò che sta sotto. Su un sub protegge l'altoparlante dalle frequenze che non può \
                 riprodurre.",
                "High-pass\nRemoves what is below. On a sub it protects the driver from frequencies it cannot reproduce."
            ),
            &mut o.hpf,
        );
        xover(
            ui,
            "lpf",
            tr!("Passa-basso", "Low-pass"),
            tr!("Passa-basso\nToglie ciò che sta sopra.", "Low-pass\nRemoves what is above."),
            &mut o.lpf,
        );
    });
    if ch < 4 {
        gate(ui, c, first);
        return;
    }
    ui.add_space(4.0);
    graph(ui, c, first - 4, band);
    ui.add_space(4.0);
    peq(ui, &mut c.outputs[first - 4].peq, band);
    ui.add_space(4.0);
    compressor(ui, c, first - 4);
}

/// Frequenza: cursore sui passi del DSP (logaritmici) e valore in Hz.
fn freq(ui: &mut Ui, raw: &mut u16) -> bool {
    let a = ui.add(egui::Slider::new(raw, 0..=300).show_value(false)).changed();
    let mut hz = freq_hz(*raw);
    let speed = hz * 0.005;
    let b = ui
        .add_sized(
            [74.0, 24.0],
            egui::DragValue::new(&mut hz)
                .speed(speed)
                .range(19.7..=20160.0)
                .custom_formatter(|v, _| {
                    if v < 1000.0 {
                        format!("{v:.1}")
                    } else {
                        format!("{v:.0}")
                    }
                })
                .suffix(" Hz"),
        )
        .changed();
    if b {
        *raw = freq_raw(hz);
    }
    a || b
}

fn xover(ui: &mut Ui, id: &str, name: &str, help: &str, x: &mut Xover) {
    stile::campo(ui, 330.0, name, help, |ui| {
        egui::ComboBox::from_id_salt(("dsp_pendenza", id))
            .width(76.0)
            .selected_text(if x.active() {
                x.slope.short()
            } else {
                tr!("escluso", "off")
            })
            .show_ui(ui, |ui| {
                for s in Slope::ALL {
                    ui.selectable_value(&mut x.slope, s, s.name());
                }
            });
        ui.add_enabled_ui(x.active(), |ui| {
            ui.horizontal(|ui| freq(ui, &mut x.freq_raw));
        });
    });
}

/// Risposta dell'uscita, con un punto per banda da trascinare.
fn graph(ui: &mut Ui, c: &mut Config, out: usize, band: &mut usize) {
    let f: Vec<f64> = (0..=300).map(freq_hz).collect();
    let (hidden, weak) = (ui.visuals().weak_text_color(), stile::curva_dispersione(ui));
    let line = |o: &act_extdsp::Output, name: &str, col: Color32| {
        let pts: Vec<[f64; 2]> = f
            .iter()
            .zip(response_db(o, &f))
            .map(|(f, d)| [f.log10(), d.max(-60.0)])
            .collect();
        Line::new(name.to_string(), PlotPoints::new(pts)).color(col)
    };
    // il contributo delle altre uscite che suonano, tenue, per vedere dove si incontrano
    let o = &c.outputs[out];
    let others: Vec<Line> = c
        .outputs
        .iter()
        .enumerate()
        .filter(|(k, x)| *k != out && x.linked_to.is_none() && x.sources != 0 && !x.muted)
        .map(|(k, x)| line(x, &t!("uscita {}", "output {}", k + 1), weak).style(LineStyle::dashed_dense()))
        .collect();
    let main = line(o, tr!("risposta", "response"), SERIES[0]).width(2.0_f32);
    let base = o.gain_db();
    let at = |b: &Band| {
        let g = if b.kind.is_some_and(PeqType::has_gain) {
            b.gain_db()
        } else {
            0.0
        };
        [b.hz().log10(), g + base]
    };
    let id = ui.id().with(("dsp_presa", out));
    let r = plot::log_plot("dsp_risposta", 220.0)
        .default_x_bounds(19.0f64.log10(), 21000f64.log10())
        .default_y_bounds(base.min(0.0) - 24.0, base.max(0.0) + 15.0)
        .auto_bounds([true, false])
        .allow_drag(false)
        .allow_zoom(false)
        .allow_boxed_zoom(false)
        .show(ui, |p| {
            for l in others {
                p.line(l);
            }
            p.line(main);
            for (j, b) in o.peq.iter().enumerate() {
                let col = if b.bypassed { hidden } else { SERIES[1] };
                p.points(
                    Points::new(t!("banda {}", "band {}", j + 1), vec![at(b)])
                        .radius(if j == *band { 7.0_f32 } else { 5.0 })
                        .filled(!b.bypassed)
                        .color(col),
                );
            }
        });
    let resp = r.response;
    let near = |pos: egui::Pos2| {
        (0..BANDS)
            .map(|j| {
                let [x, y] = at(&o.peq[j]);
                (r.transform.position_from_point(&PlotPoint::new(x, y)).distance(pos), j)
            })
            .filter(|(d, _)| *d < 16.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, j)| j)
    };
    let mut held: Option<usize> = ui.data(|d| d.get_temp(id)).flatten();
    if resp.drag_started() || resp.clicked() {
        held = ui
            .input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()))
            .and_then(near);
        if let Some(j) = held {
            *band = j;
        }
    }
    let to = resp
        .interact_pointer_pos()
        .filter(|_| resp.dragged())
        .map(|p| r.transform.value_from_position(p));
    if let (Some(j), Some(v)) = (held, to) {
        let b = &mut c.outputs[out].peq[j];
        b.freq_raw = freq_raw(10f64.powf(v.x));
        if b.kind.is_some_and(PeqType::has_gain) {
            b.gain_raw = peq_raw(v.y - base);
        }
    }
    if !resp.dragged() {
        held = None;
    }
    ui.data_mut(|d| d.insert_temp(id, held));
}

fn peq_raw(db: f64) -> u16 {
    (db * 10.0 + 120.0).round().clamp(0.0, 240.0) as u16
}

fn peq(ui: &mut Ui, bands: &mut [Band; BANDS], sel: &mut usize) {
    ui.horizontal(|ui| {
        stile::sezione(
            ui,
            "PEQ",
            tr!(
                "Equalizzatore dell'uscita\nOgni banda è un punto del grafico: si può trascinare. Le bande spente sono \
                 grigie. La curva è una stima: il produttore non documenta i suoi filtri.",
                "Equalizer of the output\nEach band is a point in the graph: you can drag it. Bands that are off are \
                 gray. The curve is an estimate: the manufacturer does not document its filters."
            ),
        );
        if ui
            .button(tr!("Azzera", "Reset"))
            .aiuto(tr!(
                "Tutte le bande a 0 dB, alle frequenze di partenza",
                "All bands at 0 dB, at the initial frequencies"
            ))
            .clicked()
        {
            for (b, f) in bands.iter_mut().zip(PEQ_FREQS) {
                *b = Band {
                    gain_raw: 120,
                    freq_raw: f,
                    q_raw: 25,
                    kind: Some(PeqType::Peak),
                    bypassed: false,
                };
            }
        }
    });
    egui::ScrollArea::horizontal().id_salt("dsp_peq").show(ui, |ui| {
        ui.spacing_mut().slider_width = 110.0;
        egui::Grid::new("dsp_peq")
            .num_columns(5)
            .spacing([16.0, 3.0])
            .show(ui, |ui| {
                for h in [
                    tr!("Banda", "Band"),
                    tr!("Tipo", "Type"),
                    tr!("Frequenza", "Frequency"),
                    tr!("Guadagno", "Gain"),
                    "Q",
                ] {
                    ui.label(stile::tenue(h));
                }
                ui.end_row();
                for (j, b) in bands.iter_mut().enumerate() {
                    let before = *b;
                    let mut on = !b.bypassed;
                    let mut n = RichText::new(format!("{}", j + 1));
                    if *sel == j {
                        n = n.strong();
                    }
                    ui.checkbox(&mut on, n)
                        .aiuto(tr!("Banda accesa o esclusa", "Band on or off"));
                    b.bypassed = !on;
                    egui::ComboBox::from_id_salt(("dsp_tipo", j))
                        .width(130.0)
                        .selected_text(b.kind.map_or("?", PeqType::name))
                        .show_ui(ui, |ui| {
                            for k in PeqType::ALL {
                                ui.selectable_value(&mut b.kind, Some(k), k.name());
                            }
                        });
                    ui.horizontal(|ui| freq(ui, &mut b.freq_raw));
                    ui.add_enabled_ui(b.kind.is_some_and(PeqType::has_gain), |ui| {
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::Slider::new(&mut b.gain_raw, 0..=240)
                                    .show_value(false)
                                    .trailing_fill(false),
                            );
                            let mut g = peq_gain_db(b.gain_raw);
                            if ui
                                .add_sized(
                                    [66.0, 24.0],
                                    egui::DragValue::new(&mut g)
                                        .speed(0.05)
                                        .range(-12.0..=12.0)
                                        .fixed_decimals(1)
                                        .suffix(" dB"),
                                )
                                .changed()
                            {
                                b.gain_raw = peq_raw(g);
                            }
                        });
                    });
                    let top = if b.kind == Some(PeqType::Peak) {
                        100
                    } else {
                        Q_MAX_SHELF
                    };
                    if b.kind != before.kind {
                        b.q_raw = b.q_raw.min(top);
                    }
                    ui.add_enabled_ui(b.kind != Some(PeqType::AllPass1), |ui| {
                        ui.horizontal(|ui| {
                            // un Q già fuori dai limiti del tipo resta com'è finché non lo si tocca
                            let mut q = b.q_raw;
                            if ui
                                .add(egui::Slider::new(&mut q, 0..=top.max(b.q_raw)).show_value(false))
                                .changed()
                            {
                                b.q_raw = q;
                            }
                            let mut v = q_value(b.q_raw);
                            let speed = v * 0.01;
                            if ui
                                .add_sized(
                                    [52.0, 24.0],
                                    egui::DragValue::new(&mut v)
                                        .speed(speed)
                                        .range(0.4..=q_value(top.max(b.q_raw)))
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                b.q_raw = q_raw(v);
                            }
                        });
                    });
                    ui.end_row();
                    if *b != before {
                        *sel = j;
                    }
                }
            });
    });
}

/// Tempo in ms (nel DSP: ms − 1).
fn time(ui: &mut Ui, raw: &mut u16, lo: u16, hi: u16) {
    ui.add(egui::Slider::new(raw, lo..=hi).logarithmic(true).show_value(false));
    let mut ms = *raw as f64 + 1.0;
    if ui
        .add(
            egui::DragValue::new(&mut ms)
                .range(lo as f64 + 1.0..=hi as f64 + 1.0)
                .fixed_decimals(0)
                .suffix(" ms"),
        )
        .changed()
    {
        *raw = (ms.round() as u16).saturating_sub(1).clamp(lo, hi);
    }
}

fn threshold(ui: &mut Ui, raw: &mut u16, hi: u16) {
    ui.add(egui::Slider::new(raw, 0..=hi).show_value(false));
    let mut db = threshold_db(*raw);
    if ui
        .add(
            egui::DragValue::new(&mut db)
                .speed(0.25)
                .range(-90.0..=threshold_db(hi))
                .fixed_decimals(1)
                .suffix(" dB"),
        )
        .changed()
    {
        *raw = ((db + 90.0) * 2.0).round().clamp(0.0, hi as f64) as u16;
    }
}

fn compressor(ui: &mut Ui, c: &mut Config, out: usize) {
    let o = &mut c.outputs[out];
    let title = t!(
        "Compressore e limitatore ({})",
        "Compressor and limiter ({})",
        if o.compressor_on() {
            tr!("acceso", "on")
        } else {
            tr!("spento", "off")
        }
    );
    let r = egui::CollapsingHeader::new(title)
        .id_salt("dsp_compressore")
        .show(ui, |ui| {
            let k = &mut o.comp;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(18.0, 8.0);
                stile::campo(
                    ui,
                    90.0,
                    tr!("Rapporto", "Ratio"),
                    tr!(
                        "Quanto comprime sopra la soglia\n1:1 = spento, Limit = non lascia superare la soglia (protezione \
                         dell'altoparlante).",
                        "How much it compresses above the threshold\n1:1 = off, Limit = does not let the signal exceed \
                         the threshold (protects the driver)."
                    ),
                    |ui| {
                        egui::ComboBox::from_id_salt("dsp_rapporto")
                            .width(76.0)
                            .selected_text(RATIOS.get(k.ratio as usize).copied().unwrap_or("?"))
                            .show_ui(ui, |ui| {
                                for (n, name) in RATIOS.iter().enumerate() {
                                    ui.selectable_value(&mut k.ratio, n as u8, *name);
                                }
                            });
                    },
                );
                stile::campo(ui, 230.0, tr!("Soglia", "Threshold"), "", |ui| {
                    threshold(ui, &mut k.threshold_raw, 220)
                });
                stile::campo(
                    ui,
                    200.0,
                    tr!("Ginocchio", "Knee"),
                    tr!(
                        "Quanto è graduale il passaggio alla soglia",
                        "How gradual the transition at the threshold is"
                    ),
                    |ui| {
                        ui.add(egui::Slider::new(&mut k.knee, 0..=12).suffix(" dB"));
                    },
                );
                stile::campo(ui, 220.0, tr!("Attacco", "Attack"), "", |ui| {
                    time(ui, &mut k.attack_raw, 0, 998)
                });
                stile::campo(ui, 220.0, tr!("Rilascio", "Release"), "", |ui| {
                    time(ui, &mut k.release_raw, 9, 2999)
                });
            });
        });
    stile::segui(&r);
}

fn gate(ui: &mut Ui, c: &mut Config, input: usize) {
    ui.add_space(6.0);
    stile::sezione(
        ui,
        "Gate",
        tr!(
            "Chiude l'ingresso quando il segnale scende sotto la soglia\nA −90 dB è spento.",
            "Closes the input when the signal falls below the threshold\nAt −90 dB it is off."
        ),
    );
    let g = &mut c.inputs[input].gate;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(18.0, 8.0);
        stile::campo(ui, 230.0, tr!("Soglia", "Threshold"), "", |ui| {
            threshold(ui, &mut g.threshold_raw, 180)
        });
        stile::campo(ui, 220.0, tr!("Attacco", "Attack"), "", |ui| {
            time(ui, &mut g.attack_raw, 0, 998)
        });
        stile::campo(ui, 220.0, tr!("Tenuta", "Hold"), "", |ui| {
            time(ui, &mut g.hold_raw, 9, 998)
        });
        stile::campo(ui, 220.0, tr!("Rilascio", "Release"), "", |ui| {
            time(ui, &mut g.release_raw, 0, 2999)
        });
    });
}
