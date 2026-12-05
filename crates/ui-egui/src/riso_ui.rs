// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! DTF › Riso Effect: a full-screen module over the main window, like the Vectorization. The visual
//! becomes a risograph print for DTF ([`photocraft_algo::dtf_riso`]): its colours separated into
//! 4 to 8 inks, each screened (grain or dots), slightly out of register and overprinted, with ink
//! grain, voids and roller marks. The preview shows the print over the garment's colour; the
//! result has an opaque-or-clear alpha: the visual is the paper (its white kept where no ink
//! lands), the film clear outside it.
//!
//! The inks are the visual's main colours (Auto) or the nearest colours of a riso swatch book the
//! user loads (.ase, .aco, .csv; its own, not the Color Analyzer's). Each ink can be left out, its
//! opacity set and its printing order changed.
//!
//! Three ways out, all through `filter.dtf.riso`: Apply to the active layer (one history step),
//! Open as a new document, Export PNG… (the visible image printed, the document left as it is).
//! The preview is a reduced copy of the visible image; the settings in px are scaled to it.

use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Stroke, pos2, vec2};
use photocraft_algo::dtf_color::{self, Swatch};
use photocraft_algo::dtf_riso::{RisoInk, RisoPlan, RisoScreen, RisoSpec};
use photocraft_engine::dtf_cmds::RISO;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::color_analyzer_ui::{self as analyzer, Book, Pick};
use crate::theme::Tokens;

const PANEL_W: f32 = 420.0;
const SETTINGS_PREF: &str = "dtfCraft.riso";
const BOOK_PREF: &str = "dtfCraft.risoBook";
/// The preview copy's longest side, in px.
const PREVIEW_SIDE: usize = 1000;
pub const MIN_INKS: u32 = 4;
pub const MAX_INKS: u32 = 8;
/// The preview's zoom steps (1 = fitted).
const ZOOMS: [f32; 5] = [1.0, 2.0, 3.0, 4.0, 6.0];
/// The garments the preview can show (name, sRGB).
const TEXTILES: [(&str, [u8; 3]); 4] =
    [("Black", [0x1a, 0x1a, 0x1a]), ("White", [0xf4, 0xf4, 0xf2]), ("Heather Grey", [0x8c, 0x8c, 0x8c]), ("Navy", [0x1f, 0x2a, 0x44])];

/// Where the inks come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// The visual's main colours.
    #[default]
    Auto,
    /// The nearest colours of the riso swatch book.
    Book,
}

/// The module's settings, remembered with the preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub count: u32,
    pub source: Source,
    pub screen: RisoScreen,
    /// Lines per inch.
    pub lpi: f32,
    /// Percent.
    pub min_dot: f32,
    pub opacity: f32,
    /// Millimetres.
    pub offset: f32,
    /// Degrees.
    pub rotation: f32,
    /// Percent.
    pub grain: f32,
    pub voids: f32,
    pub roller: bool,
    /// The preview's garment: one of [`TEXTILES`], else `free`.
    pub textile: Option<usize>,
    pub free: [u8; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            count: MIN_INKS,
            source: Source::Auto,
            screen: RisoScreen::Grain,
            lpi: 25.0,
            min_dot: 5.0,
            opacity: 92.0,
            offset: 0.3,
            rotation: 0.2,
            grain: 30.0,
            voids: 15.0,
            roller: false,
            textile: Some(0),
            free: [0x6b, 0x3a, 0x2e],
        }
    }
}

impl Settings {
    fn sanitized(mut self) -> Self {
        let d = Settings::default();
        let fix = |v: f32, lo: f32, hi: f32, def: f32| if v.is_finite() { v.clamp(lo, hi) } else { def };
        self.count = self.count.clamp(MIN_INKS, MAX_INKS);
        self.lpi = fix(self.lpi, 10.0, 60.0, d.lpi);
        self.min_dot = fix(self.min_dot, 0.0, 30.0, d.min_dot);
        self.opacity = fix(self.opacity, 0.0, 100.0, d.opacity);
        self.offset = fix(self.offset, 0.0, 2.0, d.offset);
        self.rotation = fix(self.rotation, 0.0, 2.0, d.rotation);
        self.grain = fix(self.grain, 0.0, 100.0, d.grain);
        self.voids = fix(self.voids, 0.0, 100.0, d.voids);
        if self.textile.is_some_and(|k| k >= TEXTILES.len()) {
            self.textile = Some(0);
        }
        self
    }

    fn textile_rgb(&self) -> [u8; 3] {
        self.textile.and_then(|k| TEXTILES.get(k)).map_or(self.free, |t| t.1)
    }
}

/// One ink of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    pub rgb: [u8; 3],
    /// The swatch's reference (from the swatch book).
    pub name: Option<String>,
    pub on: bool,
    /// Percent.
    pub opacity: f32,
}

pub struct Riso {
    pub doc: photocraft_doc::DocId,
    pub name: String,
    pub size: (u32, u32),
    pub dpi: f64,
    /// The preview copy: width, height, straight RGBA.
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
    /// The visual's main colours (straight sRGB), largest share first.
    detected: Vec<[f32; 3]>,
    pub settings: Settings,
    pub inks: Vec<Ink>,
    pub book: Option<Book>,
    pub seed: u32,
    /// Shows the visual as it is.
    pub before: bool,
    pub zoom: f32,
    pub center: [f32; 2],
    /// The settings or inks changed: print the preview again (once the pointer is released).
    dirty: bool,
    printed: Option<Vec<[f32; 4]>>,
    original: Option<egui::TextureHandle>,
    result: Option<egui::TextureHandle>,
    /// The ink whose swatch is being changed, and the picker's search.
    changing: Option<usize>,
    search: String,
    help: bool,
    pub error: Option<String>,
}

fn to8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgb8(c: [f32; 3]) -> [u8; 3] {
    c.map(to8)
}

