//! Aspetto della finestra: tema chiaro e scuro, colori con un significato, popup e comandi comuni.
//!
//! Regola: nella finestra stanno valori, stati e avvisi; le spiegazioni stanno nei popup ([`Aiuto`]).
//! I colori si chiedono sempre a queste funzioni, così valgono nei due temi.

use eframe::egui;
use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Response, RichText, Stroke, TextStyle, Ui, vec2};

/// Larghezza massima dei popup (punti).
const POPUP: f32 = 320.0;
/// Altezza dei comandi.
const ALTEZZA: f32 = 26.0;

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Tinte di un tema.
struct Tinte {
    fondo: Color32,
    /// Grafici e campi di testo.
    incavo: Color32,
    comando: Color32,
    sopra: Color32,
    bordo: Color32,
    testo: Color32,
    forte: Color32,
    debole: Color32,
    /// Caselle e guide dei cursori: si devono distinguere anche da spente.
    casella: Color32,
    accento: Color32,
    /// Fondo di ciò che è scelto.
    scelto: Color32,
    ok: Color32,
    avviso: Color32,
    errore: Color32,
}

const SCURO: Tinte = Tinte {
    fondo: rgb(0x191b1f),
    incavo: rgb(0x121417),
    comando: rgb(0x282c33),
    sopra: rgb(0x343a43),
    bordo: rgb(0x30343b),
    testo: rgb(0xcdd1d8),
    forte: rgb(0xf3f5f8),
    debole: rgb(0x929aa6),
    casella: rgb(0x434a56),
    accento: rgb(0x2f6fd6),
    scelto: rgb(0x24406d),
    ok: rgb(0x3ccf6e),
    avviso: rgb(0xf0a23a),
    errore: rgb(0xff7b72),
};

const CHIARO: Tinte = Tinte {
    fondo: rgb(0xf6f7f9),
    incavo: rgb(0xffffff),
    comando: rgb(0xe4e7ec),
    sopra: rgb(0xd6dbe3),
    bordo: rgb(0xd5d9e0),
    testo: rgb(0x2b3038),
    forte: rgb(0x0d1117),
    debole: rgb(0x5c6470),
    casella: rgb(0xc3cad5),
    accento: rgb(0x1f5fc4),
    scelto: rgb(0xcfe0fb),
    ok: rgb(0x158a3e),
    avviso: rgb(0x9a5b00),
    errore: rgb(0xc62828),
};

fn tinte(ui: &Ui) -> &'static Tinte {
    if ui.visuals().dark_mode { &SCURO } else { &CHIARO }
}

pub fn ok(ui: &Ui) -> Color32 {
    tinte(ui).ok
}
pub fn avviso(ui: &Ui) -> Color32 {
    tinte(ui).avviso
}
pub fn errore(ui: &Ui) -> Color32 {
    tinte(ui).errore
}
/// Fondo dei misuratori e dei riquadri.
pub fn incavo(ui: &Ui) -> Color32 {
    tinte(ui).incavo
}
/// Curve di contorno dei grafici: obiettivo (ben visibile), misura grezza, dispersione.
pub fn curva_obiettivo(ui: &Ui) -> Color32 {
    tinte(ui).testo
}
pub fn curva_grezza(ui: &Ui) -> Color32 {
    tinte(ui).debole
}
pub fn curva_dispersione(ui: &Ui) -> Color32 {
    tinte(ui).debole.gamma_multiply(0.6)
}

/// Imposta i due temi (quale si usa lo decide il sistema).
pub fn applica(ctx: &egui::Context) {
    // Hack (già in egui) come riserva del font normale: ha i segni che gli mancano, come →
    let mut f = egui::FontDefinitions::default();
    if let Some(l) = f.families.get_mut(&FontFamily::Proportional) {
        l.push("Hack".into());
    }
    ctx.set_fonts(f);
    for (tema, t) in [(egui::Theme::Dark, &SCURO), (egui::Theme::Light, &CHIARO)] {
        ctx.style_mut_of(tema, |s| stile(s, t));
    }
}

