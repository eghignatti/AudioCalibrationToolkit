//! Grafici in frequenza (scala logaritmica, 20 Hz–20 kHz) con egui_plot.

use crate::stile::Aiuto;
use act_core::lingua::Testo;
use act_core::tr;
use eframe::egui::{self, Color32};
use egui_plot::{GridInput, GridMark, Line, LineStyle, Plot, PlotPoints, VLine};
use std::collections::BTreeSet;

/// Una curva: nome, colore, punti (Hz, dB), tratteggiata.
pub struct Curve {
    pub name: String,
    pub color: Color32,
    pub pts: Vec<(f64, f64)>,
    pub dashed: bool,
    pub width: f32,
}

impl Curve {
    pub fn new(name: impl Into<String>, color: Color32, f: &[f64], db: &[f64]) -> Curve {
        Curve {
            name: name.into(),
            color,
            pts: f
                .iter()
                .zip(db)
                .filter(|(_, v)| v.is_finite())
                .map(|(&a, &b)| (a, b))
                .collect(),
            dashed: false,
            width: 1.5,
        }
    }
    pub fn dashed(mut self) -> Curve {
        self.dashed = true;
        self
    }
    pub fn width(mut self, w: f32) -> Curve {
        self.width = w;
        self
    }
}

pub fn fmt_hz(f: f64) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if (k - k.round()).abs() < 1e-6 {
            format!("{k:.0}k")
        } else {
            format!("{k:.1}k")
        }
    } else {
        format!("{f:.0}")
    }
}

/// Righe della griglia: 1-2-5 per decade (più marcate le decadi).
fn log_grid(input: GridInput) -> Vec<GridMark> {
    let (a, b) = input.bounds;
    let mut v = Vec::new();
    for d in 0..6 {
        let base = 10f64.powi(d);
        for (m, step) in [(1.0, 1.0), (2.0, 0.3), (5.0, 0.3)] {
            let x = (m * base).log10();
            if x >= a && x <= b {
                v.push(GridMark {
                    value: x,
                    step_size: step,
                });
            }
        }
    }
    v
}

/// Nome delle linee ai limiti della zona di correzione.
const ZONE: Testo = Testo("limiti della correzione", "correction limits");

/// Legenda sopra il grafico, fuori dalle curve: clic nasconde o mostra una curva, Alt+clic mostra
/// solo quella (o di nuovo tutte). Restituisce i nomi nascosti.
fn legend(ui: &mut egui::Ui, id: &str, curves: &[Curve], zone: Option<Color32>) -> BTreeSet<String> {
    let key = egui::Id::new(("legenda", id));
    let mut hidden: BTreeSet<String> = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let mut items: Vec<(&str, Color32, bool)> = Vec::new();
    for c in curves {
        if !items.iter().any(|i| i.0 == c.name) {
            items.push((&c.name, c.color, c.dashed));
        }
    }
    if let Some(c) = zone {
        items.push((ZONE.s(), c, true));
    }
    let mut clicked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(14.0, 0.0);
        for (name, color, dashed) in &items {
            let on = !hidden.contains(*name);
            let text = ui.visuals().text_color();
            let weak = ui.visuals().weak_text_color().gamma_multiply(0.6);
            let g = ui.painter().layout_no_wrap(
                name.to_string(),
                egui::TextStyle::Small.resolve(ui.style()),
                if on { text } else { weak },
            );
            let (rect, r) = ui.allocate_exact_size(egui::vec2(g.size().x + 22.0, 20.0), egui::Sense::click());
            let (x, y) = (rect.left(), rect.center().y);
            let stroke = egui::Stroke::new(2.5_f32, if on { *color } else { weak });
            if *dashed {
                ui.painter().hline(x..=x + 6.0, y, stroke);
                ui.painter().hline(x + 10.0..=x + 16.0, y, stroke);
            } else {
                ui.painter().hline(x..=x + 16.0, y, stroke);
            }
            ui.painter().galley(egui::pos2(x + 22.0, y - g.size().y / 2.0), g, text);
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, *name));
            if r.clicked() {
                clicked = Some(name.to_string());
            }
            r.aiuto(tr!(
                "Clic: nasconde o mostra. Alt+clic: solo questa, o di nuovo tutte.",
                "Click: hides or shows. Alt+click: only this one, or all again."
            ));
        }
    });
    if let Some(n) = clicked {
        if ui.input(|i| i.modifiers.alt) {
            let alone = !hidden.contains(&n) && items.iter().all(|i| i.0 == n || hidden.contains(i.0));
            hidden = if alone {
                BTreeSet::new()
            } else {
                items.iter().map(|i| i.0.to_string()).filter(|x| *x != n).collect()
            };
        } else if !hidden.remove(&n) {
            hidden.insert(n);
        }
        ui.data_mut(|d| d.insert_temp(key, hidden.clone()));
    }
    hidden
}