fn unit(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| f32::from(v) / 255.0)
}

fn c32(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn rgba8(px: &[[f32; 4]]) -> Vec<u8> {
    px.iter().flat_map(|q| [to8(q[0]), to8(q[1]), to8(q[2]), to8(q[3])]).collect()
}

impl Riso {
    /// The module for the visible image `px` (`size`, straight RGBA) of document `doc`.
    pub fn new(doc: photocraft_doc::DocId, name: &str, size: (u32, u32), dpi: f64, px: &[[f32; 4]], settings: Settings, book: Option<Book>) -> Self {
        let (w, h, px) = photocraft_algo::vectorize::reduce(size.0 as usize, size.1 as usize, px, PREVIEW_SIDE);
        let detected = {
            let sample = photocraft_engine::dtf_color_cmds::sample(&px);
            dtf_color::analyze(&sample, MAX_INKS as usize, 6.0, 0.002).into_iter().map(|c| c.rgb).collect()
        };
        let mut r = Self {
            doc,
            name: name.to_string(),
            size,
            dpi: if dpi.is_finite() && dpi > 0.0 { dpi } else { 300.0 },
            w,
            h,
            px,
            detected,
            settings: settings.sanitized(),
            inks: Vec::new(),
            book,
            seed: 1,
            before: false,
            zoom: 1.0,
            center: [0.5, 0.5],
            dirty: true,
            printed: None,
            original: None,
            result: None,
            changing: None,
            search: String::new(),
            help: false,
            error: None,
        };
        if r.settings.source == Source::Book && r.book.is_none() {
            r.settings.source = Source::Auto;
        }
        r.choose_inks();
        r
    }

    /// The inks for the count and source: the visual's main colours, or their nearest swatches.
    pub fn choose_inks(&mut self) {
        let n = self.settings.count as usize;
        let opacity = self.settings.opacity;
        let colours: Vec<[f32; 3]> = self.detected.iter().take(n).copied().collect();
        self.inks = match (self.settings.source, &self.book) {
            (Source::Book, Some(book)) => {
                let mut used: Vec<usize> = Vec::new();
                colours
                    .iter()
                    .filter_map(|c| {
                        let lab = photocraft_color::convert::srgb_to_lab(*c);
                        // The nearest swatch not taken yet, so two inks are never the same.
                        let (k, _) = book
                            .swatches
                            .iter()
                            .enumerate()
                            .filter(|(k, _)| !used.contains(k))
                            .map(|(k, s)| (k, dtf_color::delta_e2000(lab, s.lab)))
                            .min_by(|a, b| a.1.total_cmp(&b.1))?;
                        used.push(k);
                        let s = book.swatches.get(k)?;
                        Some(Ink { rgb: rgb8(dtf_color::swatch_rgb(s)), name: Some(s.name.clone()), on: true, opacity })
                    })
                    .collect()
            }
            _ => colours.iter().map(|c| Ink { rgb: rgb8(*c), name: None, on: true, opacity }).collect(),
        };
        self.dirty = true;
    }

    /// The inks printed, in order.
    fn active_inks(&self) -> Vec<&Ink> {
        self.inks.iter().filter(|i| i.on).collect()
    }

    /// The parameters `filter.dtf.riso` takes to print what the module shows.
    pub fn params(&self) -> Value {
        let s = &self.settings;
        let inks: Vec<Value> = self.active_inks().iter().map(|i| json!({"color": hex(i.rgb), "opacity": i.opacity.round()})).collect();
        json!({
            "inks": inks,
            "screen": if s.screen == RisoScreen::Points { "points" } else { "grain" },
            "frequency": s.lpi.round(),
            "minDot": s.min_dot.round(),
            "offset": (s.offset * 10.0).round() / 10.0,
            "rotation": (s.rotation * 10.0).round() / 10.0,
            "grain": s.grain.round(),
            "voids": s.voids.round(),
            "roller": s.roller,
            "seed": self.seed,
        })
    }

    /// The settings at the preview's scale (its px are the document's × `k`).
    fn preview_spec(&self) -> RisoSpec {
        let s = &self.settings;
        let k = (self.w as f64 / f64::from(self.size.0.max(1))).clamp(1e-3, 1.0);
        let mm = self.dpi / 25.4 * k;
        RisoSpec {
            inks: self.active_inks().iter().map(|i| RisoInk { rgb: unit(i.rgb), opacity: i.opacity / 100.0 }).collect(),
            screen: s.screen,
            cell: (self.dpi / f64::from(s.lpi.max(1.0)) * k) as f32,
            min_dot: s.min_dot / 100.0,
            offset: (f64::from(s.offset) * mm) as f32,
            rotation: s.rotation,
            grain: s.grain / 100.0,
            voids: s.voids / 100.0,
            roller: s.roller,
            mm: mm as f32,
            seed: self.seed,
        }
    }

    /// Prints the preview again.
    pub fn update(&mut self) {
        self.dirty = false;
        self.result = None;
        if self.active_inks().is_empty() {
            self.printed = None;
            self.error = Some(tl!("No ink to print: turn on at least one ink.").to_string());
            return;
        }
        self.error = None;
        let plan = RisoPlan::new(&self.preview_spec(), (self.w as f32 / 2.0, self.h as f32 / 2.0));
        let (w, h) = (self.w, self.h);
        let px = &self.px;
        let sample = |x: i32, y: i32| -> [f32; 4] {
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
                return [0.0; 4];
            }
            px.get(y as usize * w + x as usize).copied().unwrap_or([0.0; 4])
        };
        self.printed = Some(plan.render(photocraft_geom::Rect::new(0, 0, w as i32, h as i32), &sample));
    }

    pub fn printed(&self) -> Option<&[[f32; 4]]> {
        self.printed.as_deref()
    }

    fn original_texture(&mut self, ctx: &egui::Context) -> egui::TextureHandle {
        if let Some(t) = &self.original {
            return t.clone();
        }
        let image = egui::ColorImage::from_rgba_unmultiplied([self.w.max(1), self.h.max(1)], &rgba8(&self.px));
        let t = ctx.load_texture("dtf-riso-original", image, egui::TextureOptions::NEAREST);
        self.original = Some(t.clone());
        t
    }

    fn result_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if let Some(t) = &self.result {
            return Some(t.clone());
        }
        let px = self.printed.as_ref()?;
        let image = egui::ColorImage::from_rgba_unmultiplied([self.w.max(1), self.h.max(1)], &rgba8(px));
        let t = ctx.load_texture("dtf-riso-result", image, egui::TextureOptions::NEAREST);
        self.result = Some(t.clone());
        Some(t)
    }

    /// Moves ink `k` up (`-1`) or down (`+1`) the printing order.
    pub fn move_ink(&mut self, k: usize, up: bool) {
        let j = if up { k.checked_sub(1) } else { Some(k + 1) };
        if let Some(j) = j.filter(|j| *j < self.inks.len())
            && k < self.inks.len()
        {
            self.inks.swap(k, j);
            self.dirty = true;
        }
    }

    pub fn set_book(&mut self, book: Option<Book>) {
        self.book = book;
        if self.settings.source == Source::Book {
            self.choose_inks();
        }
    }
}

