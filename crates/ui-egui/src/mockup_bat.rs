// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! Mockup › Proof Sheet (bon à tirer): the section of the right column, the neckline marker, the
//! workshop's details and the sheet itself (`bat_pdf`), one page per visual.
//!
//! * The sheet's client, reference, number (BAT-yyyy-mm-nnn when left empty), product and
//!   quantity; each sheet stands alone.
//! * Per visual: its placement (a list), its colours (found on the visual, editable: hex), and
//!   the logo the sheet shows: the visual itself, the open document, or an Illustrator / PDF
//!   file. A PDF or Illustrator logo is placed as it is, vector; nothing is converted.
//! * The neckline marker (Photo Scale card): one click on the photo; the sheet then gives the
//!   visual's top below the neckline and its centre from the axis through it.
//! * The workshop's details (logo, name, address, phone, email, website, SIRET / VAT, its own
//!   note) are kept in the preferences ([`WORKSHOP_PREF`]): the sheet's header and footer.

use std::sync::Arc;

use photocraft_algo::dtf_color;
use serde::{Deserialize, Serialize};

use egui::{Color32, Rect as ERect, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use photocraft_engine::gang_sheet_cmds::Visual;
use photocraft_engine::mockup_cmds as cmd;
use serde_json::{Value, json};

use super::{Actions, GREEN, MAGENTA, MockupDialog, Origin, point, ready, set_status, toggle_button};
use crate::PhotocraftApp;
use crate::bat_pdf::{Art, Bat, BatColor, BatPage, Workshop};
use crate::file_dialog::{FileDialogAnswer, FileDialogRequest};
use crate::theme::Tokens;
use crate::widgets;

/// The placements offered (English keys, translated).
pub(super) const PLACES: [&str; 9] =
    ["Neck", "Heart (child)", "Heart (adult)", "Back (child)", "Back (adult)", "Front", "Left Sleeve", "Right Sleeve", "Other"];
/// The workshop's details, in the preferences.
pub(crate) const WORKSHOP_PREF: &str = "dtfCraft.batWorkshop";
/// The last sheet number given: `{"month": "2026-12", "n": 4}`.
pub(crate) const COUNTER_PREF: &str = "dtfCraft.batCounter";
/// Colours found on a visual at first.
const FOUND_COLORS: usize = 6;
const MAX_FIELD: usize = 200;
/// A visual drawn as an image on the sheet: at most this many pixels a side.
const IMAGE_SIDE: u32 = 1600;

/// The workshop's details as the preferences keep them; `logo` is a file's path.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkshopPrefs {
    pub logo: String,
    pub name: String,
    pub address: String,
    pub phone: String,
    pub email: String,
    pub website: String,
    pub siret: String,
    pub note: String,
}

/// The sheet's own fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct BatForm {
    pub(super) client: String,
    pub(super) reference: String,
    pub(super) number: String,
    pub(super) product: String,
    pub(super) quantity: String,
}

/// The logo a visual's page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum LogoSource {
    /// The visual itself (vector when it comes from a PDF or Illustrator file).
    #[default]
    Visual,
    /// The document open when it was chosen, flattened.
    Document { name: String, image: Arc<(usize, usize, Vec<u8>)> },
    /// A PDF or Illustrator file, placed as it is.
    File(String),
}

/// A visual's sheet settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ItemBat {
    pub(super) place: usize,
    /// Its colours as hex (none: not looked for yet).
    pub(super) colors: Option<Vec<String>>,
    pub(super) logo: LogoSource,
}

impl Default for ItemBat {
    fn default() -> Self {
        ItemBat { place: 2, colors: None, logo: LogoSource::Visual }
    }
}

/// The section's state, kept with the window.
#[derive(Clone, Debug, Default)]
pub(super) struct BatState {
    pub(super) form: BatForm,
    /// The neckline marker (photo pixels) and whether the next click places it.
    pub(super) neck: Option<[f64; 2]>,
    pub(super) placing_neck: bool,
    /// The workshop's details being edited (the panel is open).
    pub(super) workshop: Option<WorkshopPrefs>,
}