fn stile(s: &mut egui::Style, t: &Tinte) {
    let p = |size| FontId::new(size, FontFamily::Proportional);
    s.text_styles = [
        (TextStyle::Heading, p(18.0)),
        (TextStyle::Body, p(14.0)),
        (TextStyle::Button, p(14.0)),
        (TextStyle::Small, p(12.0)),
        (TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace)),
    ]
    .into();
    let sp = &mut s.spacing;
    sp.item_spacing = vec2(8.0, 6.0);
    sp.button_padding = vec2(9.0, 4.0);
    sp.interact_size = vec2(36.0, ALTEZZA);
    sp.window_margin = Margin::same(14);
    sp.menu_margin = Margin::same(8);
    sp.icon_width = 16.0;
    sp.icon_width_inner = 9.0;
    sp.icon_spacing = 6.0;
    sp.slider_width = 130.0;
    sp.slider_rail_height = 4.0;
    sp.tooltip_width = POPUP;
    sp.combo_height = 320.0;
    s.interaction.tooltip_delay = 0.35;

    let v = &mut s.visuals;
    let r = CornerRadius::same(5);
    v.panel_fill = t.fondo;
    v.window_fill = t.fondo;
    v.window_stroke = Stroke::new(1.0_f32, t.bordo);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow.offset = [0, 6];
    v.window_shadow.blur = 24;
    v.popup_shadow.offset = [0, 4];
    v.popup_shadow.blur = 14;
    v.extreme_bg_color = t.incavo;
    v.faint_bg_color = t.comando.gamma_multiply(0.45);
    v.code_bg_color = t.comando;
    v.weak_text_color = Some(t.debole);
    v.warn_fg_color = t.avviso;
    v.error_fg_color = t.errore;
    v.hyperlink_color = t.accento;
    v.selection.bg_fill = t.scelto;
    v.selection.stroke = Stroke::new(1.0_f32, t.forte);
    v.slider_trailing_fill = true;
    v.collapsing_header_frame = false;
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    for (x, fondo, testo) in [
        (&mut w.noninteractive, t.fondo, t.testo),
        (&mut w.inactive, t.comando, t.testo),
        (&mut w.hovered, t.sopra, t.forte),
        (&mut w.active, t.sopra, t.forte),
        (&mut w.open, t.sopra, t.forte),
    ] {
        x.bg_fill = fondo;
        x.weak_bg_fill = fondo;
        x.bg_stroke = Stroke::NONE;
        x.fg_stroke = Stroke::new(1.0_f32, testo);
        x.corner_radius = r;
        x.expansion = 0.0;
    }
    w.inactive.bg_fill = t.casella;
    w.hovered.bg_fill = t.casella;
    // «strong» prende il colore di `active`; le linee di separazione quello di `noninteractive`
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.bordo);
}

/// Popup al passaggio del mouse: l'unico posto delle spiegazioni.
pub trait Aiuto {
    /// Stesso testo con il comando acceso o spento.
    fn aiuto(self, testo: &str) -> Self;
    /// Testo diverso se il comando è spento (di solito: perché, e cosa fare).
    fn aiuto_o(self, acceso: &str, spento: &str) -> Self;
}

impl Aiuto for Response {
    fn aiuto(self, testo: &str) -> Self {
        self.aiuto_o(testo, testo)
    }
    fn aiuto_o(self, acceso: &str, spento: &str) -> Self {
        self.on_hover_ui(|ui| popup(ui, acceso))
            .on_disabled_hover_ui(|ui| popup(ui, spento))
    }
}

/// Contenuto di un popup; se la prima riga è seguita da altre fa da titolo.
fn popup(ui: &mut Ui, testo: &str) {
    ui.set_max_width(POPUP);
    ui.spacing_mut().item_spacing.y = 4.0;
    match testo.split_once('\n') {
        Some((titolo, resto)) => {
            ui.label(RichText::new(titolo).strong());
            ui.label(resto);
        }
        None => {
            ui.label(testo);
        }
    }
}

/// Titolo di una sezione; `aiuto` vuoto = senza popup.
pub fn sezione(ui: &mut Ui, titolo: &str, aiuto: &str) {
    if aiuto.is_empty() {
        ui.label(RichText::new(titolo).strong().size(15.0));
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.label(RichText::new(titolo).strong().size(15.0)).aiuto(aiuto);
        info(ui, aiuto);
    });
}

/// Segno «c'è una spiegazione» per ciò che non è un pulsante.
pub fn info(ui: &mut Ui, aiuto: &str) {
    let c = tinte(ui).debole;
    let (r, p) = ui.allocate_painter(vec2(14.0, 14.0), egui::Sense::hover());
    p.circle_stroke(r.rect.center(), 6.0, Stroke::new(1.0_f32, c));
    p.text(
        r.rect.center(),
        egui::Align2::CENTER_CENTER,
        "i",
        FontId::proportional(10.0),
        c,
    );
    r.aiuto(aiuto);
}

/// Testo piccolo e tenue (valori di contorno, didascalie).
pub fn tenue(testo: impl Into<String>) -> RichText {
    RichText::new(testo).small().weak()
}

/// Comando con l'etichetta sopra, largo `w`; il popup vale per etichetta e comando.
pub fn campo(ui: &mut Ui, w: f32, etichetta: &str, aiuto: &str, comando: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(
        vec2(w, ALTEZZA + 18.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 2.0;
            let l = ui.label(tenue(etichetta));
            if !aiuto.is_empty() {
                l.aiuto(aiuto);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                comando(ui)
            });
        },
    );
}

