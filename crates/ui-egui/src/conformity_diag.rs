// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! Print Conformity's Diagnostic: the open file checked for DTF printing, above the window's size
//! settings. Read from the active document (pixels, ppi, colour mode, ICC profile, transparency)
//! and its file on disk (name, weight, JPEG quality as estimated on open):
//!
//! - File information: type, size in px, resolution, colours, ICC profile, and for a JPEG its
//!   quality and colour noise;
//! - Equivalence at 300 ppi: the size the pixels give, against the paper formats A8 to A4 and the
//!   garment placements (neck, hearts, backs), each Fits, Close or Insufficient.
//!
//! Nothing is changed. The block folds; whether it is open is remembered with the preferences.
//! The thresholds are those of the workshop's file checker (Decoux Pro, v4).

use egui::{Color32, RichText};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::theme::Tokens;

/// Whether the block is open (remembered with the preferences; open by default).
const OPEN_PREF: &str = "dtfCraft.conformityDiagnostic";

/// A line's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Bad,
    /// Information only: no verdict.
    Info,
}

/// The paper formats, portrait (name, width mm, height mm).
pub const FORMATS: [(&str, u32, u32); 5] = [("A8", 52, 74), ("A7", 74, 105), ("A6", 105, 148), ("A5", 148, 210), ("A4", 210, 297)];

/// The garment placements (name, smallest mm, largest mm), for the visual's largest side.
pub const PLACEMENTS: [(&str, u32, u32); 5] =
    [("Neck", 50, 60), ("Heart (child)", 60, 80), ("Heart (adult)", 80, 100), ("Back (child)", 180, 220), ("Back (adult)", 250, 270)];

/// What the block shows, read once per document state.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    /// The file's name and weight in bytes (None: never saved).
    pub file: Option<(String, Option<u64>)>,
    /// The file's extension, lower case.
    pub ext: Option<String>,
    pub width: u32,
    pub height: u32,
    pub dpi: f64,
    pub mode: photocraft_color::ColorMode,
    pub transparency: bool,
    /// The embedded profile's name (None: no profile).
    pub profile: Option<String>,
    /// JPEG only: the quality estimated on open.
    pub jpeg_quality: Option<u8>,
    /// JPEG only: the colour noise (mean square distance to a 6-level posterisation).
    pub noise: Option<u32>,
}

impl Diagnostic {
    pub fn read(doc: &photocraft_doc::Document, path: Option<&str>) -> Self {
        let file = path.map(|p| {
            let name = std::path::Path::new(p).file_name().map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned());
            (name, std::fs::metadata(p).ok().map(|m| m.len()))
        });
        let ext = path.and_then(|p| std::path::Path::new(p).extension()).map(|e| e.to_string_lossy().to_ascii_lowercase());
        let jpeg = matches!(ext.as_deref(), Some("jpg" | "jpeg" | "jpe" | "jfif"));
        let profile = doc.icc_profile.as_ref().and_then(|bytes| photocraft_engine::color_cmds::profile_from_bytes(bytes).ok()).map(|p| {
            let name: String = p.description.chars().filter(|c| !c.is_control()).take(80).collect();
            name.trim().to_string()
        });
        let thumb = photocraft_compose::thumbnail(doc, 512);
        let transparency = thumb.pixels.chunks_exact(4).any(|p| p[3] < 250);
        let noise = jpeg.then(|| color_noise(&photocraft_compose::thumbnail(doc, 180).pixels)).flatten();
        Self {
            file,
            ext,
            width: doc.size.width,
            height: doc.size.height,
            dpi: f64::from(doc.resolution_dpi),
            mode: doc.mode,
            transparency,
            profile: profile.filter(|p| !p.is_empty()),
            jpeg_quality: if jpeg { doc.file_encoding.jpeg_quality } else { None },
            noise,
        }
    }

    fn is_jpeg(&self) -> bool {
        matches!(self.ext.as_deref(), Some("jpg" | "jpeg" | "jpe" | "jfif"))
    }

    fn is_vector(&self) -> bool {
        matches!(self.ext.as_deref(), Some("svg" | "pdf" | "ai" | "eps"))
    }
}