// ---------------------------------------------------------------- preferences

fn load_settings(app: &PhotocraftApp) -> Settings {
    let s: Settings = app.session.prefs().dialogs.get(SETTINGS_PREF).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    s.sanitized()
}

fn save_settings(app: &mut PhotocraftApp, s: &Settings) {
    let v = serde_json::to_value(s).unwrap_or(Value::Null);
    if app.session.prefs().dialogs.get(SETTINGS_PREF) != Some(&v) {
        app.session.prefs.edit(|prefs| prefs.dialogs.insert(SETTINGS_PREF.into(), v));
    }
}

/// The riso swatch book, remembered with the preferences: `{"name", "colors": [[ref, L, a, b]]}`.
fn load_book(app: &PhotocraftApp) -> Option<Book> {
    let v = app.session.prefs().dialogs.get(BOOK_PREF)?;
    let name = v.get("name")?.as_str()?.to_string();
    let swatches: Vec<Swatch> = v
        .get("colors")?
        .as_array()?
        .iter()
        .filter_map(|c| {
            let a = c.as_array()?;
            let n = |i: usize| a.get(i).and_then(Value::as_f64).map(|x| x as f32);
            Some(Swatch { name: a.first()?.as_str()?.to_string(), lab: [n(1)?, n(2)?, n(3)?] })
        })
        .collect();
    (!swatches.is_empty()).then_some(Book { name, swatches })
}

fn save_book(app: &mut PhotocraftApp, book: &Book) {
    let colors: Vec<Value> = book.swatches.iter().map(|s| json!([s.name, s.lab[0], s.lab[1], s.lab[2]])).collect();
    let v = json!({"name": book.name, "colors": colors});
    app.session.prefs.edit(|prefs| prefs.dialogs.insert(BOOK_PREF.into(), v));
}

/// "Load…": the riso swatch book (.ase, .aco, .csv), remembered for the next time.
fn load_swatch_book(app: &mut PhotocraftApp) -> Result<Value, String> {
    app.pick_file_bytes_filtered(&["ase", "aco", "csv"], |app, name, bytes| {
        let file = std::path::Path::new(&name).file_name().and_then(|n| n.to_str()).unwrap_or(&name).to_string();
        let swatches = dtf_color::parse_swatch_book(&file, &bytes)?;
        let book = Book { name: file.clone(), swatches };
        save_book(app, &book);
        let n = book.swatches.len();
        if let Some(r) = app.riso.as_mut() {
            r.settings.source = Source::Book;
            r.set_book(Some(book));
        }
        app.ui.status = crate::i18n::fmt(tl!("Swatch book loaded: {name}, {n} colors"), &[("name", &file), ("n", &n.to_string())]);
        Ok(json!({"name": file, "colors": n}))
    })
}

// ---------------------------------------------------------------- opening and actions

/// DTF › Riso Effect…: opens the module on the active document.
pub fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    let st = app.session.active().ok_or("no document")?;
    let (w, h, px) = photocraft_engine::dtf_color_cmds::visual_pixels(&st.doc).map_err(|e| e.to_string())?;
    if !px.iter().any(|q| q[3] >= 0.5) {
        return Err(tl!("No visible pixels to print.").to_string());
    }
    let (doc, name, dpi) = (st.doc.id, st.doc.name.clone(), f64::from(st.doc.resolution_dpi));
    let mut r = Riso::new(doc, &name, (w, h), dpi, &px, load_settings(app), load_book(app));
    if cfg!(test) {
        r.update();
    }
    let inks = r.inks.len();
    app.riso = Some(r);
    Ok(json!({"inks": inks}))
}

/// Menu entry point: DTF › Riso Effect… without parameters opens the module; with parameters the
/// command runs (for automation).
pub fn menu(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    (id == RISO && params.as_object().is_none_or(|o| o.is_empty())).then(|| open(app))
}

pub fn close(app: &mut PhotocraftApp) {
    if let Some(r) = app.riso.take() {
        save_settings(app, &r.settings);
    }
}

/// The module's command on its document, which must still be the active one.
fn checked_params(app: &PhotocraftApp) -> Result<Value, String> {
    let r = app.riso.as_ref().ok_or("the Riso Effect is not open")?;
    if r.active_inks().is_empty() {
        return Err(tl!("No ink to print: turn on at least one ink.").to_string());
    }
    if app.session.active().map(|d| d.doc.id) != Some(r.doc) {
        return Err("the document is no longer the active one".into());
    }
    Ok(r.params())
}