pub(crate) fn workshop_prefs(app: &PhotocraftApp) -> WorkshopPrefs {
    app.session.prefs().dialogs.get(WORKSHOP_PREF).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

fn save_workshop(app: &mut PhotocraftApp, w: &WorkshopPrefs) {
    let v = serde_json::to_value(w).unwrap_or(Value::Null);
    app.session.prefs.edit(|p| p.dialogs.insert(WORKSHOP_PREF.into(), v));
}

/// The next sheet number for `month` ("2026-12"): BAT-2026-12-001, then 002…
fn next_number(app: &mut PhotocraftApp, month: &str) -> String {
    let v = app.session.prefs().dialogs.get(COUNTER_PREF).cloned().unwrap_or(Value::Null);
    let n = if v.get("month").and_then(Value::as_str) == Some(month) { v.get("n").and_then(Value::as_u64).unwrap_or(0) + 1 } else { 1 };
    let saved = json!({"month": month, "n": n});
    app.session.prefs.edit(|p| p.dialogs.insert(COUNTER_PREF.into(), saved));
    format!("BAT-{month}-{n:03}")
}

/// dd/mm/yyyy → yyyy-mm.
fn month_of(date: &str) -> String {
    let parts: Vec<&str> = date.split('/').collect();
    match parts.as_slice() {
        [_, m, y] => format!("{y}-{m}"),
        _ => "0000-00".into(),
    }
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// Straight RGBA8 of a visual, at most `side` pixels a side.
fn visual_rgba(v: &Visual, side: u32) -> (usize, usize, Vec<u8>) {
    let (w, h) = (v.width.max(1), v.height.max(1));
    let k = (f64::from(side) / f64::from(w.max(h))).min(1.0);
    let src = photocraft_geom::Rect::new(0, 0, w as i32, h as i32);
    let (surf, r) = if k < 1.0 {
        let s = photocraft_algo::resample::resize_surface(&v.pixels, k, k, photocraft_algo::resample::Resample::BicubicAutomatic);
        (s, photocraft_algo::resample::scaled_rect(src, k, k))
    } else {
        (v.pixels.clone(), src)
    };
    let (pw, ph) = (r.width().max(1) as usize, r.height().max(1) as usize);
    let mut px = vec![[0u8; 4]; pw * ph];
    surf.read_rgba8_into(photocraft_geom::Rect::new(r.x0, r.y0, r.x0 + pw as i32, r.y0 + ph as i32), &mut px);
    (pw, ph, px.into_iter().flatten().collect())
}

/// The visual's main colours (hex), its transparent pixels left out.
pub(super) fn found_colors(v: &Visual) -> Vec<String> {
    let (_, _, px) = visual_rgba(v, 400);
    let f: Vec<[f32; 4]> =
        px.chunks_exact(4).map(|q| [f32::from(q[0]) / 255.0, f32::from(q[1]) / 255.0, f32::from(q[2]) / 255.0, f32::from(q[3]) / 255.0]).collect();
    dtf_color::analyze(&f, FOUND_COLORS, 6.0, 0.02).iter().map(|c| dtf_color::hex(c.rgb)).collect()
}

/// A PDF or Illustrator file read for the sheet: its bytes, checked to have PDF content.
fn pdf_art(path: &str) -> Result<Art, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if !bytes.starts_with(b"%PDF-") {
        let name = std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        return Err(crate::i18n::fmt(
            tl!("{name}: this Illustrator file has no PDF content: save it again with “Create PDF Compatible File” checked, or as a PDF"),
            &[("name", &name)],
        ));
    }
    Ok(Art::Vector { bytes: Arc::new(bytes), page: 1 })
}

/// The workshop's logo: vector from a PDF or Illustrator file, else the image (PNG, SVG).
fn workshop_logo(path: &str) -> Result<Option<Art>, String> {
    if path.trim().is_empty() {
        return Ok(None);
    }
    if cmd::is_pdf_file(path) {
        return pdf_art(path).map(Some);
    }
    let (v, _) = cmd::load_visual_file(path, 1).map_err(|e| e.to_string())?;
    let (w, h, px) = visual_rgba(&v, 800);
    Ok(Some(Art::Image(w, h, px)))
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Where the visual sits from the neckline: its top below (or above) it, its centre from the
/// vertical axis through it (as the photo shows it).
pub(super) fn position_text(outline: &[[f64; 2]], neck: [f64; 2], ppcm: f64) -> String {
    let top = outline.iter().map(|q| q[1]).fold(f64::MAX, f64::min);
    let cx = outline.iter().map(|q| q[0]).sum::<f64>() / outline.len().max(1) as f64;
    let (dy, dx) = ((top - neck[1]) / ppcm, (cx - neck[0]) / ppcm);
    let d = |v: f64| crate::color_sheet::decimal(v.abs(), 1);
    let vertical = if dy >= 0.0 {
        crate::i18n::fmt(tl!("top {d} cm below the neckline"), &[("d", &d(dy))])
    } else {
        crate::i18n::fmt(tl!("top {d} cm above the neckline"), &[("d", &d(dy))])
    };
    let horizontal = if dx.abs() < 0.25 {
        tl!("centred on the axis").to_string()
    } else if dx < 0.0 {
        crate::i18n::fmt(tl!("centre {d} cm left of the axis (front view)"), &[("d", &d(dx))])
    } else {
        crate::i18n::fmt(tl!("centre {d} cm right of the axis (front view)"), &[("d", &d(dx))])
    };
    format!("{vertical}, {horizontal}")
}

/// The sheet's content from the window and the preferences. `number` is given when left empty.
pub(super) fn build(app: &mut PhotocraftApp) -> Result<Bat, String> {
    let book = crate::color_analyzer_ui::load_book(app);
    let prefs = workshop_prefs(app);
    let date = crate::color_sheet::today();
    let d = app.mockup.as_mut().ok_or("Mockup isn't open")?;
    let ppcm = d.ppcm().ok_or(tl!("Set the scale first"))?;
    if d.items.is_empty() {
        return Err(tl!("Add a visual first").to_string());
    }
    let ph = d.photo.as_ref().ok_or(tl!("Load a photo first"))?;
    let k = ph.k;
    let (mw, mh, mockup) = d.compose_preview().ok_or(tl!("Load a photo first"))?;
    let mockup = (mw, mh, mockup);
    let neck = d.bat.neck;
    let mut pages = Vec::new();
    for it in &mut d.items {
        if it.bat.colors.is_none() {
            it.bat.colors = Some(found_colors(&it.visual));
        }
        let outline = it.outline();
        let (w, h) = it.size_px();
        let (width_cm, height_cm) = (w / ppcm, h / ppcm);
        let visual_file = match &it.origin {
            Origin::File(path, page) => Some((path.clone(), *page)),
            Origin::Document(_) => None,
        };
        let (logo, file) = match &it.bat.logo {
            LogoSource::Visual => match &visual_file {
                Some((path, page)) if cmd::is_pdf_file(path) => match pdf_art(path)? {
                    Art::Vector { bytes, .. } => (Art::Vector { bytes, page: *page }, file_name(path)),
                    art => (art, file_name(path)),
                },
                _ => {
                    let (iw, ih, px) = visual_rgba(&it.visual, IMAGE_SIDE);
                    (Art::Image(iw, ih, px), visual_file.as_ref().map_or_else(|| it.visual.name.clone(), |(p, _)| file_name(p)))
                }
            },
            LogoSource::Document { name, image } => (Art::Image(image.0, image.1, image.2.clone()), name.clone()),
            LogoSource::File(path) => (pdf_art(path)?, file_name(path)),
        };
        let resolution = if matches!(logo, Art::Vector { .. }) {
            tl!("vector").to_string()
        } else {
            let ppi = f64::from(it.visual.width) / (width_cm / 2.54).max(1e-6);
            crate::i18n::fmt(tl!("{ppi} ppi at this size"), &[("ppi", &format!("{}", ppi.round() as i64))])
        };
        let colors = it
            .bat
            .colors
            .clone()
            .unwrap_or_default()
            .iter()
            .filter_map(|h| parse_hex(h))
            .map(|rgb| {
                let swatch = book.as_ref().and_then(|b| {
                    let lab = photocraft_color::convert::srgb_to_lab(rgb.map(|v| f32::from(v) / 255.0));
                    dtf_color::nearest_swatch(&b.swatches, lab).and_then(|(i, _)| b.swatches.get(i)).map(|s| s.name.clone())
                });
                BatColor { rgb, swatch }
            })
            .collect();
        pages.push(BatPage {
            mockup: mockup.clone(),
            outline: outline.iter().map(|q| [q[0] * k, q[1] * k]).collect(),
            neck: neck.map(|n| [n[0] * k, n[1] * k]),
            width_cm,
            height_cm,
            placement: tl!(PLACES.get(it.bat.place).copied().unwrap_or("Other")).to_string(),
            position: neck.map(|n| position_text(&outline, n, ppcm)),
            resolution,
            file_name: file,
            logo,
            colors,
        });
    }
    let form = d.bat.form.clone();
    let workshop = Workshop {
        logo: workshop_logo(&prefs.logo)?,
        name: prefs.name,
        address: prefs.address,
        phone: prefs.phone,
        email: prefs.email,
        website: prefs.website,
        siret: prefs.siret,
        note: prefs.note,
    };
    let number = if form.number.trim().is_empty() { next_number(app, &month_of(&date)) } else { form.number.trim().to_string() };
    Ok(Bat { number, date, client: form.client, reference: form.reference, product: form.product, quantity: form.quantity, workshop, pages })
}

/// Builds the sheet and writes it to `path`; the number given is kept in the field until the
/// window is closed.
pub(super) fn write_to(app: &mut PhotocraftApp, path: &str) -> Result<Value, String> {
    let bat = build(app)?;
    let bytes = crate::bat_pdf::pdf(&bat)?;
    std::fs::write(path, &bytes).map_err(|e| format!("{path}: {e}"))?;
    if let Some(d) = app.mockup.as_mut() {
        d.bat.form.number = bat.number.clone();
    }
    Ok(json!({"path": path, "pages": bat.pages.len(), "number": bat.number, "bytes": bytes.len()}))
}

/// Create the Sheet (PDF)…: asks where, writes it, opens it.
pub(super) fn create(app: &mut PhotocraftApp) {
    let number = app.mockup.as_ref().map(|d| d.bat.form.number.trim().to_string()).unwrap_or_default();
    let suggested = if number.is_empty() { format!("{}.pdf", tl!("Proof Sheet")) } else { format!("{number}.pdf") };
    let r = app.pick_save(&suggested, |app, path| {
        let path = std::path::Path::new(&path).with_extension("pdf").to_string_lossy().into_owned();
        let v = write_to(app, &path)?;
        if let Some(open) = app.services.open_url.as_ref() {
            let _ = open(&path);
        }
        set_status(app, crate::i18n::fmt(tl!("Proof sheet saved: {path}"), &[("path", &path)]));
        Ok(v)
    });
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        set_status(app, e);
    }
}

/// The open document, flattened, as the selected visual's sheet logo.
pub(super) fn logo_from_document(app: &mut PhotocraftApp) -> Result<(), String> {
    let st = app.session.active().ok_or(tl!("Open a document first"))?;
    let name = st.path.as_deref().map(file_name).unwrap_or_else(|| st.doc.name.clone());
    let img = photocraft_compose::thumbnail(&st.doc, IMAGE_SIDE);
    let image = Arc::new((img.width as usize, img.height as usize, img.pixels.clone()));
    let d = app.mockup.as_mut().ok_or("Mockup isn't open")?;
    let i = d.selected.ok_or(tl!("Select a visual first"))?;
    let it = d.items.get_mut(i).ok_or("no such visual")?;
    it.bat.logo = LogoSource::Document { name, image };
    Ok(())
}

pub(super) fn logo_from_file(app: &mut PhotocraftApp, path: &str) -> Result<(), String> {
    pdf_art(path)?;
    let d = app.mockup.as_mut().ok_or("Mockup isn't open")?;
    let i = d.selected.ok_or(tl!("Select a visual first"))?;
    d.items.get_mut(i).ok_or("no such visual")?.bat.logo = LogoSource::File(path.to_string());
    Ok(())
}

fn pick_logo(app: &mut PhotocraftApp) {
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    let r = app.ask_file(FileDialogRequest::Open { multiple: false, initial_dir, extensions: Some(vec!["ai".into(), "pdf".into()]) }, |app, answer| {
        if let FileDialogAnswer::Paths(p) = answer
            && let Some(p) = p.first()
            && let Err(e) = logo_from_file(app, p)
        {
            set_status(app, e);
        }
        Ok(Value::Null)
    });
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        set_status(app, e);
    }
}