/// The colour noise of RGBA pixels (opaque enough ones): their mean square distance, per channel,
/// to the nearest of 6 levels (0, 51, … 255). Smooth JPEG gradients and artefacts raise it.
pub fn color_noise(rgba: &[u8]) -> Option<u32> {
    let (mut sum, mut count) = (0u64, 0u64);
    for p in rgba.chunks_exact(4) {
        if p[3] < 10 {
            continue;
        }
        for &c in &p[..3] {
            let q = ((f64::from(c) / 51.0).round() * 51.0) as i64;
            let d = i64::from(c) - q;
            sum += (d * d) as u64;
        }
        count += 1;
    }
    (count > 0).then(|| (sum as f64 / (count * 3) as f64).round() as u32)
}

/// Pixels to millimetres at 300 ppi.
pub fn px_to_mm(px: u32) -> u32 {
    (f64::from(px) * 25.4 / 300.0).round() as u32
}

/// The resolution's verdict: 300 ppi and over, 150 to 299, under 150.
pub fn resolution_status(dpi: f64) -> Status {
    if dpi >= 299.5 {
        Status::Ok
    } else if dpi >= 150.0 {
        Status::Warn
    } else {
        Status::Bad
    }
}

/// A CMYK profile DTF accepts (FOGRA39, ISOcoated).
fn cmyk_ok(profile: Option<&str>) -> bool {
    profile.is_some_and(|p| {
        let p = p.to_ascii_lowercase();
        p.contains("fogra39") || p.contains("isocoated") || p.contains("iso coated")
    })
}

/// A paper format against the visual (mm at 300 ppi): fits either way round, close (90 % or more
/// of it), or insufficient.
pub fn format_status(w: u32, h: u32, fw: u32, fh: u32) -> (Status, String) {
    let straight = w >= fw && h >= fh;
    let rotated = w >= fh && h >= fw;
    if straight || rotated {
        let label = if straight { tl!("Fits ✓").to_string() } else { tl!("Fits ✓ (rotated)").to_string() };
        return (Status::Ok, label);
    }
    let ratio = |a: u32, b: u32| f64::from(a) / f64::from(b.max(1));
    let close = ratio(w, fw).min(ratio(h, fh)) >= 0.9 || ratio(w, fh).min(ratio(h, fw)) >= 0.9;
    if close {
        let label = crate::i18n::fmt(
            tl!("Close — {w}×{h} / {fw}×{fh}"),
            &[("w", &w.to_string()), ("h", &h.to_string()), ("fw", &fw.to_string()), ("fh", &fh.to_string())],
        );
        return (Status::Warn, label);
    }
    (Status::Bad, tl!("Insufficient").to_string())
}

/// A placement against the visual's largest side (mm at 300 ppi).
pub fn placement_status(largest: u32, min: u32, max: u32) -> (Status, String) {
    if largest >= max {
        return (Status::Ok, tl!("Fits ✓").to_string());
    }
    if largest >= min {
        return (Status::Ok, tl!("Covers ✓").to_string());
    }
    let args = [("size", largest.to_string()), ("min", min.to_string())];
    let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if largest >= (f64::from(min) * 0.9).round() as u32 {
        return (Status::Warn, crate::i18n::fmt(tl!("Close — {size} / {min} mm"), &args));
    }
    (Status::Bad, crate::i18n::fmt(tl!("Insufficient — {size} / {min} mm"), &args))
}

fn mode_name(mode: photocraft_color::ColorMode) -> &'static str {
    use photocraft_color::ColorMode as M;
    match mode {
        M::Rgb => tl!("RGB"),
        M::Indexed => tl!("Indexed (RGB)"),
        M::Cmyk => tl!("CMYK"),
        M::Grayscale | M::Bitmap | M::Duotone => tl!("Grayscale"),
        M::Lab => tl!("Lab"),
        M::Multichannel => tl!("Multichannel"),
    }
}