/// Grafico di risposte in frequenza; `id` deve essere unico, `height` comprende la legenda, `y` = limiti fissi (dB).
pub fn freq_plot(ui: &mut egui::Ui, id: &str, height: f32, curves: &[Curve], y: Option<(f64, f64)>) {
    freq_plot_zone(ui, id, height, curves, y, None);
}

/// Grafico vuoto con le frequenze in logaritmo (x = log10 Hz) e i dB.
pub fn log_plot<'a>(id: &str, height: f32) -> Plot<'a> {
    Plot::new(id)
        .height(height)
        // griglia tenue: le curve davanti, le righe dietro
        .grid_spacing(egui::Rangef::new(8.0, 3000.0))
        .x_axis_formatter(|m, _| fmt_hz(10f64.powf(m.value)))
        .x_grid_spacer(log_grid)
        .y_axis_formatter(|m, _| {
            if m.step_size < 1.0 {
                format!("{:.1}", m.value)
            } else {
                format!("{:.0}", m.value)
            }
        })
        .label_formatter(|name, v| {
            let s = format!("{} Hz  {:+.1} dB", fmt_hz(10f64.powf(v.x)), v.y);
            if name.is_empty() { s } else { format!("{name}\n{s}") }
        })
        .allow_scroll(false)
}

/// Come [`freq_plot`], con due linee verticali sottili ai limiti della zona di correzione (Hz).
pub fn freq_plot_zone(
    ui: &mut egui::Ui,
    id: &str,
    height: f32,
    curves: &[Curve],
    y: Option<(f64, f64)>,
    zone: Option<(f64, f64)>,
) {
    let limits = ui.visuals().weak_text_color();
    let top = ui.cursor().top();
    let hidden = legend(ui, id, curves, zone.map(|_| limits));
    // la legenda fa parte dell'altezza chiesta
    let height = (height - (ui.cursor().top() - top)).max(180.0);
    let mut p = log_plot(id, height)
        .include_x(20f64.log10())
        .include_x(20000f64.log10());
    if let Some((lo, hi)) = y {
        p = p.include_y(lo).include_y(hi);
    }
    p.show(ui, |pu| {
        for c in curves.iter().filter(|c| !hidden.contains(&c.name)) {
            let pts: Vec<[f64; 2]> = c.pts.iter().map(|&(f, d)| [f.log10(), d]).collect();
            let mut l = Line::new(c.name.clone(), PlotPoints::new(pts))
                .color(c.color)
                .width(c.width);
            if c.dashed {
                l = l.style(LineStyle::dashed_dense());
            }
            pu.line(l);
        }
        if let Some((lo, hi)) = zone.filter(|_| !hidden.contains(ZONE.s())) {
            for f in [lo, hi] {
                pu.vline(
                    VLine::new(ZONE.s(), f.log10())
                        .color(limits)
                        .width(1.0_f32)
                        .style(LineStyle::dashed_loose()),
                );
            }
        }
    });
}

/// Colori dei punti e delle curve (validati per la distinzione anche con daltonismo nei primi slot).
pub const SERIES: [Color32; 9] = [
    Color32::from_rgb(0x25, 0x7d, 0xe0),
    Color32::from_rgb(0xf4, 0x72, 0x30),
    Color32::from_rgb(0x00, 0xb8, 0x94),
    Color32::from_rgb(0xc0, 0x4c, 0xd8),
    Color32::from_rgb(0xd9, 0xa4, 0x00),
    Color32::from_rgb(0x5a, 0x9b, 0xd5),
    Color32::from_rgb(0xe0, 0x5a, 0x7a),
    Color32::from_rgb(0x6b, 0x8e, 0x23),
    Color32::from_rgb(0x8c, 0x8c, 0x8c),
];