fn pick_workshop_logo(app: &mut PhotocraftApp) {
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    let ext = ["png", "svg", "ai", "pdf"].iter().map(|e| e.to_string()).collect();
    let r = app.ask_file(FileDialogRequest::Open { multiple: false, initial_dir, extensions: Some(ext) }, |app, answer| {
        if let FileDialogAnswer::Paths(p) = answer
            && let Some(p) = p.first()
            && let Some(w) = app.mockup.as_mut().and_then(|d| d.bat.workshop.as_mut())
        {
            w.logo = p.clone();
        }
        Ok(Value::Null)
    });
    if let Err(e) = r
        && e != crate::file_dialog::CANCELLED
    {
        set_status(app, e);
    }
}

// ---------------------------------------------------------------- the control channel

/// `ui.bat` keys: `form` {client, reference, number, product, quantity}, `neck` ([x, y] or
/// null), `visual` {index, placement, colors, logo: "visual" | "document" | path}, `workshop`
/// {logo, name, …} (saved), `export` (a path).
pub(super) fn control(app: &mut PhotocraftApp, v: &Value) -> Result<Option<Value>, String> {
    let s = |o: &Value, k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    if let Some(f) = v.get("form")
        && let Some(d) = app.mockup.as_mut()
    {
        let form = &mut d.bat.form;
        for (k, field) in [
            ("client", &mut form.client),
            ("reference", &mut form.reference),
            ("number", &mut form.number),
            ("product", &mut form.product),
            ("quantity", &mut form.quantity),
        ] {
            if let Some(x) = s(f, k) {
                *field = x;
            }
        }
    }
    if let Some(n) = v.get("neck")
        && let Some(d) = app.mockup.as_mut()
    {
        d.bat.neck = point(Some(n));
        d.bat.placing_neck = false;
    }
    if let Some(w) = v.get("workshop") {
        let mut prefs = workshop_prefs(app);
        let fields: [(&str, &mut String); 8] = [
            ("logo", &mut prefs.logo),
            ("name", &mut prefs.name),
            ("address", &mut prefs.address),
            ("phone", &mut prefs.phone),
            ("email", &mut prefs.email),
            ("website", &mut prefs.website),
            ("siret", &mut prefs.siret),
            ("note", &mut prefs.note),
        ];
        for (k, field) in fields {
            if let Some(x) = s(w, k) {
                *field = x;
            }
        }
        save_workshop(app, &prefs);
    }
    if let Some(vis) = v.get("visual") {
        let i = vis.get("index").and_then(Value::as_u64).ok_or("bat.visual: give an `index`")? as usize;
        if let Some(d) = app.mockup.as_mut() {
            if i >= d.items.len() {
                return Err(format!("no visual {i}"));
            }
            d.selected = Some(i);
            let it = &mut d.items[i];
            if let Some(p) = s(vis, "placement") {
                it.bat.place = PLACES.iter().position(|x| x.eq_ignore_ascii_case(&p)).ok_or_else(|| format!("no placement {p}"))?;
            }
            if let Some(list) = vis.get("colors").and_then(Value::as_array) {
                it.bat.colors = Some(list.iter().filter_map(Value::as_str).map(str::to_string).collect());
            }
        }
        match s(vis, "logo").as_deref() {
            None => {}
            Some("visual") => {
                if let Some(it) = app.mockup.as_mut().and_then(|d| d.items.get_mut(i)) {
                    it.bat.logo = LogoSource::Visual;
                }
            }
            Some("document") => logo_from_document(app)?,
            Some(path) => logo_from_file(app, path)?,
        }
    }
    if let Some(path) = v.get("export").and_then(Value::as_str) {
        return write_to(app, path).map(Some);
    }
    Ok(None)
}