/// The file information lines: (label, verdict, value).
pub fn info_lines(d: &Diagnostic) -> Vec<(&'static str, Status, String)> {
    use photocraft_color::ColorMode as M;
    let fmt = crate::i18n::fmt;
    let mut lines = Vec::new();
    let format = d.ext.as_deref().map(str::to_ascii_uppercase);
    let kind = match (&format, d.is_vector()) {
        (Some(f), true) => fmt(tl!("Vector ({format}), rasterized on opening"), &[("format", f)]),
        (Some(f), false) => fmt(tl!("Bitmap ({format})"), &[("format", f)]),
        (None, _) => tl!("Bitmap (new document)").to_string(),
    };
    lines.push((tl!("Type"), Status::Info, kind));
    lines.push((tl!("Size"), Status::Info, fmt(tl!("{width} × {height} px"), &[("width", &d.width.to_string()), ("height", &d.height.to_string())])));
    let dpi = format!("{:.0}", d.dpi);
    let res = resolution_status(d.dpi);
    let res_text = match res {
        Status::Ok => fmt(tl!("{dpi} ppi"), &[("dpi", &dpi)]),
        Status::Warn => fmt(tl!("{dpi} ppi (insufficient)"), &[("dpi", &dpi)]),
        _ => fmt(tl!("{dpi} ppi — not compliant"), &[("dpi", &dpi)]),
    };
    lines.push((tl!("Resolution"), res, res_text));
    let mode = mode_name(d.mode);
    let colors = match d.mode {
        M::Rgb | M::Indexed => (Status::Ok, None),
        M::Cmyk if cmyk_ok(d.profile.as_deref()) => (Status::Ok, None),
        M::Cmyk => (Status::Warn, Some(tl!("CMYK — FOGRA39 or ISOcoated v2 profile required").to_string())),
        _ => (Status::Warn, None),
    };
    let colors_text = colors.1.unwrap_or_else(|| {
        let with = if d.transparency { tl!("{mode}, with transparency") } else { tl!("{mode}, without transparency") };
        fmt(with, &[("mode", mode)])
    });
    lines.push((tl!("Colors"), colors.0, colors_text));
    let profile = match &d.profile {
        Some(p) => {
            let l = p.to_ascii_lowercase();
            let ok = l.contains("rgb") || cmyk_ok(Some(p));
            (if ok { Status::Ok } else { Status::Warn }, p.clone())
        }
        None => (Status::Info, tl!("Not embedded").to_string()),
    };
    lines.push((tl!("ICC Profile"), profile.0, profile.1));
    if d.is_jpeg() {
        match d.jpeg_quality {
            Some(q) => {
                let q_text = q.to_string();
                let (s, text) = if q < 75 {
                    (Status::Warn, fmt(tl!("≈ {quality} % (below 75 %)"), &[("quality", &q_text)]))
                } else {
                    (Status::Ok, fmt(tl!("≈ {quality} %"), &[("quality", &q_text)]))
                };
                lines.push((tl!("JPEG Quality"), s, text));
            }
            None => {
                if let Some((_, Some(bytes))) = &d.file {
                    let bpp = *bytes as f64 / f64::from((d.width * d.height).max(1));
                    let b = format!("{bpp:.2}");
                    let (s, text) = if bpp < 0.25 {
                        (Status::Warn, fmt(tl!("{bpp} bytes/px (high compression)"), &[("bpp", &b)]))
                    } else {
                        (Status::Ok, fmt(tl!("{bpp} bytes/px"), &[("bpp", &b)]))
                    };
                    lines.push((tl!("JPEG Quality"), s, text));
                }
            }
        }
        if let Some(n) = d.noise {
            let n_text = n.to_string();
            let (s, text) = if n > 80 { (Status::Warn, fmt(tl!("{noise} (above 80)"), &[("noise", &n_text)])) } else { (Status::Ok, n_text.clone()) };
            lines.push((tl!("Color Noise"), s, text));
        }
    }
    lines
}

fn green(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { Color32::from_rgb(0x5f, 0xd3, 0x8a) } else { Color32::from_rgb(0x1a, 0x78, 0x40) }
}

fn status_color(ui: &egui::Ui, s: Status) -> Color32 {
    let t = Tokens::get(ui.ctx());
    match s {
        Status::Ok => green(ui),
        Status::Warn => t.warning,
        Status::Bad => t.danger,
        Status::Info => t.text,
    }
}

fn icon(s: Status) -> &'static str {
    match s {
        Status::Ok => "✓ ",
        Status::Warn => "△ ",
        Status::Bad => "✕ ",
        Status::Info => "",
    }
}