/// "Apply to Active Layer": the print on the active layer (one history step). The module closes.
pub fn apply(app: &mut PhotocraftApp) -> Result<Value, String> {
    let params = checked_params(app)?;
    let v = app.run(RISO, params)?;
    close(app);
    Ok(v)
}

/// "Open as New Document": the visible image printed into a new tab. The module closes.
pub fn open_new(app: &mut PhotocraftApp) -> Result<Value, String> {
    let mut params = checked_params(app)?;
    params["newDocument"] = json!(true);
    let v = app.run(RISO, params)?;
    close(app);
    Ok(v)
}

/// "Export PNG…": where to save, then the visible image printed into that PNG. The module closes.
pub fn export_png(app: &mut PhotocraftApp) -> Result<Value, String> {
    let params = checked_params(app)?;
    let st = app.session.active().ok_or("no document")?;
    let (_, hint) = photocraft_engine::dtf_cmds::riso_name(&st.doc.name, st.path.as_deref());
    if let Some(r) = app.riso.as_ref() {
        let s = r.settings.clone();
        save_settings(app, &s);
    }
    app.pick_save(&hint, move |app, path| {
        let path = std::path::Path::new(&path).with_extension("png").to_string_lossy().into_owned();
        let mut params = params;
        params["output"] = json!(path);
        let v = app.run(RISO, params)?;
        app.riso = None;
        app.ui.status = crate::i18n::fmt(tl!("PNG saved: {path}"), &[("path", &path)]);
        Ok(v)
    })
}

// ---------------------------------------------------------------- drawing

enum Action {
    Close,
    Apply,
    NewDocument,
    Export,
    LoadBook,
}

/// The module, over the main window while it is open.
pub fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let _dtf = crate::dtf_i18n::scope();
    let Some(r) = app.riso.as_ref() else { return };
    // Its document was closed.
    if !app.session.documents().iter().any(|d| d.doc.id == r.doc) {
        app.riso = None;
        return;
    }
    let mut action = None;
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("dtf-riso")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let failed = app.ui.status_error.then(|| app.ui.status.clone()).filter(|s| !s.is_empty());
        let Some(r) = app.riso.as_mut() else { return };
        action = draw(ui, r, screen, failed.as_deref());
    });
    if let Some(r) = app.riso.as_mut()
        && let Some(k) = r.changing
    {
        change_swatch(ctx, r, k);
    }
    if let Some(r) = app.riso.as_mut()
        && r.dirty
    {
        if ctx.input(|i| i.pointer.any_down()) {
            ctx.request_repaint();
        } else {
            r.update();
            ctx.request_repaint();
        }
    }
    let escape = app.riso.as_ref().is_some_and(|r| r.changing.is_none())
        && app.file_dialog.is_none()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escape {
        action = Some(Action::Close);
    }
    let result = match action {
        None => return,
        Some(Action::Close) => {
            close(app);
            return;
        }
        Some(Action::Apply) => apply(app),
        Some(Action::NewDocument) => open_new(app),
        Some(Action::Export) => {
            app.ui.status_error = false;
            export_png(app)
        }
        Some(Action::LoadBook) => load_swatch_book(app),
    };
    match result {
        Err(e) if e != crate::file_dialog::CANCELLED => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
        _ => {}
    }
}