pub(super) fn describe(d: &MockupDialog) -> Value {
    json!({
        "neck": d.bat.neck,
        "form": {"client": d.bat.form.client, "reference": d.bat.form.reference, "number": d.bat.form.number, "product": d.bat.form.product, "quantity": d.bat.form.quantity},
        "visuals": d.items.iter().map(|it| json!({
            "placement": PLACES.get(it.bat.place),
            "colors": it.bat.colors,
            "logo": match &it.bat.logo { LogoSource::Visual => json!("visual"), LogoSource::Document { name, .. } => json!({"document": name}), LogoSource::File(p) => json!({"file": p}) },
        })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------- the window

/// The Proof Sheet section (right column).
pub(super) fn section(ui: &mut egui::Ui, d: &mut MockupDialog, t: &Tokens, has_doc: bool, act: &mut Actions) {
    let w = ui.available_width();
    let lw = 88.0;
    let field = |ui: &mut egui::Ui, label: &str, id: &str, value: &mut String, hint: &str| {
        ui.horizontal(|ui| {
            crate::gang_sheet_ui::fixed_label(ui, egui::RichText::new(label).size(12.0).color(t.text_dim), lw, 24.0);
            let fw = ui.available_width();
            widgets::text_field_ex(ui, egui::Id::unique(("dtf-bat", id)), value, hint, fw, false, Some(MAX_FIELD)).accessible_name(label);
        });
    };
    let f = &mut d.bat.form;
    field(ui, tl!("Client"), "client", &mut f.client, "");
    field(ui, tl!("Reference"), "reference", &mut f.reference, "");
    field(ui, tl!("Sheet No."), "number", &mut f.number, tl!("automatic"));
    field(ui, tl!("Product"), "product", &mut f.product, tl!("Black T-shirt, cotton"));
    field(ui, tl!("Quantity"), "quantity", &mut f.quantity, "");
    ui.add_space(2.0);
    match d.selected.and_then(|i| d.items.get_mut(i)) {
        None => {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(tl!("Select a visual: its placement, colours and logo go on its own page.")).size(11.5).color(t.text_faint),
                )
                .wrap(),
            );
        }
        Some(it) => {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(crate::i18n::fmt(tl!("Page of {name}"), &[("name", &it.visual.name)])).font(crate::theme::semibold(12.5)).color(t.text),
                )
                .truncate(),
            );
            ui.horizontal(|ui| {
                crate::gang_sheet_ui::fixed_label(ui, egui::RichText::new(tl!("Placement")).size(12.0).color(t.text_dim), lw, 24.0);
                craft_ui::ComboBox::from_id_salt("dtf-bat-place")
                    .width(ui.available_width() - 8.0)
                    .selected_text(tl!(PLACES.get(it.bat.place).copied().unwrap_or("Other")))
                    .show_ui(ui, |ui| {
                        for (k, p) in PLACES.iter().enumerate() {
                            ui.selectable_value(&mut it.bat.place, k, tl!(p));
                        }
                    })
                    .response
                    .accessible_name(tl!("Placement"));
            });
            if it.bat.colors.is_none() {
                it.bat.colors = Some(found_colors(&it.visual));
            }
            ui.label(egui::RichText::new(tl!("Colours of the visual (editable)")).size(11.5).color(t.text_faint));
            let mut remove = None;
            if let Some(colors) = it.bat.colors.as_mut() {
                for (k, c) in colors.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                        match parse_hex(c) {
                            Some(rgb) => {
                                ui.painter().rect(r, 3.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]), Stroke::new(1.0, t.card_border), StrokeKind::Inside)
                            }
                            None => ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, t.warning), StrokeKind::Inside),
                        };
                        let fw = ui.available_width() - 30.0;
                        widgets::text_field_ex(ui, egui::Id::unique(("dtf-bat-color", k)), c, "#RRGGBB", fw, true, Some(7)).accessible_name(tl!("Colour"));
                        let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        crate::icons::image("x", 12.0, if resp.hovered() { t.text } else { t.text_dim })
                            .paint_at(ui, ERect::from_center_size(r.center(), vec2(12.0, 12.0)));
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Remove the Colour")));
                        if resp.on_hover_text(tl!("Remove the Colour")).clicked() {
                            remove = Some(k);
                        }
                    });
                }
                if let Some(k) = remove {
                    colors.remove(k);
                }
            }
            let (mut add, mut again) = (false, false);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                add = widgets::secondary_button(ui, tl!("Add a Colour"), w).clicked();
                again = widgets::secondary_button(ui, tl!("Find Again"), w).on_hover_text(tl!("The colours found on the visual")).clicked();
            });
            if add && let Some(colors) = it.bat.colors.as_mut() {
                colors.push("#FFFFFF".into());
            }
            if again {
                it.bat.colors = None;
            }
            ui.label(egui::RichText::new(tl!("Logo on the sheet")).size(11.5).color(t.text_faint));
            let bw = (w - 8.0) / 3.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if toggle_button(ui, tl!("Visual"), it.bat.logo == LogoSource::Visual, bw)
                    .on_hover_text(tl!("The visual itself: vector when it comes from a PDF or AI file"))
                    .clicked()
                {
                    it.bat.logo = LogoSource::Visual;
                }
                let doc_on = matches!(it.bat.logo, LogoSource::Document { .. });
                if ui
                    .add_enabled_ui(has_doc, |ui| toggle_button(ui, tl!("Open File"), doc_on, bw))
                    .inner
                    .on_hover_text(tl!("The document open in DTF Craft, flattened"))
                    .clicked()
                {
                    act.bat_logo_document = true;
                }
                let file_on = matches!(it.bat.logo, LogoSource::File(_));
                if toggle_button(ui, tl!("AI File…"), file_on, bw).on_hover_text(tl!("An Illustrator file (or PDF), placed as it is: vector")).clicked() {
                    act.bat_logo_file = true;
                }
            });
            let shown = match &it.bat.logo {
                LogoSource::Visual => None,
                LogoSource::Document { name, .. } => Some(name.clone()),
                LogoSource::File(p) => Some(file_name(p)),
            };
            if let Some(name) = shown {
                ui.add(egui::Label::new(egui::RichText::new(name).size(11.0).color(t.text_faint)).truncate());
            }
        }
    }
    ui.add_space(4.0);
    if widgets::secondary_button(ui, tl!("Workshop Details…"), w).on_hover_text(tl!("Logo and details at the top and foot of the sheet")).clicked() {
        act.workshop = true;
    }
    let ok = ready(d);
    let r = ui.add_enabled_ui(ok, |ui| widgets::primary_button(ui, tl!("Create the Proof Sheet (PDF)…"), w)).inner;
    if r.on_disabled_hover_text(tl!("A photo, its scale and at least one visual")).clicked() {
        act.bat_create = true;
    }
    ui.label(egui::RichText::new(tl!("One page per visual. Saved, then opened.")).size(11.0).color(t.text_faint));
}