/// A verdict as a coloured pill.
fn pill(ui: &mut egui::Ui, s: Status, text: &str) {
    let c = status_color(ui, s);
    let fill = c.gamma_multiply(0.18);
    egui::Frame::new().fill(fill).stroke(egui::Stroke::new(1.0, c.gamma_multiply(0.6))).corner_radius(8.0).inner_margin(egui::Margin::symmetric(6, 1)).show(
        ui,
        |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(c));
        },
    );
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text.to_uppercase()).size(10.5).strong().color(Tokens::get(ui.ctx()).text_dim));
}

/// The block, above Print Conformity's settings: read again when the document changes.
pub fn block(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let Some(st) = app.session.active() else { return };
    let key = (st.doc.id, st.revision);
    if app.ui.dtf_panel.diagnostic.as_ref().is_none_or(|(k, _)| *k != key) {
        let d = Diagnostic::read(&st.doc, st.path.as_deref());
        app.ui.dtf_panel.diagnostic = Some((key, d));
    }
    let Some((_, d)) = app.ui.dtf_panel.diagnostic.clone() else { return };
    let mut open = app.session.prefs().dialogs.get(OPEN_PREF).and_then(Value::as_bool).unwrap_or(true);
    let t = Tokens::get(ui.ctx());
    egui::Frame::new().fill(t.card).stroke(egui::Stroke::new(1.0, t.card_border)).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 6)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let arrow = if open { "⏷" } else { "⏵" };
                let r = ui.add(egui::Button::new(RichText::new(format!("{arrow} {}", tl!("Diagnostic"))).strong()).frame(false)).on_hover_text(tl!(
                    "Checks the open file for DTF printing: type, resolution, colours, profile, and the sizes its pixels allow at 300 ppi. Nothing is changed."
                ));
                if r.clicked() {
                    open = !open;
                    app.session.prefs.edit(|p| p.dialogs.insert(OPEN_PREF.into(), json!(open)));
                }
                if let Some((name, bytes)) = &d.file {
                    let text = match bytes {
                        Some(b) => format!("{name} · {}", weight(*b)),
                        None => name.clone(),
                    };
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).monospace().size(11.0).color(t.text_dim)).truncate());
                    });
                }
            });
            if !open {
                return;
            }
            ui.separator();
            section_title(ui, tl!("File Information"));
            egui::Grid::new("dtf-diag-info").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
                for (label, s, value) in info_lines(&d) {
                    ui.label(RichText::new(label).color(t.text_dim));
                    ui.label(RichText::new(format!("{}{value}", icon(s))).monospace().size(11.5).color(status_color(ui, s)));
                    ui.end_row();
                }
            });
            ui.separator();
            section_title(ui, tl!("Equivalence at 300 ppi"));
            let (wmm, hmm) = (px_to_mm(d.width), px_to_mm(d.height));
            let largest = wmm.max(hmm);
            egui::Frame::new()
                .fill(t.accent_soft)
                .stroke(egui::Stroke::new(1.0, t.accent_border))
                .corner_radius(4.0)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let text = crate::i18n::fmt(
                        tl!("At 300 ppi: {width} × {height} mm — largest side {size} mm"),
                        &[("width", &wmm.to_string()), ("height", &hmm.to_string()), ("size", &largest.to_string())],
                    );
                    ui.label(RichText::new(text).monospace().size(11.0).color(t.accent_text));
                });
            ui.add_space(4.0);
            let dim = |ui: &mut egui::Ui, text: String| {
                ui.label(RichText::new(text).monospace().size(11.0).color(t.text_dim));
            };
            egui::Grid::new("dtf-diag-formats").num_columns(3).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                section_title(ui, tl!("Format"));
                section_title(ui, tl!("Size"));
                section_title(ui, tl!("Status"));
                ui.end_row();
                for (name, fw, fh) in FORMATS {
                    ui.label(name);
                    dim(ui, format!("{fw}×{fh} mm"));
                    let (s, text) = format_status(wmm, hmm, fw, fh);
                    pill(ui, s, &text);
                    ui.end_row();
                }
            });
            ui.add_space(4.0);
            egui::Grid::new("dtf-diag-placements").num_columns(3).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                section_title(ui, tl!("Placement"));
                section_title(ui, tl!("Size"));
                section_title(ui, tl!("Status"));
                ui.end_row();
                for (name, min, max) in PLACEMENTS {
                    ui.label(tl!(name));
                    dim(ui, format!("{min}–{max} mm"));
                    let (s, text) = placement_status(largest, min, max);
                    pill(ui, s, &text);
                    ui.end_row();
                }
            });
            ui.add_space(2.0);
            ui.label(RichText::new(tl!("Read from the active document; read again after each change.")).size(10.5).color(t.text_faint));
        },
    );
    ui.add_space(8.0);
}