fn draw(ui: &mut egui::Ui, r: &mut Riso, screen: Rect, failed: Option<&str>) -> Option<Action> {
    let t = Tokens::get(ui.ctx());
    let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
    let painter = ui.painter().clone();
    painter.rect_filled(full, 0.0, t.chrome);
    // Title bar.
    let title = Rect::from_min_size(full.min, vec2(full.width(), 40.0));
    painter.rect_filled(title, 0.0, t.dock);
    painter.line_segment([title.left_bottom(), title.right_bottom()], Stroke::new(1.0, t.separator));
    let galley = painter.layout_no_wrap(tl!("Riso Effect").to_string(), crate::theme::semibold(15.0), t.text);
    let title_w = galley.size().x;
    painter.galley(pos2(title.left() + 16.0, title.center().y - galley.size().y / 2.0), galley, t.text);
    let info = format!("{} · {} × {} px · {}", r.name, r.size.0, r.size.1, tl!("the document changes only with Apply to Active Layer"));
    painter.text(pos2(title.left() + 32.0 + title_w, title.center().y), Align2::LEFT_CENTER, info, FontId::proportional(12.5), t.text_dim);
    let footer_h = 56.0;
    let body = Rect::from_min_max(pos2(full.left(), title.bottom()), pos2(full.right(), full.bottom() - footer_h));
    let right = Rect::from_min_max(pos2(body.right() - PANEL_W, body.top()), body.max);
    let left = Rect::from_min_max(body.min, pos2(right.left(), body.bottom()));
    painter.rect_filled(right, 0.0, t.dock);
    painter.line_segment([right.left_top(), right.left_bottom()], Stroke::new(1.0, t.separator));
    preview(ui, r, left);
    let mut action = None;
    let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink2(vec2(0.0, 8.0))));
    egui::ScrollArea::vertical().id_salt("dtf-riso-panel").auto_shrink([false, false]).show(&mut panel, |ui| {
        ui.add_space(4.0);
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(16, 0)).show(ui, |ui| {
            ui.set_width(PANEL_W - 40.0);
            if settings_ui(ui, r) {
                action = Some(Action::LoadBook);
            }
        });
    });
    // Footer.
    let foot = Rect::from_min_max(pos2(full.left(), body.bottom()), full.max);
    painter.rect_filled(foot, 0.0, t.dock);
    painter.line_segment([foot.left_top(), foot.right_top()], Stroke::new(1.0, t.separator));
    let mut buttons = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(16.0, 10.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let ready = r.printed.is_some();
    let export = buttons
        .add_enabled_ui(ready, |ui| crate::widgets::primary_button(ui, tl!("Export PNG…"), 120.0))
        .inner
        .on_hover_text(tl!("The visible image printed into a PNG at the document's size and resolution; the document is not changed."));
    if export.clicked() {
        action = Some(Action::Export);
    }
    if buttons
        .add_enabled(ready, egui::Button::new(tl!("Open as New Document")))
        .on_hover_text(tl!("The visible image printed into a new tab; the document is not changed."))
        .clicked()
    {
        action = Some(Action::NewDocument);
    }
    if buttons
        .add_enabled(ready, egui::Button::new(tl!("Apply to Active Layer")))
        .on_hover_text(tl!("Prints the active layer. Undo with Edit › Undo."))
        .clicked()
    {
        action = Some(Action::Apply);
    }
    if buttons.button(tl!("Close")).clicked() {
        action = Some(Action::Close);
    }
    let note = failed.map(str::to_string).or_else(|| r.error.clone());
    let room = (buttons.min_rect().left() - foot.left() - 40.0).max(80.0);
    let mut status = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(16.0, 10.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    status.set_max_width(room);
    let line = match &note {
        Some(msg) => RichText::new(msg).color(t.danger),
        None => {
            let screen = if r.settings.screen == RisoScreen::Points { tl!("dots") } else { tl!("grain") };
            let text = crate::i18n::fmt(
                tl!("{n} inks · {screen} screen · PNG at {dpi} ppi, transparent background"),
                &[("n", &r.active_inks().len().to_string()), ("screen", screen), ("dpi", &format!("{:.0}", r.dpi))],
            );
            RichText::new(text).color(t.text_dim)
        }
    };
    status.add(egui::Label::new(line).wrap_mode(egui::TextWrapMode::Truncate));
    action
}

/// The preview: Before / After, the print fitted over the garment's colour, zoom and pan.
fn preview(ui: &mut egui::Ui, r: &mut Riso, area: Rect) {
    let t = Tokens::get(ui.ctx());
    let bar = Rect::from_min_size(area.min + vec2(16.0, 10.0), vec2(area.width() - 32.0, 30.0));
    let mut tools = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
    if tools.add(egui::Button::new(tl!("Before")).selected(r.before)).clicked() {
        r.before = true;
    }
    if tools.add(egui::Button::new(tl!("After")).selected(!r.before)).clicked() {
        r.before = false;
    }
    let view = Rect::from_min_max(pos2(area.left() + 16.0, bar.bottom() + 10.0), pos2(area.right() - 16.0, area.bottom() - 34.0));
    ui.painter().rect_filled(view, 4.0, t.canvas);
    ui.painter().text(
        pos2(view.left(), view.bottom() + 16.0),
        Align2::LEFT_CENTER,
        tl!("Preview over the garment's color · the PNG has a transparent background"),
        FontId::proportional(12.0),
        t.text_dim,
    );
    if view.width() < 60.0 || view.height() < 60.0 {
        return;
    }
    let frame = view.shrink(16.0);
    let (iw, ih) = (r.w.max(1) as f32, r.h.max(1) as f32);
    let k = (frame.width() / iw).min(frame.height() / ih);
    let base = vec2(iw * k, ih * k);
    let resp = ui.interact(frame, ui.scope_id().with("dtf-riso-view"), Sense::click_and_drag());
    if resp.hovered() && r.zoom > 1.0 {
        ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }
    if resp.dragged() {
        let d = resp.drag_delta();
        r.center[0] -= d.x / (base.x * r.zoom);
        r.center[1] -= d.y / (base.y * r.zoom);
    }
    if resp.double_clicked() {
        r.zoom = if r.zoom > 1.0 { 1.0 } else { 2.0 };
    }
    let (zw, zh) = (base.x * r.zoom, base.y * r.zoom);
    let keep = |c: f32, image: f32, room: f32| if image <= room { 0.5 } else { c.clamp(room / 2.0 / image, 1.0 - room / 2.0 / image) };
    r.center = [keep(r.center[0], zw, frame.width()), keep(r.center[1], zh, frame.height())];
    let rect = Rect::from_min_size(frame.center() - vec2(r.center[0] * zw, r.center[1] * zh), vec2(zw, zh));
    let painter = ui.painter_at(frame);
    painter.rect_filled(rect.intersect(frame), 0.0, c32(r.settings.textile_rgb()));
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let tex = if r.before { Some(r.original_texture(ui.ctx())) } else { r.result_texture(ui.ctx()) };
    if let Some(tex) = tex {
        painter.image(tex.id(), rect, uv, Color32::WHITE);
    }
    // − / zoom / + / fit, at the bottom right of the preview.
    let zr = Rect::from_min_size(pos2(view.right() - 230.0, view.bottom() - 40.0), vec2(220.0, 30.0));
    ui.painter().rect_filled(zr, 6.0, t.card);
    let mut zbar = ui.new_child(egui::UiBuilder::new().max_rect(zr.shrink2(vec2(6.0, 2.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    zbar.spacing_mut().item_spacing.x = 4.0;
    let max = ZOOMS.last().copied().unwrap_or(1.0);
    if zbar.add_enabled(r.zoom < max, egui::Button::new("+")).on_hover_text(tl!("Zoom In")).clicked() {
        r.zoom = ZOOMS.iter().copied().find(|s| *s > r.zoom + 1e-3).unwrap_or(max);
    }
    zbar.add(egui::Label::new(RichText::new(format!("{:.0} %", r.zoom * 100.0)).color(t.text)).wrap_mode(egui::TextWrapMode::Extend));
    if zbar.add_enabled(r.zoom > 1.0, egui::Button::new("−")).on_hover_text(tl!("Zoom Out")).clicked() {
        r.zoom = ZOOMS.iter().rev().copied().find(|s| *s < r.zoom - 1e-3).unwrap_or(1.0);
    }
    if zbar.add_enabled(r.zoom > 1.0, egui::Button::new(tl!("Fit on Screen"))).clicked() {
        r.zoom = 1.0;
        r.center = [0.5, 0.5];
    }
}

fn patch(ui: &mut egui::Ui, rgb: [u8; 3], size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    ui.painter().rect_filled(rect, 2.0, c32(rgb));
    ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, Tokens::get(ui.ctx()).field_border), egui::StrokeKind::Inside);
    resp
}

/// The settings panel. True when "Load…" was clicked.
fn settings_ui(ui: &mut egui::Ui, r: &mut Riso) -> bool {
    let t = Tokens::get(ui.ctx());
    let section = |ui: &mut egui::Ui, title: &str| {
        ui.add_space(10.0);
        ui.label(RichText::new(title).font(crate::theme::semibold(13.0)));
        ui.add_space(2.0);
    };
    crate::dtf_help::sheet_toggle(ui, &mut r.help, RISO);
    let mut load = false;
    let mut changed = false;
    // ---- Inks
    section(ui, tl!("Inks"));
    egui::Grid::new("dtf-riso-inks-settings").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
        let label = ui.label(tl!("Number of Inks"));
        let mut count = r.settings.count;
        if ui.add(egui::Slider::new(&mut count, MIN_INKS..=MAX_INKS)).labelled_by(label.id).changed() && count != r.settings.count {
            r.settings.count = count;
            r.choose_inks();
        }
        ui.end_row();
        ui.label(tl!("Ink Choice"));
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(tl!("Auto")).selected(r.settings.source == Source::Auto)).on_hover_text(tl!("The visual's main colors.")).clicked()
                && r.settings.source != Source::Auto
            {
                r.settings.source = Source::Auto;
                r.choose_inks();
            }
            let has_book = r.book.is_some();
            if ui
                .add_enabled(has_book, egui::Button::new(tl!("Swatch Book")).selected(r.settings.source == Source::Book))
                .on_hover_text(tl!("The nearest colors of the riso swatch book."))
                .on_disabled_hover_text(tl!("Load a riso swatch book first."))
                .clicked()
                && r.settings.source != Source::Book
            {
                r.settings.source = Source::Book;
                r.choose_inks();
            }
        });
        ui.end_row();
    });
    ui.horizontal(|ui| {
        let book =
            r.book.as_ref().map_or_else(|| tl!("Swatch book: none loaded").to_string(), |b| crate::i18n::fmt(tl!("Swatch book: {name}"), &[("name", &b.name)]));
        ui.label(RichText::new(book).small().color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            load = ui.button(tl!("Load…")).on_hover_text(tl!("A riso swatch book (.ase, .aco, .csv), remembered for the next time.")).clicked();
        });
    });
    if r.inks.len() < r.settings.count as usize {
        let found = crate::i18n::fmt(tl!("The visual has {n} main colors: {n} inks."), &[("n", &r.inks.len().to_string())]);
        ui.label(RichText::new(found).small().color(t.text_faint));
    }
    ui.add_space(4.0);
    let mut swap: Option<(usize, bool)> = None;
    egui::Grid::new("dtf-riso-inks").num_columns(5).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
        ui.label("");
        ui.label(RichText::new(tl!("Ink")).small().color(t.text_dim));
        ui.label(RichText::new(tl!("Opacity")).small().color(t.text_dim));
        ui.label(RichText::new(tl!("Order")).small().color(t.text_dim));
        ui.label("");
        ui.end_row();
        let n = r.inks.len();
        let book = r.settings.source == Source::Book;
        for (k, ink) in r.inks.iter_mut().enumerate() {
            changed |= ui.checkbox(&mut ink.on, "").on_hover_text(tl!("Printed or left out.")).changed();
            ui.horizontal(|ui| {
                if book {
                    if patch(ui, ink.rgb, 20.0).on_hover_text(tl!("Change…")).clicked() {
                        r.changing = Some(k);
                    }
                } else {
                    let mut c = ink.rgb;
                    if egui::color_picker::color_edit_button_srgb(ui, &mut c).changed() && c != ink.rgb {
                        ink.rgb = c;
                        ink.name = None;
                        changed = true;
                    }
                }
                let label = match &ink.name {
                    Some(name) => format!("{name}  {}", hex(ink.rgb)),
                    None => hex(ink.rgb),
                };
                ui.label(RichText::new(label).color(t.text));
            });
            changed |= ui.add(egui::DragValue::new(&mut ink.opacity).range(0.0..=100.0).speed(1.0).suffix(" %")).changed();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if ui.add_enabled(k > 0, egui::Button::new("▲").small()).on_hover_text(tl!("Printed earlier")).clicked() {
                    swap = Some((k, true));
                }
                if ui.add_enabled(k + 1 < n, egui::Button::new("▼").small()).on_hover_text(tl!("Printed later")).clicked() {
                    swap = Some((k, false));
                }
            });
            ui.label(RichText::new(crate::i18n::fmt(tl!("pass {n}"), &[("n", &(k + 1).to_string())])).small().color(t.text_faint));
            ui.end_row();
        }
    });
    if let Some((k, up)) = swap {
        r.move_ink(k, up);
    }
    // ---- Screen
    section(ui, tl!("Screen"));
    egui::Grid::new("dtf-riso-screen").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
        ui.label(tl!("Type"));
        ui.horizontal(|ui| {
            for (screen, label) in [(RisoScreen::Grain, tl!("Grain")), (RisoScreen::Points, tl!("Dots"))] {
                if ui.add(egui::Button::new(label).selected(r.settings.screen == screen)).clicked() && r.settings.screen != screen {
                    r.settings.screen = screen;
                    changed = true;
                }
            }
        });
        ui.end_row();
        let label = ui.label(tl!("Linescreen"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.lpi, 10.0..=60.0).step_by(1.0).suffix(" lpi")).labelled_by(label.id).changed();
        ui.end_row();
        let label = ui.label(tl!("Minimum Dot"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.min_dot, 0.0..=30.0).step_by(1.0).suffix(" %")).labelled_by(label.id).changed();
        ui.end_row();
    });
    ui.label(
        RichText::new(tl!("Angles offset automatically per ink. The minimum dot avoids isolated dots that hold badly in DTF.")).small().color(t.text_faint),
    );
    // ---- Registration
    section(ui, tl!("Registration"));
    egui::Grid::new("dtf-riso-registration").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
        let label = ui.label(tl!("Largest Shift"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.offset, 0.0..=2.0).step_by(0.1).fixed_decimals(1).suffix(" mm")).labelled_by(label.id).changed();
        ui.end_row();
        let label = ui.label(tl!("Largest Turn"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.rotation, 0.0..=2.0).step_by(0.1).fixed_decimals(1).suffix("°")).labelled_by(label.id).changed();
        ui.end_row();
    });
    if ui.button(tl!("New Draw")).on_hover_text(tl!("Another shift and turn of the inks, and other textures.")).clicked() {
        r.seed = r.seed.wrapping_add(1);
        changed = true;
    }
    // ---- Texture
    section(ui, tl!("Texture"));
    egui::Grid::new("dtf-riso-texture").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
        let label = ui.label(tl!("Ink Grain"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.grain, 0.0..=100.0).step_by(1.0).suffix(" %")).labelled_by(label.id).changed();
        ui.end_row();
        let label = ui.label(tl!("Ink Voids"));
        changed |= ui.add(egui::Slider::new(&mut r.settings.voids, 0.0..=100.0).step_by(1.0).suffix(" %")).labelled_by(label.id).changed();
        ui.end_row();
    });
    changed |= ui.checkbox(&mut r.settings.roller, tl!("Roller Marks")).changed();
    // ---- Preview
    section(ui, tl!("Preview"));
    ui.horizontal(|ui| {
        ui.label(tl!("Garment Color"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (k, (name, rgb)) in TEXTILES.iter().enumerate().rev() {
                let on = r.settings.textile == Some(k);
                let resp = patch(ui, *rgb, 22.0).on_hover_text(tl!(name));
                if on {
                    ui.painter().rect_stroke(resp.rect.expand(2.0), 3.0, Stroke::new(2.0, t.accent), egui::StrokeKind::Outside);
                }
                if resp.clicked() {
                    r.settings.textile = Some(k);
                }
            }
        });
    });
    ui.horizontal(|ui| {
        ui.label(tl!("Free Color"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut c = r.settings.free;
            let resp = egui::color_picker::color_edit_button_srgb(ui, &mut c);
            if resp.changed() {
                r.settings.free = c;
                r.settings.textile = None;
            }
            if r.settings.textile.is_none() {
                ui.painter().rect_stroke(resp.rect.expand(2.0), 3.0, Stroke::new(2.0, t.accent), egui::StrokeKind::Outside);
            }
            ui.label(RichText::new(hex(r.settings.free)).small().color(t.text_dim));
        });
    });
    ui.add_space(12.0);
    if changed {
        r.dirty = true;
    }
    load
}