/// The neckline marker's controls (Photo Scale card).
pub(super) fn neck_controls(ui: &mut egui::Ui, d: &mut MockupDialog, _t: &Tokens) {
    ui.add_enabled_ui(d.photo.is_some(), |ui| {
        let label = if d.bat.neck.is_some() { tl!("Move the Neckline Marker") } else { tl!("Place the Neckline Marker") };
        if toggle_button(ui, label, d.bat.placing_neck, ui.available_width())
            .on_hover_text(tl!("One click in the middle of the neckline: where the proof sheet's distances start"))
            .clicked()
        {
            d.bat.placing_neck = !d.bat.placing_neck;
            if d.bat.placing_neck {
                d.drawing = false;
                d.lassoing = false;
            }
        }
    });
    if d.bat.neck.is_some() {
        ui.add(egui::Label::new(egui::RichText::new(tl!("✓ Neckline marked: the sheet gives distances from it")).size(11.5).color(GREEN)).wrap());
        if ui.small_button(tl!("Remove")).clicked() {
            d.bat.neck = None;
        }
    }
}

/// A click on the photo places the marker.
pub(super) fn place_neck(d: &mut MockupDialog, resp: egui::Response, to_photo: impl Fn(egui::Pos2) -> [f64; 2], (pw, ph): (f32, f32)) {
    let resp = resp.on_hover_cursor(egui::CursorIcon::Crosshair);
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        let q = to_photo(pos);
        d.bat.neck = Some([q[0].clamp(0.0, f64::from(pw)), q[1].clamp(0.0, f64::from(ph))]);
        d.bat.placing_neck = false;
    }
}