/// Comandi affiancati che vanno a capo insieme; `w` = somma delle larghezze (due campi).
pub fn gruppo(ui: &mut Ui, w: f32, comandi: impl FnOnce(&mut Ui)) {
    let size = vec2(w + ui.spacing().item_spacing.x, ALTEZZA + 18.0);
    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Min), comandi);
}

/// Testo su una riga sola larga al massimo `w`: se non ci sta si toglie dal mezzo, perché i nomi
/// delle varianti si distinguono all'inizio e alla fine.
pub fn accorcia(ui: &Ui, testo: &str, stile: TextStyle, w: f32) -> String {
    let font = stile.resolve(ui.style());
    let entra = |t: &str| {
        let g = ui.painter().layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE);
        g.size().x <= w
    };
    if entra(testo) {
        return testo.to_string();
    }
    let c: Vec<char> = testo.chars().collect();
    let taglia = |n: usize| -> String {
        let fine = n / 2;
        let testa = c[..n - fine].iter().collect::<String>();
        let coda = c[c.len() - fine..].iter().collect::<String>();
        format!("{}…{}", testa.trim_end(), coda.trim_start())
    };
    // il numero più grande di caratteri che entra
    let (mut lo, mut hi) = (0, c.len());
    while hi - lo > 1 {
        let n = (lo + hi) / 2;
        if entra(&taglia(n)) { lo = n } else { hi = n }
    }
    taglia(lo)
}

/// Riga di un modulo: etichetta a sinistra, comando a destra.
pub fn riga(ui: &mut Ui, etichetta: &str, aiuto: &str, comando: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(104.0, ALTEZZA), egui::Sense::hover());
        let c = ui.visuals().weak_text_color();
        ui.painter().text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            etichetta,
            TextStyle::Body.resolve(ui.style()),
            c,
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, etichetta));
        if !aiuto.is_empty() {
            r.aiuto(aiuto);
        }
        comando(ui);
    });
}

/// Pulsante principale della scheda.
pub fn principale(testo: &str, ui: &Ui) -> egui::Button<'static> {
    egui::Button::new(RichText::new(testo).color(Color32::WHITE)).fill(tinte(ui).accento)
}

/// Pulsante che cancella qualcosa.
pub fn pericolo(testo: &str, ui: &Ui) -> egui::Button<'static> {
    let c = if ui.visuals().dark_mode {
        rgb(0xb3362f)
    } else {
        rgb(0xc62828)
    };
    egui::Button::new(RichText::new(testo).color(Color32::WHITE)).fill(c)
}

/// Pulsante di sola icona, senza fondo finché non ci si passa sopra: vuole sempre un popup col nome.
pub fn icona(ui: &mut Ui, acceso: bool, segno: &str, aiuto: &str) -> Response {
    let b = egui::Button::new(RichText::new(segno).size(15.0))
        .frame_when_inactive(false)
        .min_size(vec2(ALTEZZA, ALTEZZA));
    let r = ui.add_enabled(acceso, b).aiuto(aiuto);
    let nome = aiuto.lines().next().unwrap_or(segno).to_string();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, acceso, &nome));
    r
}

/// Aspetto di [`suona`].
#[derive(Clone, Copy, PartialEq)]
pub enum Peso {
    Principale,
    Normale,
    /// Senza fondo finché non ci si passa sopra.
    Leggero,
}

/// Pulsante che fa suonare le casse: ha sempre l'altoparlante disegnato davanti.
pub fn suona(ui: &mut Ui, acceso: bool, testo: &str, peso: Peso, aiuto: &str, spento: &str) -> Response {
    // spazio per il disegno
    let t = format!("        {testo}");
    let b = match peso {
        Peso::Principale => principale(&t, ui),
        Peso::Normale => egui::Button::new(t),
        Peso::Leggero => egui::Button::new(t).frame_when_inactive(false),
    };
    let r = ui.add_enabled(acceso, b);
    let c = match (acceso, peso) {
        (false, _) => ui.visuals().weak_text_color().gamma_multiply(0.6),
        (true, Peso::Principale) => Color32::WHITE,
        (true, _) => ui.style().interact(&r).text_color(),
    };
    altoparlante(ui, r.rect.left_center() + vec2(17.0, 0.0), c);
    let nome = aiuto.lines().next().unwrap_or(testo).to_string();
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, acceso, &nome));
    r.aiuto_o(aiuto, spento)
}