/// The swatch picker for ink `k` ("Change…"): the riso swatch book's colours nearest to it.
fn change_swatch(ctx: &egui::Context, r: &mut Riso, k: usize) {
    let Some(ink) = r.inks.get(k) else {
        r.changing = None;
        return;
    };
    let rgb = ink.rgb;
    let current = r.book.as_ref().and_then(|b| b.swatches.iter().position(|s| Some(&s.name) == ink.name.as_ref()));
    let mut search = std::mem::take(&mut r.search);
    let pick = analyzer::swatch_picker(ctx, "dtf-riso-change", rgb, analyzer::lab8(rgb), current, r.book.as_ref(), &mut search, false);
    r.search = search;
    match pick {
        Pick::Open => {}
        Pick::Close => {
            r.changing = None;
            r.search.clear();
        }
        Pick::Chosen(choice) => {
            let swatch = choice.and_then(|i| r.book.as_ref().and_then(|b| b.swatches.get(i)).cloned());
            if let (Some(s), Some(ink)) = (swatch, r.inks.get_mut(k)) {
                ink.rgb = rgb8(dtf_color::swatch_rgb(&s));
                ink.name = Some(s.name);
                r.dirty = true;
            }
            r.changing = None;
            r.search.clear();
        }
        Pick::Free(c) => {
            if let Some(ink) = r.inks.get_mut(k) {
                ink.rgb = c;
                ink.name = None;
                r.dirty = true;
            }
            r.changing = None;
            r.search.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visual() -> Vec<[f32; 4]> {
        let (w, h) = (60usize, 40usize);
        (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                if x < 25 {
                    [0.91, 0.27, 0.49, 1.0]
                } else if y < 20 {
                    [0.18, 0.44, 0.71, 1.0]
                } else if x < 50 {
                    [0.95, 0.76, 0.19, 1.0]
                } else {
                    [0.0; 4]
                }
            })
            .collect()
    }

    fn riso(settings: Settings, book: Option<Book>) -> Riso {
        Riso::new(photocraft_doc::DocId::fresh(), "logo.png", (60, 40), 300.0, &visual(), settings, book)
    }

    #[test]
    fn auto_inks_are_the_visuals_colours_and_the_params_follow_the_list() {
        let mut r = riso(Settings::default(), None);
        assert_eq!(r.inks.len(), 3, "{:?}", r.inks);
        assert!(r.inks.iter().any(|i| i.rgb == [232, 69, 125] || i.rgb == rgb8([0.91, 0.27, 0.49])));
        r.inks[1].on = false;
        r.inks[0].opacity = 50.0;
        let p = r.params();
        assert_eq!(p["inks"].as_array().unwrap().len(), 2);
        assert_eq!(p["inks"][0]["opacity"], json!(50.0));
        assert_eq!(p["screen"], "grain");
        // Printed after the next ink once moved down.
        r.inks[1].on = true;
        r.move_ink(0, false);
        assert_eq!(r.params()["inks"][1]["opacity"], json!(50.0));
        r.move_ink(0, true); // already first: nothing
        r.move_ink(99, false);
    }

    #[test]
    fn the_preview_prints_opaque_or_clear_and_needs_an_ink() {
        let mut r = riso(Settings::default(), None);
        r.update();
        let px = r.printed().unwrap();
        assert!(px.iter().all(|p| p[3] == 0.0 || p[3] == 1.0));
        assert!(px.iter().filter(|p| p[3] == 1.0).count() > px.len() / 2);
        for ink in &mut r.inks {
            ink.on = false;
        }
        r.update();
        assert!(r.printed().is_none() && r.error.is_some());
    }

    #[test]
    fn book_inks_are_distinct_swatches() {
        let book = Book {
            name: "riso.csv".into(),
            swatches: vec![
                Swatch { name: "A".into(), lab: photocraft_color::convert::srgb_to_lab([0.9, 0.3, 0.5]) },
                Swatch { name: "B".into(), lab: photocraft_color::convert::srgb_to_lab([0.2, 0.4, 0.7]) },
                Swatch { name: "C".into(), lab: photocraft_color::convert::srgb_to_lab([0.95, 0.8, 0.2]) },
            ],
        };
        let r = riso(Settings { source: Source::Book, ..Settings::default() }, Some(book));
        let names: Vec<_> = r.inks.iter().filter_map(|i| i.name.clone()).collect();
        assert_eq!(names.len(), 3);
        assert!(names.contains(&"A".to_string()) && names.contains(&"B".to_string()) && names.contains(&"C".to_string()));
        // Without a book the source falls back to Auto.
        let r = riso(Settings { source: Source::Book, ..Settings::default() }, None);
        assert_eq!(r.settings.source, Source::Auto);
    }

    #[test]
    fn hostile_saved_settings_are_brought_back_in_range() {
        let s = Settings { count: 99, lpi: f32::NAN, offset: 50.0, textile: Some(42), ..Settings::default() }.sanitized();
        assert_eq!(s.count, MAX_INKS);
        assert_eq!(s.lpi, 25.0);
        assert_eq!(s.offset, 2.0);
        assert_eq!(s.textile, Some(0));
    }

    /// The DTF menu opens the module on the visible image; Apply prints the active layer (one
    /// history step) and closes; Open as New Document leaves the document as it is.
    #[test]
    fn the_menu_opens_the_module_and_its_actions_print() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        let ctx = egui::Context::default();
        let ids: Vec<&str> = crate::menu_catalog::CATALOG.iter().filter(|(path, _, _, _)| path == &["DTF"]).map(|(_, _, _, id)| *id).collect();
        assert!(ids.contains(&RISO), "in the DTF menu");
        app.run("file.new", json!({"width": 40, "height": 40, "resolution": 300, "background": "transparent"})).unwrap();
        app.run("select.rect", json!({"x": 5, "y": 5, "width": 30, "height": 30})).unwrap();
        app.run("edit.fill", json!({"color": "#e8457c"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        crate::menus::invoke(&mut app, &ctx, RISO, json!({})).unwrap();
        assert!(app.riso.is_some());
        assert!(!crate::menus::modal_allows(&app, "filter.blur.gaussianBlur"), "modal like the other modules");
        assert!(app.riso.as_ref().unwrap().printed().is_some());
        // Into a new document: the source stays.
        let docs = app.session.documents().len();
        open_new(&mut app).unwrap();
        assert_eq!(app.session.documents().len(), docs + 1);
        assert!(app.riso.is_none());
        // Back on the source: Apply.
        assert!(app.session.set_active(0));
        let before = app.session.active().unwrap().history.entries().len();
        crate::menus::invoke(&mut app, &ctx, RISO, json!({})).unwrap();
        apply(&mut app).unwrap();
        assert!(app.riso.is_none());
        assert_eq!(app.session.active().unwrap().history.entries().len(), before + 1);
        // Nothing visible: refused.
        app.run("file.new", json!({"width": 10, "height": 10, "resolution": 300, "background": "transparent"})).unwrap();
        assert!(crate::menus::invoke(&mut app, &ctx, RISO, json!({})).is_err());
    }

    /// Screenshot for review (`RISO_VISUALS=<folder>`), in French.
    #[test]
    fn capture_riso() {
        let Some(dir) = std::env::var_os("RISO_VISUALS").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let _fr = crate::i18n::language_scope(crate::i18n::Lang::from_pref("fr"));
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).wgpu().build_eframe(move |cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            crate::dtf_panel::dtf_craft_startup(&mut app);
            app.run("file.new", json!({"width": 1200, "height": 1200, "resolution": 300, "background": "transparent"})).unwrap();
            for (x, y, w, hh, c) in [(150, 150, 600, 600, "#e8457c"), (450, 450, 600, 600, "#2f6fb5"), (100, 800, 500, 300, "#f2c230")] {
                app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": hh})).unwrap();
                app.run("edit.fill", json!({"color": c})).unwrap();
            }
            app.run("select.deselect", json!({})).unwrap();
            let ctx = cc.egui_ctx.clone();
            crate::menus::invoke(&mut app, &ctx, RISO, json!({})).unwrap();
            app.beta = Default::default();
            app
        });
        h.state_mut().session.prefs.edit(|p| p.interface.language = "fr".into());
        h.run_steps(8);
        h.render().unwrap().save(dir.join("riso.png")).unwrap();
    }
}