/// The marker and its axis on the canvas, and the hint while it is being placed.
pub(super) fn paint_neck(d: &MockupDialog, p: &egui::Painter, photo: ERect, z: f32, inner: ERect) {
    if d.bat.placing_neck {
        super::pill(
            p,
            pos2(photo.center().x.clamp(inner.left() + 160.0, inner.right() - 160.0), photo.top().max(inner.top()) + 18.0),
            tl!("Click the middle of the neckline"),
            Color32::from_rgb(255, 248, 214),
            Color32::from_rgb(107, 86, 0),
        );
    }
    let Some(n) = d.bat.neck else { return };
    let at = pos2(photo.left() + n[0] as f32 * z, photo.top() + n[1] as f32 * z);
    p.extend(Shape::dashed_line(&[pos2(at.x, photo.top()), pos2(at.x, photo.bottom())], Stroke::new(1.0, MAGENTA.gamma_multiply(0.8)), 6.0, 4.0));
    p.circle(at, 6.0, Color32::WHITE, Stroke::new(2.0, MAGENTA));
}

/// The workshop's details panel, over the window.
pub(super) fn workshop_panel(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(mut w) = app.mockup.as_mut().and_then(|d| d.bat.workshop.take()) else { return };
    let mut save = false;
    let mut cancel = false;
    let mut pick = false;
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("dtf-bat-workshop")).order(egui::Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
        let t = Tokens::get(ctx);
        let (full, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha(90));
        let panel = ERect::from_center_size(full.center(), vec2(460.0, 470.0));
        ui.painter().rect(panel, 8.0, Color32::WHITE, Stroke::new(1.0, t.card_border), StrokeKind::Inside);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(panel.shrink(16.0)));
        let ui = &mut child;
        ui.spacing_mut().item_spacing.y = 7.0;
        ui.label(egui::RichText::new(tl!("Workshop Details")).font(crate::theme::semibold(15.0)).color(t.text));
        ui.label(egui::RichText::new(tl!("At the top and foot of every proof sheet. Typed once, kept in the preferences.")).size(11.5).color(t.text_faint));
        let lw = 100.0;
        ui.horizontal(|ui| {
            crate::gang_sheet_ui::fixed_label(ui, egui::RichText::new(tl!("Logo")).size(12.0).color(t.text_dim), lw, 24.0);
            let name = if w.logo.is_empty() { tl!("PNG, SVG, AI or PDF").to_string() } else { file_name(&w.logo) };
            ui.label(egui::RichText::new(name).size(11.5).color(t.text_faint));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !w.logo.is_empty() && ui.small_button(tl!("Remove")).clicked() {
                    w.logo.clear();
                }
                if widgets::secondary_button(ui, tl!("Choose…"), 0.0).clicked() {
                    pick = true;
                }
            });
        });
        let fields: [(&str, &str, &mut String); 7] = [
            (tl!("Name"), "name", &mut w.name),
            (tl!("Address"), "address", &mut w.address),
            (tl!("Phone"), "phone", &mut w.phone),
            (tl!("Email"), "email", &mut w.email),
            (tl!("Website"), "website", &mut w.website),
            (tl!("SIRET / VAT"), "siret", &mut w.siret),
            (tl!("Note"), "note", &mut w.note),
        ];
        for (label, id, value) in fields {
            ui.horizontal(|ui| {
                crate::gang_sheet_ui::fixed_label(ui, egui::RichText::new(label).size(12.0).color(t.text_dim), lw, 24.0);
                let fw = ui.available_width();
                let max = if id == "note" { 600 } else { MAX_FIELD };
                let hint = if id == "note" { tl!("Printed on every sheet: your conditions, tolerances…") } else { "" };
                widgets::text_field_ex(ui, egui::Id::unique(("dtf-bat-ws", id)), value, hint, fw, false, Some(max)).accessible_name(label);
            });
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::primary_button(ui, tl!("Save"), 100.0).clicked() {
                save = true;
            }
            if widgets::secondary_button(ui, tl!("Cancel"), 100.0).clicked() {
                cancel = true;
            }
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel = true;
    }
    if save {
        save_workshop(app, &w);
    }
    if !(save || cancel)
        && let Some(d) = app.mockup.as_mut()
    {
        d.bat.workshop = Some(w);
    }
    if pick {
        pick_workshop_logo(app);
    }
}

/// The section's actions, after the window is drawn.
pub(super) fn act(app: &mut PhotocraftApp, act: &Actions) {
    if act.workshop {
        let w = workshop_prefs(app);
        if let Some(d) = app.mockup.as_mut() {
            d.bat.workshop = Some(w);
        }
    }
    if act.bat_logo_document
        && let Err(e) = logo_from_document(app)
    {
        set_status(app, e);
    }
    if act.bat_logo_file {
        pick_logo(app);
    }
    if act.bat_create {
        create(app);
    }
}