/// Altoparlante con due onde, centrato in `c`.
fn altoparlante(ui: &Ui, c: egui::Pos2, colore: Color32) {
    let p = ui.painter();
    let q = |x: f32, y: f32| c + vec2(x, y);
    p.rect_filled(egui::Rect::from_min_max(q(-7.0, -2.5), q(-3.5, 2.5)), 0.5, colore);
    p.add(egui::Shape::convex_polygon(
        vec![q(-4.0, -2.5), q(0.0, -6.0), q(0.0, 6.0), q(-4.0, 2.5)],
        colore,
        Stroke::NONE,
    ));
    for raggio in [3.5_f32, 7.0] {
        let arco = (-4..=4)
            .map(|k| {
                let a = k as f32 * 0.21;
                q(raggio * a.cos(), raggio * a.sin())
            })
            .collect();
        p.add(egui::Shape::line(arco, Stroke::new(1.3_f32, colore)));
    }
}

/// Voce di una scelta a segmenti: valore, nome, popup, e perché non si può scegliere (se non si può).
pub type Voce<'a, T> = (T, &'a str, &'a str, Option<&'a str>);

/// Scelta fra poche voci affiancate.
pub fn segmenti<T: PartialEq + Clone>(ui: &mut Ui, scelta: &mut T, voci: &[Voce<T>]) {
    egui::Frame::new()
        .fill(incavo(ui))
        .corner_radius(7)
        .inner_margin(2)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().interact_size.y = ALTEZZA - 4.0;
                ui.spacing_mut().button_padding = vec2(9.0, 2.0);
                for (v, nome, aiuto, spento) in voci {
                    let r = ui.add_enabled(spento.is_none(), egui::Button::selectable(*scelta == *v, *nome));
                    if r.clicked() {
                        *scelta = v.clone();
                    }
                    if !aiuto.is_empty() || spento.is_some() {
                        r.aiuto_o(aiuto, spento.unwrap_or_default());
                    }
                }
            });
        });
}

/// Scheda della barra in alto: testo sottolineato quando è scelta.
pub fn scheda(ui: &mut Ui, scelta: bool, nome: &str) -> Response {
    let mut t = RichText::new(nome).size(15.0);
    t = if scelta { t.strong() } else { t.weak() };
    let r = ui.add(egui::Button::new(t).frame_when_inactive(false));
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, scelta, nome));
    if scelta {
        let y = r.rect.bottom() + 3.0;
        ui.painter().hline(
            r.rect.shrink(8.0).x_range(),
            y,
            Stroke::new(2.0_f32, ui.visuals().strong_text_color()),
        );
    }
    r
}

/// Stato di una spia.
#[derive(Clone, Copy, PartialEq)]
pub enum Led {
    /// Suona ora.
    Acceso,
    /// Scelta per l'ascolto, ma non suona (engine spento o bypass).
    Pronto,
    Niente,
}

/// Spia disegnata (il carattere ● manca nei font di egui).
pub fn led(ui: &mut Ui, stato: Led) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(12.0, 12.0), egui::Sense::hover());
    disegna_led(ui, rect.center(), stato);
    r
}

pub fn disegna_led(ui: &Ui, c: egui::Pos2, stato: Led) {
    match stato {
        Led::Acceso => {
            ui.painter().circle_filled(c, 7.0, ok(ui).gamma_multiply(0.25));
            ui.painter().circle_filled(c, 4.0, ok(ui));
        }
        Led::Pronto => {
            ui.painter()
                .circle_stroke(c, 4.0, Stroke::new(1.2_f32, ui.visuals().weak_text_color()));
        }
        Led::Niente => {}
    }
}

/// Mentre una sezione si apre la pagina la segue: il contenuto non resta sotto il bordo.
pub fn segui<R>(r: &egui::CollapsingResponse<R>) {
    if r.openness > 0.0 && r.openness < 1.0 {
        if let Some(b) = &r.body_response {
            b.scroll_to_me(None);
        }
    }
}

/// Riga di avviso: breve, con il dettaglio nel popup (vuoto = il testo intero, se è tagliato).
pub fn riga_avviso(ui: &mut Ui, testo: &str, dettaglio: &str) {
    segnala(ui, avviso(ui), testo, dettaglio);
}

pub fn riga_errore(ui: &mut Ui, testo: &str) {
    segnala(ui, errore(ui), testo, "");
}

fn segnala(ui: &mut Ui, c: Color32, testo: &str, dettaglio: &str) {
    let r = ui.add(egui::Label::new(RichText::new(format!("⚠ {testo}")).color(c)).wrap());
    if !dettaglio.is_empty() {
        r.aiuto(dettaglio);
    }
}

/// Finestra senza ancora niente da mostrare: cosa manca, al centro.
pub fn vuoto(ui: &mut Ui, titolo: &str, testo: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.38).max(20.0));
        ui.label(RichText::new(titolo).size(17.0));
        ui.label(RichText::new(testo).weak());
    });
}