/// A file's weight: o, Ko, Mo (as the workshop's checker).
fn weight(bytes: u64) -> String {
    if bytes > 1_048_576 {
        crate::i18n::fmt(tl!("{size} MB"), &[("size", &format!("{:.1}", bytes as f64 / 1_048_576.0))])
    } else if bytes > 1024 {
        crate::i18n::fmt(tl!("{size} KB"), &[("size", &(bytes / 1024).to_string())])
    } else {
        crate::i18n::fmt(tl!("{size} B"), &[("size", &bytes.to_string())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_placements_follow_the_checker() {
        // 1240 × 850 px: 105 × 72 mm at 300 ppi.
        let (w, h) = (px_to_mm(1240), px_to_mm(850));
        assert_eq!((w, h), (105, 72));
        assert_eq!(format_status(w, h, 52, 74), (Status::Ok, "Fits ✓ (rotated)".into()));
        assert_eq!(format_status(w, h, 74, 105).0, Status::Warn);
        assert_eq!(format_status(w, h, 105, 148).0, Status::Bad);
        assert_eq!(format_status(300, 400, 210, 297), (Status::Ok, "Fits ✓".into()));
        assert_eq!(placement_status(105, 80, 100), (Status::Ok, "Fits ✓".into()));
        assert_eq!(placement_status(90, 80, 100), (Status::Ok, "Covers ✓".into()));
        assert_eq!(placement_status(163, 180, 220).0, Status::Warn);
        assert_eq!(placement_status(105, 180, 220), (Status::Bad, "Insufficient — 105 / 180 mm".into()));
    }

    #[test]
    fn resolution_and_noise() {
        assert_eq!(resolution_status(300.0), Status::Ok);
        assert_eq!(resolution_status(200.0), Status::Warn);
        assert_eq!(resolution_status(72.0), Status::Bad);
        // Levels already on the 6-level grid: no noise; transparent pixels are left out.
        assert_eq!(color_noise(&[0, 51, 255, 255, 7, 7, 7, 0]), Some(0));
        assert_eq!(color_noise(&[25, 25, 25, 255]), Some(625));
        assert_eq!(color_noise(&[1, 2, 3, 0]), None);
    }

    #[test]
    fn a_jpeg_without_profile_at_72_ppi() {
        let mut d = Diagnostic {
            file: Some(("logo.jpg".into(), Some(412_000))),
            ext: Some("jpg".into()),
            width: 1240,
            height: 850,
            dpi: 72.0,
            mode: photocraft_color::ColorMode::Rgb,
            transparency: false,
            profile: None,
            jpeg_quality: Some(68),
            noise: Some(94),
        };
        let lines = info_lines(&d);
        let get = |l: &str| lines.iter().find(|(k, _, _)| *k == l).cloned().unwrap();
        assert_eq!(get("Type").2, "Bitmap (JPG)");
        assert_eq!(get("Resolution").1, Status::Bad);
        assert_eq!(get("Colors"), ("Colors", Status::Ok, "RGB, without transparency".into()));
        assert_eq!(get("ICC Profile").1, Status::Info);
        assert_eq!(get("JPEG Quality").1, Status::Warn);
        assert_eq!(get("Color Noise").1, Status::Warn);
        // A CMYK file: accepted with FOGRA39 only.
        d.mode = photocraft_color::ColorMode::Cmyk;
        d.profile = Some("Coated FOGRA39 (ISO 12647-2:2004)".into());
        assert_eq!(info_lines(&d).iter().find(|(k, _, _)| *k == "Colors").unwrap().1, Status::Ok);
        d.profile = Some("U.S. Web Coated (SWOP) v2".into());
        assert_eq!(info_lines(&d).iter().find(|(k, _, _)| *k == "Colors").unwrap().1, Status::Warn);
        // A PNG: no JPEG lines.
        d.ext = Some("png".into());
        assert!(info_lines(&d).iter().all(|(k, _, _)| *k != "JPEG Quality" && *k != "Color Noise"));
    }

    /// Services that read files (as the desktop app's).
    fn services() -> crate::Services {
        crate::Services {
            import: Some(Box::new(|name, bytes, opts| {
                photocraft_io::import_with_options(name, bytes, opts).map(|r| (r.document, r.warnings)).map_err(|e| e.to_string())
            })),
            ..Default::default()
        }
    }

    /// A client JPEG: 1240 × 850 px at 72 ppi, quality 68, a soft orange gradient with blocks.
    fn client_jpeg(dir: &std::path::Path) -> String {
        let (w, h) = (1240u32, 850u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (f64::from(x) - 620.0, f64::from(y) - 425.0);
                let r = (dx * dx + dy * dy).sqrt() / 700.0;
                let block = (x / 155 + y / 170) % 3 == 0 && r < 0.55;
                let (cr, cg, cb) = if block { (31.0, 79.0, 168.0) } else { (240.0 - 20.0 * r, 120.0 + 100.0 * r, 40.0 + 180.0 * r) };
                rgb.extend([cr as u8, cg.min(255.0) as u8, cb.min(255.0) as u8]);
            }
        }
        let bytes = photocraft_codecs::web::encode_jpeg_rgb8(w, h, &rgb, 68, false, false, None, Some(72.0), None, None).unwrap();
        let path = dir.join("logo-client.jpg");
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn reads_an_opened_jpeg() {
        let dir = std::env::temp_dir().join(format!("dtf-diag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = client_jpeg(&dir);
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services());
        app.open_path(&path).unwrap();
        let st = app.session.active().unwrap();
        let d = Diagnostic::read(&st.doc, st.path.as_deref());
        assert_eq!((d.width, d.height, d.dpi.round()), (1240, 850, 72.0));
        assert_eq!(d.file.as_ref().map(|f| f.0.as_str()), Some("logo-client.jpg"));
        assert!(d.file.as_ref().unwrap().1.is_some());
        assert!(d.jpeg_quality.is_some_and(|q| (60..=76).contains(&q)), "{:?}", d.jpeg_quality);
        assert!(d.noise.is_some());
        assert!(!d.transparency);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Screenshots for review (`DTF_VISUALS=<folder>`): Print Conformity in French with the
    /// Diagnostic of a client JPEG, of a new transparent document, and folded.
    #[test]
    fn capture_diagnostic() {
        let Some(out) = std::env::var_os("DTF_VISUALS").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&out).unwrap();
        let _fr = crate::i18n::language_scope(crate::i18n::Lang::from_pref("fr"));
        let dir = std::env::temp_dir().join(format!("dtf-diag-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let jpeg = client_jpeg(&dir);
        for (name, mode) in [("conformite_diagnostic_jpeg", 0), ("conformite_diagnostic_png", 1), ("conformite_diagnostic_replie", 2)] {
            let jpeg = jpeg.clone();
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).wgpu().build_eframe(move |cc| {
                PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services());
                crate::dtf_panel::dtf_craft_startup(&mut app);
                if mode == 1 {
                    app.run("file.new", json!({"name": "logo-coeur", "width": 1063, "height": 1063, "resolution": 300, "background": "transparent"})).unwrap();
                    app.run("select.rect", json!({"x": 120, "y": 200, "width": 820, "height": 660})).unwrap();
                    app.run("edit.fill", json!({"color": "#c8102e"})).unwrap();
                    app.run("select.deselect", json!({})).unwrap();
                } else {
                    app.open_path(&jpeg).unwrap();
                }
                if mode == 2 {
                    app.session.prefs.edit(|p| p.dialogs.insert(OPEN_PREF.into(), json!(false)));
                }
                crate::dtf_panel::open_window(&mut app, "dtf.conformity");
                app.beta = Default::default();
                app
            });
            h.state_mut().session.prefs.edit(|p| p.interface.language = "fr".into());
            h.run_steps(8);
            h.render().unwrap().save(out.join(format!("{name}.png"))).unwrap();
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
