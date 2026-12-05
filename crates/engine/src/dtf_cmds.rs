// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! DTF menu (DTF Craft): preparation commands for direct-to-film printing.
//!
//! * `filter.dtf.halftone`: DTF Halftone (see [`photocraft_algo::dtf`]): the screen is given in
//!   lines per inch and converted to a cell size with the document resolution.
//! * `filter.dtf.removeSemiTransparent`: alpha threshold, every pixel becomes opaque or clear.
//! * `filter.dtf.removeWhiteBackground`: the plain (white) background removed from the edges
//!   inwards on a copy of the layer, the contour unmixed from it (see [`photocraft_algo::dtf`]).
//!
//! Both run through [`crate::filters::run_filter`], so selections, smart objects (as smart
//! filters), history and the schema dialog with live preview work as for every other filter.

use photocraft_algo::dtf::{CutoutSpec, HalftoneSpec, HalftoneTarget};
use photocraft_algo::FilterParams;
use photocraft_algo::quantize::HalftoneShape;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub const HALFTONE: &str = "filter.dtf.halftone";
pub const REMOVE_SEMI_TRANSPARENT: &str = "filter.dtf.removeSemiTransparent";
pub const REMOVE_WHITE: &str = "filter.dtf.removeWhiteBackground";
/// Flat Colour: the dark fringe an AI upscale leaves along flat shapes' edges, cleaned.
pub const FLAT_COLOR: &str = "filter.dtf.flatColor";
/// Riso Effect: the visual as a risograph print (a few inks, screened, out of register).
pub const RISO: &str = "filter.dtf.riso";
/// Name of the copy Remove White Background cuts out (the source layer stays, hidden).
pub const CUTOUT_LAYER: &str = "Sans fond";

/// Cell size (pixels) the halftone uses when no document resolution was resolved.
const FALLBACK_DPI: f64 = 300.0;

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

fn num(p: &Value, k: &str, d: f64) -> f64 {
    p.get(k).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(d)
}

fn text<'a>(p: &'a Value, k: &str, d: &'a str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or(d)
}

/// The algorithm parameters for the DTF filter ids (dialog units: lpi, degrees, percent, levels).
pub fn params_for(id: &str, p: &Value) -> Option<FilterParams> {
    match id {
        HALFTONE => {
            let lpi = num(p, "frequency", 25.0).clamp(1.0, 300.0);
            let cell = num(p, "__cellPx", FALLBACK_DPI / lpi).clamp(2.0, 4096.0);
            let spec = HalftoneSpec {
                cell: cell as f32,
                angle: num(p, "angle", 22.5).clamp(-180.0, 180.0) as f32,
                shape: HalftoneShape::from_id(text(p, "shape", "round")).unwrap_or(HalftoneShape::Round),
                target: HalftoneTarget::from_id(p.get("mode").and_then(Value::as_str).unwrap_or_else(|| text(p, "target", "semiTransparent")))
                    .unwrap_or(HalftoneTarget::Alpha),
                min_dot: (num(p, "minDot", 5.0).clamp(0.0, 100.0) / 100.0) as f32,
                max_dot: (num(p, "maxDot", 95.0).clamp(0.0, 100.0) / 100.0) as f32,
                low: (num(p, "inBlack", 0.0).clamp(0.0, 255.0) / 255.0) as f32,
                high: (num(p, "inWhite", 255.0).clamp(0.0, 255.0) / 255.0) as f32,
                gamma: num(p, "gamma", 1.0).clamp(0.1, 9.99) as f32,
            };
            Some(FilterParams::DtfHalftone { spec })
        }
        REMOVE_SEMI_TRANSPARENT => Some(FilterParams::DtfAlphaThreshold {
            threshold: (num(p, "threshold", 62.0).clamp(1.0, 100.0) / 100.0) as f32,
            width: num(p, "width", 2.0).clamp(1.0, 64.0) as f32,
        }),
        REMOVE_WHITE => {
            let detect = p.get("detectColor").and_then(Value::as_bool).unwrap_or(true);
            let color = if detect { None } else { Some(hex_rgb(text(p, "color", "#ffffff")).unwrap_or([1.0; 3])) };
            let spec = CutoutSpec {
                color,
                tolerance: (num(p, "tolerance", 10.0).clamp(0.0, 100.0) / 100.0) as f32,
                edge: num(p, "contour", 2.0).clamp(0.0, 10.0) as f32,
                decontaminate: p.get("removeHalo").and_then(Value::as_bool).unwrap_or(true),
                holes: p.get("interiorHoles").and_then(Value::as_bool).unwrap_or(false),
                min_hole: num(p, "minHoleSize", 100.0).clamp(1.0, 1_000_000.0) as u32,
                seeds: hole_points(p),
            };
            Some(FilterParams::DtfCutout { spec })
        }
        FLAT_COLOR => {
            let auto = p.get("autoColors").and_then(Value::as_bool).unwrap_or(true);
            let spec = photocraft_algo::dtf_flat::FlatColorSpec {
                colors: (!auto).then(|| num(p, "colorCount", 8.0).clamp(2.0, f64::from(photocraft_algo::dtf_flat::MAX_COLORS)).round() as u32),
                band: num(p, "bandWidth", 2.0).clamp(1.0, 5.0) as f32,
                darken: num(p, "darkening", 8.0).clamp(0.0, 40.0) as f32,
                tolerance: num(p, "hueTolerance", 15.0).clamp(0.0, 50.0) as f32,
                antialias: text(p, "edges", "sharp") == "antialias",
                protected: p
                    .get("protectedColors")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).filter_map(hex_rgb).take(64).collect())
                    .unwrap_or_default(),
                // The preview's view of the pixels changed (the window's "Highlight changes").
                highlight: p.get("highlight").and_then(Value::as_bool).unwrap_or(false),
            };
            Some(FilterParams::DtfFlatColor { spec })
        }
        RISO => {
            use photocraft_algo::dtf_riso::{MAX_INKS, RisoInk, RisoScreen, RisoSpec};
            let mm = num(p, "__mmPx", FALLBACK_DPI / 25.4).clamp(0.01, 1000.0);
            let lpi = num(p, "frequency", 25.0).clamp(5.0, 150.0);
            let spec = RisoSpec {
                inks: riso_inks(p).into_iter().take(MAX_INKS).map(|(rgb, opacity)| RisoInk { rgb, opacity }).collect(),
                screen: if text(p, "screen", "grain") == "points" { RisoScreen::Points } else { RisoScreen::Grain },
                cell: num(p, "__cellPx", FALLBACK_DPI / lpi).clamp(2.0, 4096.0) as f32,
                min_dot: (num(p, "minDot", 5.0).clamp(0.0, 50.0) / 100.0) as f32,
                offset: (num(p, "offset", 0.3).clamp(0.0, 3.0) * mm) as f32,
                rotation: num(p, "rotation", 0.2).clamp(0.0, 2.0) as f32,
                grain: (num(p, "grain", 30.0).clamp(0.0, 100.0) / 100.0) as f32,
                voids: (num(p, "voids", 15.0).clamp(0.0, 100.0) / 100.0) as f32,
                roller: p.get("roller").and_then(Value::as_bool).unwrap_or(false),
                mm: mm as f32,
                seed: num(p, "seed", 1.0).clamp(0.0, f64::from(u32::MAX)) as u32,
            };
            Some(FilterParams::DtfRiso { spec })
        }
        _ => None,
    }
}

/// The inks of the Riso Effect (`inks`: `[{"color": "#rrggbb", "opacity": 0..100}, …]`), in
/// printing order: straight sRGB and opacity 0–1. Malformed entries are left out.
fn riso_inks(p: &Value) -> Vec<([f32; 3], f32)> {
    p.get("inks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    let rgb = i.get("color").and_then(Value::as_str).and_then(hex_rgb)?;
                    let op = i.get("opacity").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(92.0).clamp(0.0, 100.0);
                    Some((rgb, (op / 100.0) as f32))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The holes clicked by hand (`holePoints`: `[[x, y], …]` in document pixels).
fn hole_points(p: &Value) -> Vec<[i32; 2]> {
    p.get("holePoints")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|pt| {
                    let xy = pt.as_array()?;
                    Some([xy.first()?.as_f64()?.floor() as i32, xy.get(1)?.as_f64()?.floor() as i32])
                })
                .take(photocraft_algo::dtf::MAX_HOLES)
                .collect()
        })
        .unwrap_or_default()
}

/// The plain background Remove White Background would detect on `layer` (the image edges, or the
/// visual's bounds after Print Conformity's margin): `None` when there is none (an already
/// transparent file), or for a layer without pixels of its own to read.
pub fn detected_background(doc: &photocraft_doc::Document, layer: photocraft_doc::LayerId, tolerance_percent: f64) -> Option<[f32; 3]> {
    let surf = doc.layer(layer)?.surface()?;
    let fmt = surf.format();
    let img = photocraft_algo::Image::read(surf, doc.bounds());
    let ctx = photocraft_algo::Ctx { bounds: doc.bounds(), mode: doc.mode, alpha: fmt.alpha };
    let key = photocraft_algo::dtf::plain_background(&img, &ctx, (tolerance_percent.clamp(0.0, 100.0) / 100.0) as f32)?;
    let mut px = key.clone();
    px.push(1.0);
    let rgba = photocraft_raster::to_rgba(&fmt, &px);
    Some([rgba[0], rgba[1], rgba[2]])
}

/// The message when the background colour is to be detected and there is none.
pub const NO_PLAIN_BACKGROUND: &str = "No plain background detected: the background is already transparent, or pick its colour with the eyedropper.";

/// `#rrggbb` as straight sRGB 0–1.
fn hex_rgb(hex: &str) -> Option<[f32; 3]> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|b| f32::from(b) / 255.0);
    Some([v(0)?, v(2)?, v(4)?])
}

fn check_choice(cmd: &str, p: &Value, key: &str, allowed: &[&str]) -> Result<()> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if allowed.contains(&s.as_str()) => Ok(()),
        Some(v) => Err(bad(cmd, format!("`{key}` must be one of {} (got {v})", allowed.join("|")))),
    }
}

fn check_range(cmd: &str, p: &Value, key: &str, lo: f64, hi: f64) -> Result<()> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(()),
        Some(v) => match v.as_f64() {
            Some(x) if x.is_finite() && (lo..=hi).contains(&x) => Ok(()),
            _ => Err(bad(cmd, format!("`{key}` must be a number in {lo}..{hi} (got {v})"))),
        },
    }
}

/// Names of what DTF Halftone builds: a group holding the screened copy over a control fill, the
/// source layer kept intact (hidden) underneath.
pub const HALFTONE_GROUP: &str = "Halftone DTF";
pub const HALFTONE_LAYER: &str = "Halftone";
pub const HALFTONE_BACKGROUND: &str = "Fond de contrôle";
/// The control fill under the screened copy, by mode: none for the semi-transparent pixels (the
/// film's own transparency), the dark control colour for a dark garment, white for a light one.
pub fn halftone_background(mode: &str) -> Option<&'static str> {
    match mode {
        "darkGarment" => Some("#231c1c"),
        "lightGarment" => Some("#ffffff"),
        _ => None,
    }
}

fn halftone(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(HALFTONE, p, "frequency", 1.0, 300.0)?;
    check_range(HALFTONE, p, "angle", -180.0, 180.0)?;
    check_range(HALFTONE, p, "minDot", 0.0, 100.0)?;
    check_range(HALFTONE, p, "maxDot", 0.0, 100.0)?;
    check_range(HALFTONE, p, "inBlack", 0.0, 255.0)?;
    check_range(HALFTONE, p, "inWhite", 0.0, 255.0)?;
    check_range(HALFTONE, p, "gamma", 0.1, 9.99)?;
    check_choice(HALFTONE, p, "shape", &["round", "ellipse", "line", "square", "diamond", "cross"])?;
    check_choice(HALFTONE, p, "mode", &["semiTransparent", "darkGarment", "lightGarment"])?;
    // `target` is the first version's name for the mode ("alpha" = semi-transparent only).
    check_choice(HALFTONE, p, "target", &["alpha", "semiTransparent", "darkGarment", "lightGarment"])?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let dpi = f64::from(st.doc.resolution_dpi).max(1.0);
    let source = st.active_layer.ok_or_else(|| EngineError::Other("select the layer to screen".into()))?;
    match st.doc.layer(source).map(|l| &l.content) {
        Some(photocraft_doc::LayerContent::Raster(_) | photocraft_doc::LayerContent::Smart(_)) => {}
        _ => return Err(EngineError::Other("DTF Halftone screens a pixel layer: select the visual's layer".into())),
    }
    let lpi = num(p, "frequency", 25.0).clamp(1.0, 300.0);
    let mut p2 = if p.is_object() { p.clone() } else { json!({}) };
    if let Value::Object(m) = &mut p2 {
        let mode = match (m.remove("mode"), m.remove("target")) {
            (Some(Value::String(mode)), _) => mode,
            (_, Some(Value::String(t))) if t != "alpha" => t,
            _ => "semiTransparent".into(),
        };
        m.insert("mode".into(), json!(mode));
        m.insert("__cellPx".into(), json!(dpi / lpi));
    }
    let background = halftone_background(p2.get("mode").and_then(Value::as_str).unwrap_or("semiTransparent"));
    // The layers first, as one step: a copy of the visual named "Halftone" (over a control fill
    // for a garment), in the "Halftone DTF" group above the source, hidden but left untouched.
    let screened = s.keeping_background(|s| crate::analysis_cmds::compound(s, HALFTONE_GROUP, |s| {
        s.execute("layer.duplicate", json!({"layer": source.0, "name": HALFTONE_LAYER}))?;
        let copy = s.active().and_then(|d| d.active_layer).ok_or(EngineError::NoDocument)?;
        if let Some(color) = background {
            s.execute("layer.newFillLayer.solidColor", json!({"color": color}))?;
            let fill = s.active().and_then(|d| d.active_layer).ok_or(EngineError::NoDocument)?;
            // A selection would become the fill's mask: the control background covers the canvas.
            if s.active().and_then(|d| d.doc.layer(fill)).is_some_and(|l| l.mask.is_some()) {
                s.execute("layer.layerMask.delete", json!({}))?;
            }
            s.execute("layer.setProps", json!({"layer": fill.0, "name": HALFTONE_BACKGROUND}))?;
            s.execute("layer.arrange.sendBackward", json!({"layer": fill.0}))?;
            s.execute("layer.select", json!({"layer": copy.0}))?;
            s.execute("layer.select", json!({"layer": fill.0, "mode": "add"}))?;
        } else {
            s.execute("layer.select", json!({"layer": copy.0}))?;
        }
        s.execute("layer.groupLayers", json!({"name": HALFTONE_GROUP}))?;
        // The group opens now: the Layers panel would open it to show the selected copy while the
        // screen runs, and the app discards a background job whose document changed meanwhile.
        if let Some(group) = s.active().and_then(|d| d.active_layer) {
            s.execute("layer.setExpanded", json!({"layer": group.0, "expanded": true}))?;
        }
        s.execute("layer.setProps", json!({"layer": source.0, "visible": false}))?;
        s.execute("layer.select", json!({"layer": copy.0}))?;
        Ok(copy)
    }))?;
    // Then the screen on the copy (a background job in the app, like every filter).
    if let Value::Object(m) = &mut p2 {
        m.insert("layer".into(), json!(screened.0));
    }
    // A pixel copy without a selection, in a document's colours: band by band (little memory,
    // progress per band). A Smart Object, a selection or an alpha channel targeted keep the
    // filter's own path (smart filter, masking, channel).
    let banded = s.active().is_some_and(|d| {
        d.doc.selection.is_none()
            && !crate::channel_cmds::edits_channel(s)
            && d.doc.layer(screened).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Raster(_)))
    });
    if banded && let Some(fp) = params_for(HALFTONE, &p2) {
        return halftone_in_bands(s, screened, fp);
    }
    crate::filters::run_filter(s, HALFTONE, &p2)
}

/// Rows per band of [`halftone_in_bands`]: about 8 MB of samples at a time, a whole number of
/// 256-pixel tiles, at least one tile.
fn band_rows(width: u32, channels: usize) -> i32 {
    let row = (u64::from(width.max(1)) * channels as u64 * 4).max(1);
    let rows = ((8u64 << 20) / row).clamp(256, 4096) as i32;
    rows / 256 * 256
}

/// DTF Halftone on the screened copy, a band of rows at a time: each band is read, screened and
/// written back, so the working memory stays a few megabytes whatever the image's size (the
/// filter's general path holds its results in groups of up to 768 MB, which a busy machine can
/// refuse). The screen is a function of each pixel and its absolute position, so the bands join
/// without a seam. One undo step, "DTF Halftone"; progress per band; cancelled between bands.
fn halftone_in_bands(s: &mut Session, layer: photocraft_doc::LayerId, fp: FilterParams) -> Result<Value> {
    let label = fp.label().to_string();
    let message = label.clone();
    crate::jobs::edit_job(
        s,
        &label,
        move |doc, _, ctx| {
            ctx.check()?;
            let bounds = doc.bounds();
            let locks = doc.effective_locks(layer);
            let l = doc.layer_mut(layer).ok_or(EngineError::NoLayer(layer))?;
            if locks.pixels || locks.all || locks.transparency {
                return Err(EngineError::Other(format!("Could not complete your request because the layer \"{}\" is locked", l.name)));
            }
            let photocraft_doc::LayerContent::Raster(surf) = &mut l.content else {
                return Err(EngineError::Other("not a pixel layer".into()));
            };
            let format = surf.format();
            let actx = photocraft_algo::Ctx { bounds, mode: format.mode, alpha: format.alpha };
            let area = photocraft_algo::output_area(&fp, surf.content_bounds(), bounds, None);
            if area.is_empty() {
                return Ok(fp);
            }
            let rows = band_rows(area.width(), surf.channels());
            let total = area.height().max(1) as f32;
            let mut y = area.y0;
            while y < area.y1 {
                ctx.check()?;
                let band = photocraft_geom::Rect::new(area.x0, y, area.x1, (y + rows).min(area.y1));
                let src = photocraft_algo::Image::read(surf, band);
                let out = photocraft_algo::kernel(&fp, &src, band, &actx);
                drop(src);
                surf.write_region_par(band, &out);
                y = band.y1;
                ctx.progress((y - area.y0) as f32 / total, &message);
            }
            Ok(fp)
        },
        move |fp| json!({ "layer": layer.0, "filter": serde_json::to_value(&fp).unwrap_or(Value::Null) }),
    )
}

fn flat_color(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(FLAT_COLOR, p, "colorCount", 2.0, f64::from(photocraft_algo::dtf_flat::MAX_COLORS))?;
    check_range(FLAT_COLOR, p, "bandWidth", 1.0, 5.0)?;
    check_range(FLAT_COLOR, p, "darkening", 0.0, 40.0)?;
    check_range(FLAT_COLOR, p, "hueTolerance", 0.0, 50.0)?;
    check_choice(FLAT_COLOR, p, "edges", &["sharp", "antialias"])?;
    if let Some(v) = p.get("protectedColors").filter(|v| !v.is_null())
        && !v.as_array().is_some_and(|a| a.iter().all(|c| c.as_str().and_then(hex_rgb).is_some()))
    {
        return Err(bad(FLAT_COLOR, "`protectedColors` must be a list of #rrggbb colours"));
    }
    crate::filters::run_filter(s, FLAT_COLOR, p)
}

fn riso(s: &mut Session, p: &Value) -> Result<Value> {
    use photocraft_algo::dtf_riso::{MAX_INKS, MIN_INKS};
    check_range(RISO, p, "frequency", 5.0, 150.0)?;
    check_range(RISO, p, "minDot", 0.0, 50.0)?;
    check_range(RISO, p, "offset", 0.0, 3.0)?;
    check_range(RISO, p, "rotation", 0.0, 2.0)?;
    check_range(RISO, p, "grain", 0.0, 100.0)?;
    check_range(RISO, p, "voids", 0.0, 100.0)?;
    check_range(RISO, p, "seed", 0.0, f64::from(u32::MAX))?;
    check_choice(RISO, p, "screen", &["grain", "points"])?;
    let Some(list) = p.get("inks").and_then(Value::as_array) else {
        return Err(bad(RISO, "`inks` must list the inks: [{\"color\": \"#rrggbb\", \"opacity\": 0..100}, …]"));
    };
    if !(MIN_INKS..=MAX_INKS).contains(&list.len()) {
        return Err(bad(RISO, format!("`inks` must hold {MIN_INKS} to {MAX_INKS} inks (got {})", list.len())));
    }
    for ink in list {
        if ink.get("color").and_then(Value::as_str).and_then(hex_rgb).is_none() {
            return Err(bad(RISO, "each ink's `color` must be #rrggbb"));
        }
        check_range(RISO, ink, "opacity", 0.0, 100.0)?;
    }
    if !matches!(p.get("roller"), None | Some(Value::Null | Value::Bool(_))) {
        return Err(bad(RISO, "`roller` must be true or false"));
    }
    let output = p.get("output").and_then(Value::as_str).filter(|v| !v.trim().is_empty()).map(str::to_string);
    if output.as_deref().is_some_and(|o| crate::file_cmds::extension(o).as_deref() != Some("png")) {
        return Err(bad(RISO, "the print is written as a PNG: give a .png `output`"));
    }
    if !matches!(p.get("newDocument"), None | Some(Value::Null | Value::Bool(_))) {
        return Err(bad(RISO, "`newDocument` must be true or false"));
    }
    let new_document = p.get("newDocument").and_then(Value::as_bool).unwrap_or(false);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let dpi = f64::from(st.doc.resolution_dpi).max(1.0);
    let lpi = num(p, "frequency", 25.0).clamp(5.0, 150.0);
    let mut p2 = if p.is_object() { p.clone() } else { json!({}) };
    if let Value::Object(m) = &mut p2 {
        m.insert("__cellPx".into(), json!(dpi / lpi));
        m.insert("__mmPx".into(), json!(dpi / 25.4));
    }
    if output.is_none() && !new_document {
        return crate::filters::run_filter(s, RISO, &p2);
    }
    // A print of the visible image (all layers merged), the document left as it is: written as a
    // PNG and/or opened as a new document.
    let Some(FilterParams::DtfRiso { spec }) = params_for(RISO, &p2) else {
        return Err(bad(RISO, "bad settings"));
    };
    let (name, hint) = riso_name(&st.doc.name, st.path.as_deref());
    let mut doc = crate::dtf_color_cmds::rgb_document(&st.doc)?;
    let (w, h) = (doc.size.width, doc.size.height);
    let px = photocraft_compose::flatten(&doc).into_px();
    let plan = photocraft_algo::dtf_riso::RisoPlan::new(&spec, (w as f32 / 2.0, h as f32 / 2.0));
    let (wi, hi) = (w as i32, h as i32);
    let sample = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= wi || y >= hi {
            return [0.0; 4];
        }
        px.get(y as usize * w as usize + x as usize).copied().unwrap_or([0.0; 4])
    };
    let fmt = doc.pixel_format();
    let mut surf = photocraft_raster::Surface::new(fmt);
    // Printed band by band, so a large visual never holds the whole print twice.
    let mut y = 0;
    while y < hi {
        let band = photocraft_geom::Rect::new(0, y, wi, (y + 256).min(hi));
        let vals: Vec<f32> = plan.render(band, &sample).iter().flat_map(|q| photocraft_raster::from_rgba(&fmt, *q)).collect();
        surf.write_region(band, &vals);
        y = band.y1;
    }
    surf.prune();
    doc.id = photocraft_doc::DocId::fresh();
    doc.name = name.clone();
    doc.layers = vec![photocraft_doc::Layer::new(&name, photocraft_doc::LayerContent::Raster(surf))];
    doc.layer_comps.clear();
    doc.last_applied_comp = None;
    doc.last_document_state = None;
    let mut out = json!({"name": name, "width": w, "height": h});
    if let Some(path) = &output {
        let warnings = crate::file_cmds::save_doc(&doc, path, crate::file_cmds::SaveOpts::default())?;
        out["path"] = json!(path);
        out["warnings"] = json!(warnings);
    }
    if new_document {
        let index = s.add_document(doc, None);
        if let Some(copy) = s.active_mut() {
            copy.save_hint = Some(hint.clone());
        }
        out["document"] = json!(index);
        out["saveAs"] = json!(hint);
    }
    Ok(out)
}

/// What the Riso Effect's print is called, and its Save As suggestion (a PNG beside the original
/// when it has a path): "logo riso".
pub fn riso_name(doc_name: &str, path: Option<&str>) -> (String, String) {
    let stem = match std::path::Path::new(doc_name).extension().and_then(|e| e.to_str()) {
        Some(ext) if photocraft_codecs::from_extension(&ext.to_ascii_lowercase()).is_some() || ext.eq_ignore_ascii_case("psd") => {
            std::path::Path::new(doc_name).file_stem().and_then(|s| s.to_str()).unwrap_or(doc_name)
        }
        _ => doc_name,
    };
    let name = format!("{stem} riso");
    let file = format!("{name}.png");
    let hint = path.map_or_else(|| file.clone(), |p| std::path::Path::new(p).with_file_name(&file).to_string_lossy().into_owned());
    (name, hint)
}

fn remove_semi(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(REMOVE_SEMI_TRANSPARENT, p, "threshold", 1.0, 100.0)?;
    check_range(REMOVE_SEMI_TRANSPARENT, p, "width", 1.0, 64.0)?;
    crate::filters::run_filter(s, REMOVE_SEMI_TRANSPARENT, p)
}

/// Remove White Background: the source layer is copied (the copy "Sans fond" above it, the
/// source hidden and untouched), then the background is removed from the copy's pixels.
fn remove_white(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(REMOVE_WHITE, p, "tolerance", 0.0, 100.0)?;
    check_range(REMOVE_WHITE, p, "contour", 0.0, 10.0)?;
    check_range(REMOVE_WHITE, p, "minHoleSize", 1.0, 1_000_000.0)?;
    if let Some(c) = p.get("color").filter(|v| !v.is_null())
        && c.as_str().and_then(hex_rgb).is_none()
    {
        return Err(bad(REMOVE_WHITE, format!("`color` must be #rrggbb (got {c})")));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let source = st.active_layer.ok_or_else(|| EngineError::Other("select the layer to cut out".into()))?;
    match st.doc.layer(source).map(|l| &l.content) {
        Some(photocraft_doc::LayerContent::Raster(_) | photocraft_doc::LayerContent::Smart(_)) => {}
        _ => return Err(EngineError::Other("Remove White Background works on a pixel layer: select the visual's layer".into())),
    }
    // Nothing to remove: no colour given, none detected, no hole clicked.
    let detect = p.get("detectColor").and_then(Value::as_bool).unwrap_or(true);
    if detect && hole_points(p).is_empty() && st.doc.layer(source).is_some_and(|l| l.surface().is_some()) && detected_background(&st.doc, source, num(p, "tolerance", 10.0)).is_none() {
        return Err(EngineError::Other(NO_PLAIN_BACKGROUND.into()));
    }
    let copy = s.keeping_background(|s| crate::analysis_cmds::compound(s, "Remove White Background", |s| {
        s.execute("layer.duplicate", json!({"layer": source.0, "name": CUTOUT_LAYER}))?;
        let copy = s.active().and_then(|d| d.active_layer).ok_or(EngineError::NoDocument)?;
        s.execute("layer.setProps", json!({"layer": source.0, "visible": false}))?;
        s.execute("layer.select", json!({"layer": copy.0}))?;
        Ok(copy)
    }))?;
    let mut p2 = if p.is_object() { p.clone() } else { json!({}) };
    if let Value::Object(m) = &mut p2 {
        m.insert("layer".into(), json!(copy.0));
    }
    crate::filters::run_filter(s, REMOVE_WHITE, &p2)
}

// ---------------------------------------------------------------- Color Range (erase)

/// DTF menu › Color Range…: Select › Color Range's settings, erased on a copy of the layer.
pub const COLOR_RANGE: &str = "dtf.colorRange";
/// Without a sample, Sampled Colors would take the foreground colour: nothing is erased.
pub const NO_COLOR_RANGE_SAMPLE: &str = "No sample: click the background on the image";

/// Whether Color Range's settings pick anything: Sampled Colors needs a point clicked or a colour
/// given (without, Color Range would take the foreground colour, which this command doesn't).
fn picks_something(range: &Value) -> bool {
    let select = range.get("select").and_then(Value::as_str).unwrap_or("sampledColors");
    let has = |k: &str| range.get(k).and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    select != "sampledColors" || has("points") || has("colors") || range.get("color").and_then(Value::as_str).is_some()
}

/// Erase the active layer's pixels in the colour range `range` (`select.colorRange`'s params, read
/// on the image as Color Range's preview shows it), partially where the range is partial (its
/// fuzziness), then put the document's selection back as it was.
fn erase_color_range(s: &mut Session, range: &Value) -> Result<()> {
    let saved = s.active().ok_or(EngineError::NoDocument)?.doc.selection.clone();
    let mut p = if range.is_object() { range.clone() } else { json!({}) };
    if let Value::Object(m) = &mut p {
        m.insert("mode".into(), json!("replace"));
    }
    s.execute("select.colorRange", p)?;
    // Nothing in the range: nothing to erase (a clear without a selection would empty the layer).
    let selected = s.active().is_some_and(|d| d.doc.selection.as_ref().is_some_and(|m| !m.content_bounds().is_empty()));
    if selected {
        s.execute("edit.clear", json!({}))?;
    }
    s.edit("Color Range", move |doc, _| {
        doc.selection = saved;
        Ok(())
    })?;
    Ok(())
}

/// Color Range (DTF): the layer is copied ("Sans fond" above it, the source hidden and untouched)
/// and the colour range is erased from the copy; one history step. The document's selection, if
/// any, limits the range and is kept.
fn color_range(s: &mut Session, p: &Value) -> Result<Value> {
    if p.get("select").is_some_and(|v| !v.is_string()) {
        return Err(bad(COLOR_RANGE, "`select` must be a Color Range mode"));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let source = st.active_layer.ok_or_else(|| EngineError::Other("select the visual's layer".into()))?;
    let smart = match st.doc.layer(source).map(|l| &l.content) {
        Some(photocraft_doc::LayerContent::Raster(_)) => false,
        Some(photocraft_doc::LayerContent::Smart(_)) => true,
        _ => return Err(EngineError::Other("Color Range erases on a pixel layer: select the visual's layer".into())),
    };
    if !picks_something(p) {
        return Err(EngineError::Other(NO_COLOR_RANGE_SAMPLE.into()));
    }
    let copy = crate::analysis_cmds::compound(s, "DTF Color Range", |s| {
        s.execute("layer.duplicate", json!({"layer": source.0, "name": CUTOUT_LAYER}))?;
        let copy = s.active().and_then(|d| d.active_layer).ok_or(EngineError::NoDocument)?;
        if smart {
            s.execute("layer.rasterize.smartObject", json!({"layer": copy.0}))?;
        }
        // Read on the image before the source is hidden: as the dialog's preview showed it.
        erase_color_range(s, p)?;
        s.execute("layer.setProps", json!({"layer": source.0, "visible": false}))?;
        s.execute("layer.select", json!({"layer": copy.0}))?;
        Ok(copy)
    })?;
    Ok(json!({"layer": copy.0}))
}



// ---------------------------------------------------------------- AI upscale

pub const UPSCALE: &str = "dtf.upscale";

/// Upscales one raster layer's pixels (taken before the document was resized) by `scale` with
/// the network, returning the new surface at the scaled position. `None` when cancelled.
fn upscale_surface(
    model: &photocraft_algo::upscale::SrModel,
    surf: &photocraft_raster::Surface,
    canvas: photocraft_geom::Rect,
    scale: f64,
    alpha_model: bool,
    ir: &photocraft_raster::Interrupt,
) -> Option<photocraft_raster::Surface> {
    use photocraft_algo::upscale::SCALE;
    let fmt = surf.format();
    let ch = surf.channels();
    let bounds = surf.content_bounds().intersect(&canvas);
    if bounds.is_empty() || ch == 0 {
        return Some(photocraft_raster::Surface::new(fmt));
    }
    let (w, h) = (bounds.width() as usize, bounds.height() as usize);
    let src = surf.read_region(bounds);
    // To RGBA: grey (with alpha) is replicated, colour models with 3 channels pass through.
    let alpha = fmt.alpha;
    let colour = if alpha { ch - 1 } else { ch };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for px in src.chunks_exact(ch) {
        let (r, g, b) = if colour >= 3 { (px[0], px[1], px[2]) } else { (px[0], px[0], px[0]) };
        rgba.extend_from_slice(&[r, g, b, if alpha { px[ch - 1] } else { 1.0 }]);
    }
    let big = model.upscale(&rgba, w, h, 4, alpha && alpha_model, 128, 16, ir)?;
    let (bw, bh) = (w * SCALE, h * SCALE);
    let mut native = Vec::with_capacity(bw * bh * ch);
    for px in big.chunks_exact(4) {
        if colour >= 3 {
            native.extend_from_slice(&px[..3]);
            native.extend(std::iter::repeat_n(0.0, colour - 3));
        } else {
            let grey = (px[0] + px[1] + px[2]) / 3.0;
            native.extend(std::iter::repeat_n(grey, colour));
        }
        if alpha {
            native.push(px[3]);
        }
    }
    let k = SCALE as i32;
    let at = photocraft_geom::Rect::new(bounds.x0 * k, bounds.y0 * k, bounds.x0 * k + bw as i32, bounds.y0 * k + bh as i32);
    let mut out = photocraft_raster::Surface::new(fmt);
    out.write_region(at, &native);
    let f = scale / SCALE as f64;
    if (f - 1.0).abs() > 1e-9 {
        out = photocraft_algo::resample::resize_surface(&out, f, f, photocraft_algo::resample::Resample::BicubicSharper);
    }
    Some(out)
}

/// The upscaled copy's name ("BOISERIE x2" for BOISERIE.png at ×2) and its Save As hint: the
/// original's folder and extension under that name, when the original has a path.
fn upscale_copy_name(doc_name: &str, path: Option<&str>, scale: f64) -> (String, Option<String>) {
    let stem = match std::path::Path::new(doc_name).extension().and_then(|e| e.to_str()) {
        Some(ext) if photocraft_codecs::from_extension(&ext.to_ascii_lowercase()).is_some() || ext.eq_ignore_ascii_case("psd") => {
            std::path::Path::new(doc_name).file_stem().and_then(|s| s.to_str()).unwrap_or(doc_name).to_string()
        }
        _ => doc_name.to_string(),
    };
    let name = format!("{stem} x{}", scale.round() as u32);
    let hint = path.map(|p| {
        let p = std::path::Path::new(p);
        let file = match p.extension().and_then(|e| e.to_str()) {
            Some(ext) => format!("{name}.{ext}"),
            None => name.clone(),
        };
        p.with_file_name(file).to_string_lossy().into_owned()
    });
    (name, hint)
}

fn upscale(s: &mut Session, p: &Value) -> Result<Value> {
    check_choice(UPSCALE, p, "scale", &["2", "3", "4"])?;
    check_choice(UPSCALE, p, "alpha", &["model", "smooth"])?;
    let scale: f64 = match p.get("scale") {
        Some(Value::Number(n)) => n.as_f64().filter(|v| [2.0, 3.0, 4.0].contains(v)).ok_or_else(|| bad(UPSCALE, "`scale` must be 2, 3 or 4"))?,
        _ => text(p, "scale", "2").parse().unwrap_or(2.0),
    };
    let alpha_model = text(p, "alpha", "model") == "model";
    let keep_print = p.get("keepPrintSize").and_then(Value::as_bool).unwrap_or(true);
    // A resolution given sets the copy's ppi (Print Conformity's ×2/×3/×4 buttons): no resampling.
    check_range(UPSCALE, p, "resolution", 72.0, 1200.0)?;
    let resolution = p.get("resolution").and_then(Value::as_f64);
    let model = photocraft_algo::upscale::SrModel::bundled().map_err(|e| EngineError::Other(format!("AI model: {e}")))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if !matches!(st.doc.mode, photocraft_color::ColorMode::Rgb | photocraft_color::ColorMode::Grayscale) {
        return Err(bad(UPSCALE, "AI upscaling works on RGB and Grayscale documents"));
    }
    let (ow, oh) = (st.doc.size.width, st.doc.size.height);
    let (nw, nh) = ((f64::from(ow) * scale).round() as u32, (f64::from(oh) * scale).round() as u32);
    crate::image_cmds::check_resample_budget(UPSCALE, &st.doc, nw, nh, "")?;
    // The original is never touched: the network enlarges a copy named "<name> x2" (x3, x4),
    // whose Save As starts in the original's folder and format.
    let (name, hint) = upscale_copy_name(&st.doc.name, st.path.as_deref(), scale);
    s.keeping_background(|s| s.execute("image.duplicate", json!({"name": name})))?;
    if let Some(copy) = s.active_mut() {
        copy.save_hint = hint;
    }
    crate::jobs::edit_job(
        s,
        "AI Upscale",
        move |doc, _, ctx| {
            let canvas = photocraft_geom::Rect::new(0, 0, doc.size.width as i32, doc.size.height as i32);
            let originals: Vec<(photocraft_doc::LayerId, photocraft_raster::Surface)> = doc
                .walk()
                .into_iter()
                .filter_map(|(_, _, l)| match &l.content {
                    photocraft_doc::LayerContent::Raster(surf) => Some((l.id, surf.clone())),
                    _ => None,
                })
                .collect();
            crate::image_cmds::resample_doc(doc, UPSCALE, nw, nh, photocraft_algo::resample::Resample::BicubicSmoother)?;
            if let Some(dpi) = resolution {
                doc.resolution_dpi = dpi as f32;
            } else if keep_print {
                doc.resolution_dpi = (f64::from(doc.resolution_dpi) * scale).clamp(1.0, 10_000.0) as f32;
            }
            let n = originals.len().max(1);
            for (i, (id, surf)) in originals.iter().enumerate() {
                let (lo, hi) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
                let big = ctx.stage(lo, hi, "AI Upscale", |ir| upscale_surface(model, surf, canvas, scale, alpha_model, ir)).ok_or(EngineError::Cancelled)?;
                if let Some(target) = doc.layer_mut(*id).and_then(photocraft_doc::Layer::surface_mut) {
                    *target = big;
                }
            }
            Ok(json!({"width": nw, "height": nh, "layers": originals.len(), "resolution": doc.resolution_dpi}))
        },
        |r| r,
    )
}

// ---------------------------------------------------------------- Optimize for Vectorization

pub const OPTIMIZE_VECTOR: &str = "dtf.optimizeForVectorization";
/// Under this long side the copy is enlarged by the network (to about [`VECTOR_TARGET_SIDE`]).
pub const VECTOR_MIN_SIDE: u32 = 1500;
/// The long side the network enlargement aims for.
pub const VECTOR_TARGET_SIDE: u32 = 2500;
/// More colours than this (covering 98 % of the opaque pixels, close shades merged): a photo or a
/// gradient, poorly suited to vectorization.
pub const VECTOR_MAX_COLOURS: usize = 64;

/// The network factor (2, 3 or 4) that brings a `long` px side closest to [`VECTOR_TARGET_SIDE`]
/// (the larger on a tie), or `None` when the side is long enough already.
pub fn vector_scale(long: u32) -> Option<u32> {
    if long >= VECTOR_MIN_SIDE {
        return None;
    }
    let target = i64::from(VECTOR_TARGET_SIDE);
    [4u32, 3, 2].into_iter().min_by_key(|k| (i64::from(long) * i64::from(*k) - target).abs())
}

/// Distinct colours of the opaque pixels (`rgba`, straight 0–1), shades within 1/16 merged, that
/// together cover 98 % of them.
pub fn dominant_colours(rgba: &[f32]) -> usize {
    let mut bins = std::collections::HashMap::<u16, u64>::new();
    let mut total = 0u64;
    for px in rgba.chunks_exact(4) {
        if px[3] < 0.999 {
            continue;
        }
        let q = |v: f32| (v.clamp(0.0, 1.0) * 15.0).round() as u16;
        *bins.entry(q(px[0]) << 8 | q(px[1]) << 4 | q(px[2])).or_default() += 1;
        total += 1;
    }
    let mut counts: Vec<u64> = bins.into_values().collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    let need = (total as f64 * 0.98).ceil() as u64;
    let mut sum = 0u64;
    for (i, c) in counts.iter().enumerate() {
        sum += c;
        if sum >= need {
            return i + 1;
        }
    }
    counts.len()
}

/// A visual prepared for the Vectorization module (straight RGBA, opaque), and what was done.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub width: u32,
    pub height: u32,
    pub px: Vec<[f32; 4]>,
    /// The network's factor when the visual was enlarged.
    pub scale: Option<u32>,
    pub jpeg: bool,
    /// Dominant colours: more than [`VECTOR_MAX_COLOURS`] suits vectorization poorly.
    pub colours: usize,
}

impl Prepared {
    pub fn unsuitable(&self) -> bool {
        self.colours > VECTOR_MAX_COLOURS
    }

    /// The prepared visual as a PNG file's bytes (RGBA 8 bits).
    pub fn png(&self) -> Result<Vec<u8>> {
        let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let data: Vec<u8> = self.px.iter().flat_map(|p| [to8(p[0]), to8(p[1]), to8(p[2]), to8(p[3])]).collect();
        let e = |e: photocraft_codecs::CodecError| EngineError::Other(e.to_string());
        let img = photocraft_codecs::Image::from_u8(self.width, self.height, photocraft_codecs::ChannelLayout::Rgba, data).map_err(e)?;
        photocraft_codecs::encode(&img, photocraft_codecs::Format::Png, &photocraft_codecs::EncodeOptions::default()).map_err(e)
    }
}

/// Optimize for Vectorization (Print Conformity): the visible pixels (`w × h`, straight RGBA,
/// sRGB, as the Vectorization module reads them) prepared for the vectorizer, nothing else
/// changed:
/// 1. laid on white (opaque: the white background is the vectorizer's to drop);
/// 2. long side under 1 500 px: enlarged by the network (×2, ×3 or ×4, towards 2 500 px; the
///    module works on at most 2 500 px a side anyway);
/// 3. a JPEG source: a 1 px median against its artefacts.
///
/// `ir` reports the progress (the network's) and can cancel.
pub fn prepare_for_vectorization(w: u32, h: u32, px: &[[f32; 4]], jpeg: bool, ir: &photocraft_raster::Interrupt) -> Result<Prepared> {
    let (wu, hu) = (w as usize, h as usize);
    if wu == 0 || hu == 0 || px.len() != wu * hu {
        return Err(EngineError::Other(format!("{w} × {h} px does not match {} pixels", px.len())));
    }
    // 1. On white.
    let flat: Vec<f32> = px
        .iter()
        .flat_map(|p| {
            let a = p[3].clamp(0.0, 1.0);
            [p[0] * a + 1.0 - a, p[1] * a + 1.0 - a, p[2] * a + 1.0 - a, 1.0]
        })
        .collect();
    let colours = dominant_colours(&flat);
    // 2. Size.
    let scale = vector_scale(w.max(h));
    let (mut out, mut ow, mut oh) = (flat, wu, hu);
    if let Some(k) = scale {
        let model = photocraft_algo::upscale::SrModel::bundled().map_err(|e| EngineError::Other(format!("AI model: {e}")))?;
        let big = model.upscale(&out, wu, hu, 4, false, 128, 16, ir).ok_or(EngineError::Cancelled)?;
        let s4 = photocraft_algo::upscale::SCALE;
        let fmt = photocraft_color::PixelFormat::new(photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::F32, true);
        let mut surf = photocraft_raster::Surface::new(fmt);
        surf.write_region(photocraft_geom::Rect::new(0, 0, (wu * s4) as i32, (hu * s4) as i32), &big);
        let f = f64::from(k) / s4 as f64;
        if (f - 1.0).abs() > 1e-9 {
            surf = photocraft_algo::resample::resize_surface(&surf, f, f, photocraft_algo::resample::Resample::BicubicSharper);
        }
        (ow, oh) = (wu * k as usize, hu * k as usize);
        out = surf.read_region(photocraft_geom::Rect::new(0, 0, ow as i32, oh as i32));
        for a in out.iter_mut().skip(3).step_by(4) {
            *a = 1.0;
        }
    }
    // 3. A JPEG's artefacts.
    if jpeg {
        out = median3(&out, ow, oh);
    }
    Ok(Prepared {
        width: ow as u32,
        height: oh as u32,
        px: out.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
        scale,
        jpeg,
        colours,
    })
}

/// Whether the document comes from a JPEG (its file or its name).
pub fn from_jpeg(path: Option<&str>, name: &str) -> bool {
    [path, Some(name)].into_iter().flatten().any(|n| {
        std::path::Path::new(n).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
    })
}

/// `dtf.optimizeForVectorization`: the active document's visual prepared
/// ([`prepare_for_vectorization`]), written as a PNG to `path` when given; the document is not
/// changed. The window opens the Vectorization module on it instead.
fn optimize_vector(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let jpeg = from_jpeg(st.path.as_deref(), &st.doc.name);
    let (w, h, px) = crate::dtf_color_cmds::visual_pixels(&st.doc)?;
    let prepared = prepare_for_vectorization(w, h, &px, jpeg, &photocraft_raster::Interrupt::NONE)?;
    let path = p.get("path").and_then(Value::as_str).filter(|v| !v.trim().is_empty());
    if let Some(path) = path {
        crate::file_cmds::write_file(path, &prepared.png()?)?;
    }
    Ok(json!({
        "width": prepared.width, "height": prepared.height, "scale": prepared.scale, "jpeg": jpeg,
        "colors": prepared.colours, "unsuitable": prepared.unsuitable(), "path": path,
    }))
}

/// A 3 × 3 median of the colours of straight RGBA pixels (`w × h`), the edges repeated past the
/// image's border; the alpha kept.
pub fn median3(px: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = px.to_vec();
    let at = |x: usize, y: usize, c: usize| px.get((y * w + x) * 4 + c).copied().unwrap_or(0.0);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let mut v = [0.0f32; 9];
                let mut n = 0;
                for dy in [-1i64, 0, 1] {
                    for dx in [-1i64, 0, 1] {
                        let (sx, sy) = ((x as i64 + dx).clamp(0, w as i64 - 1) as usize, (y as i64 + dy).clamp(0, h as i64 - 1) as usize);
                        if let Some(slot) = v.get_mut(n) {
                            *slot = at(sx, sy, c);
                        }
                        n += 1;
                    }
                }
                v.sort_unstable_by(f32::total_cmp);
                if let Some(o) = out.get_mut((y * w + x) * 4 + c) {
                    *o = v[4];
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------- BRODERIE workflow windows

pub const CONFORMITY: &str = "dtf.conformity";
pub const CONTROL_BACKGROUND: &str = "dtf.controlBackground";
pub const REMOVE_CONTROL_BACKGROUND: &str = "dtf.removeControlBackground";
pub const DEFRINGE: &str = "dtf.defringe";
pub const SHARPEN: &str = "dtf.sharpen";
pub const SATURATION: &str = "dtf.saturation";
/// The transparent margin, in px, Print Conformity leaves around a trimmed visual.
pub const TRIM_MARGIN: u32 = 2;

/// Name of the control background fill layer (as the BRODERIE Photoshop actions call it).
const BACKFILL: &str = "backfill";

/// Print conformity: the artwork layer renamed, the document resized to a print height at a
/// resolution, set to 8 or 16 bits and trimmed to its visible pixels.
/// The pixel size for a print of `width_cm` × `height_cm` (0 = follows the other side) at `dpi`,
/// keeping the proportions of `w` × `h`: with both sides, the largest size that fits inside them.
/// `None` when neither side is given (the pixels stay, only the resolution changes).
pub fn conformity_size(w: u32, h: u32, width_cm: f64, height_cm: f64, dpi: f64) -> Option<(u32, u32)> {
    let (w, h) = (f64::from(w.max(1)), f64::from(h.max(1)));
    let to_px = |cm: f64| cm / 2.54 * dpi;
    let k = match (width_cm > 0.0, height_cm > 0.0) {
        (false, false) => return None,
        (true, false) => to_px(width_cm) / w,
        (false, true) => to_px(height_cm) / h,
        (true, true) => (to_px(width_cm) / w).min(to_px(height_cm) / h),
    };
    Some(((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32))
}

fn conformity(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(CONFORMITY, p, "width", 0.0, 500.0)?;
    check_range(CONFORMITY, p, "height", 0.0, 500.0)?;
    check_range(CONFORMITY, p, "resolution", 72.0, 1200.0)?;
    check_choice(CONFORMITY, p, "depth", &["8", "16"])?;
    check_choice(CONFORMITY, p, "resample", &["bicubicAutomatic", "preserveDetails", "bicubic", "bicubicSmoother", "bicubicSharper", "lanczos", "bilinear", "nearest"])?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let has_background = doc.layers.first().is_some_and(|l| doc.is_background(l.id));
    if has_background {
        s.execute("layer.new.layerFromBackground", json!({}))?;
    }
    let name = text(p, "layerName", "origin").trim().to_string();
    if !name.is_empty() {
        s.execute("layer.setProps", json!({"name": name}))?;
    }
    // Transparent borders go first, so the width and height given are the visual's own.
    let trim = p.get("trim").and_then(Value::as_bool).unwrap_or(true);
    if trim {
        s.execute("image.trim", json!({"basedOn": "transparent"}))?;
    }
    let dpi = num(p, "resolution", 300.0);
    let resample = text(p, "resample", "bicubicAutomatic");
    let d = &s.active().ok_or(EngineError::NoDocument)?.doc;
    match conformity_size(d.size.width, d.size.height, num(p, "width", 0.0), num(p, "height", 27.0), dpi) {
        Some((w, h)) => s.execute("image.imageSize", json!({"width": w, "height": h, "resolution": dpi, "resample": resample}))?,
        None => s.execute("image.imageSize", json!({"resolution": dpi, "resample": "none"}))?,
    };
    // A trimmed visual keeps a thin transparent margin: its edge never touches the canvas edge.
    if trim {
        let m = f64::from(2 * TRIM_MARGIN);
        s.execute("image.canvasSize", json!({"width": m, "height": m, "relative": true, "anchor": "center", "extensionColor": "transparent"}))?;
    }
    s.execute(if text(p, "depth", "8") == "16" { "image.mode.bits16" } else { "image.mode.bits8" }, json!({}))?;
    let d = &s.active().ok_or(EngineError::NoDocument)?.doc;
    Ok(json!({"width": d.size.width, "height": d.size.height, "resolution": d.resolution_dpi}))
}

/// A solid colour fill named "backfill" under everything, to judge the artwork on the garment colour.
/// It replaces a control background already there (a new colour is one undo step).
fn control_background(s: &mut Session, p: &Value) -> Result<Value> {
    let color = text(p, "color", "#231c1c").to_string();
    if !(color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())) {
        return Err(bad(CONTROL_BACKGROUND, "`color` must be #rrggbb"));
    }
    let previous = s.active().and_then(|d| d.active_layer);
    crate::analysis_cmds::compound(s, "Control Background", |s| {
        let old: Vec<u64> = s.active().ok_or(EngineError::NoDocument)?.doc.walk().into_iter().filter(|(_, _, l)| l.name == BACKFILL).map(|(_, _, l)| l.id.0).collect();
        for id in old {
            s.execute("layer.delete", json!({"layer": id}))?;
        }
        // Nothing goes under a Background layer (a JPEG's picture): it becomes a normal layer first.
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        if let Some(bg) = doc.layers.first().map(|l| l.id).filter(|id| doc.is_background(*id)) {
            s.execute("layer.select", json!({"layer": bg.0}))?;
            s.execute("layer.new.layerFromBackground", json!({}))?;
        }
        s.execute("layer.newFillLayer.solidColor", json!({"color": color}))?;
        let fill = s.active().and_then(|d| d.active_layer).ok_or(EngineError::NoDocument)?;
        // A selection would become the fill's mask: the control background covers the canvas.
        if s.active().and_then(|d| d.doc.layer(fill)).is_some_and(|l| l.mask.is_some()) {
            s.execute("layer.layerMask.delete", json!({}))?;
        }
        s.execute("layer.setProps", json!({"name": BACKFILL}))?;
        // Already the bottom layer (a document of one layer, selected at the bottom): stays there.
        let bottom = s.active().and_then(|d| d.doc.layers.first().map(|l| l.id)) == Some(fill);
        if !bottom {
            s.execute("layer.arrange.sendToBack", json!({}))?;
        }
        if let Some(l) = previous.filter(|l| s.active().is_some_and(|d| d.doc.layer(*l).is_some())) {
            s.execute("layer.select", json!({"layer": l.0}))?;
        }
        Ok(Value::Null)
    })
}

/// Deletes every layer named "backfill".
fn remove_control_background(s: &mut Session, _: &Value) -> Result<Value> {
    let ids: Vec<u64> = s.active().ok_or(EngineError::NoDocument)?.doc.walk().into_iter().filter(|(_, _, l)| l.name == BACKFILL).map(|(_, _, l)| l.id.0).collect();
    if ids.is_empty() {
        return Err(EngineError::Other("no control background (\"backfill\" layer) in this document".into()));
    }
    for id in &ids {
        s.execute("layer.delete", json!({"layer": id}))?;
    }
    Ok(json!({"deleted": ids.len()}))
}

fn defringe(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(DEFRINGE, p, "width", 1.0, 200.0)?;
    s.execute("layer.matting.defringe", json!({"width": num(p, "width", 1.0).round()}))
}

fn sharpen(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(SHARPEN, p, "amount", 1.0, 500.0)?;
    check_range(SHARPEN, p, "radius", 0.1, 64.0)?;
    check_range(SHARPEN, p, "reduceNoise", 0.0, 100.0)?;
    s.execute(
        "filter.sharpen.smartSharpen",
        json!({"amount": num(p, "amount", 100.0), "radius": num(p, "radius", 1.0), "reduceNoise": num(p, "reduceNoise", 10.0)}),
    )
}

fn saturation(s: &mut Session, p: &Value) -> Result<Value> {
    check_range(SATURATION, p, "saturation", -100.0, 100.0)?;
    s.execute("image.adjustments.hueSaturation", json!({"hue": 0, "saturation": num(p, "saturation", 15.0).round(), "lightness": 0, "colorize": false}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CONFORMITY,
            label: "Print Conformity…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"width":0..500=0 (cm; proportional when 0),"height":0..500=27 (cm; proportional when 0; both 0 keep the size),"resolution":72..1200=300,"resample":"bicubicAutomatic|preserveDetails|bicubic|bicubicSmoother|bicubicSharper|lanczos|bilinear|nearest"="bicubicAutomatic","depth":"8|16"="8","trim":bool=true (crop the transparency, leaving 2 px around the visual),"layerName":text="origin"}"##,
            enabled: has_doc,
            run: conformity,
            journal: true,
        },
        CommandSpec {
            id: CONTROL_BACKGROUND,
            label: "Control Background…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"color":color=#231c1c} (a solid fill named "backfill" under every layer)"##,
            enabled: has_doc,
            run: control_background,
            journal: true,
        },
        CommandSpec {
            id: REMOVE_CONTROL_BACKGROUND,
            label: "Remove Control Background",
            menu: &["DTF"],
            shortcut: None,
            params: "{} (deletes the layers named \"backfill\")",
            enabled: has_doc,
            run: remove_control_background,
            journal: true,
        },
        CommandSpec {
            id: DEFRINGE,
            label: "Defringe…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"width":1..200=1}"##,
            enabled: crate::filters::has_filterable_layer,
            run: defringe,
            journal: true,
        },
        CommandSpec {
            id: SHARPEN,
            label: "Smart Sharpen…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"amount":1..500=100,"radius":0.1..64=1,"reduceNoise":0..100=10}"##,
            enabled: crate::filters::has_filterable_layer,
            run: sharpen,
            journal: true,
        },
        CommandSpec {
            id: SATURATION,
            label: "Saturation…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"saturation":-100..100=15}"##,
            enabled: crate::filters::has_filterable_layer,
            run: saturation,
            journal: true,
        },
        CommandSpec {
            id: OPTIMIZE_VECTOR,
            label: "Optimize for Vectorization",
            // Run from Print Conformity's button, not the DTF menu.
            menu: &[],
            shortcut: None,
            params: r##"{"path":str (optional: where to write the prepared visual as PNG)} → {width,height,scale,jpeg,colors,unsuitable,path}. The visible pixels prepared for the vectorizer, the document unchanged: laid on white, long side under 1 500 px enlarged by the network (×2/×3/×4 towards 2 500 px), a JPEG's artefacts smoothed (1 px median); unsuitable: more than 64 colours (photo or gradient). The app opens the Vectorization module on the result"##,
            enabled: has_doc,
            run: optimize_vector,
            journal: false,
        },
        CommandSpec {
            id: UPSCALE,
            label: "AI Upscale…",
            // Run from Print Conformity's ×2/×3/×4 buttons, not the DTF menu.
            menu: &[],
            shortcut: None,
            params: r##"{"scale":"2|3|4"="2","alpha":"model|smooth"="model" (edges of the transparency through the network, or smoothly enlarged),"keepPrintSize":bool=true (raise the resolution so the print size stays),"resolution":json (optional ppi of the copy, 72–1200; overrides keepPrintSize)} → {width,height,layers,resolution}. Real-ESRGAN general ×4 model on the CPU; raster layers are enlarged by the network, other layers resampled"##,
            enabled: has_doc,
            run: upscale,
            journal: true,
        },
        CommandSpec {
            id: HALFTONE,
            label: "DTF Halftone…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"mode":"semiTransparent|darkGarment|lightGarment"="semiTransparent" (semi-transparent pixels only, or the whole visual by its lightness for a dark or light garment),"frequency":1..300=25,"angle":-180..180=22.5,"shape":"round|ellipse|line|square|diamond|cross"="round","minDot":0..100=5,"maxDot":0..100=95,"inBlack":0..255=0,"inWhite":0..255=255,"gamma":0.1..9.99=1} (frequency in lines/inch at the document resolution; alpha becomes 0 or 1, colours are kept). Builds a "Halftone DTF" group above the layer: the screened copy "Halftone", over a "Fond de contrôle" fill for a garment (#231c1c dark, #ffffff light; none for the semi-transparent pixels); the source layer is hidden, unchanged"##,
            enabled: crate::filters::has_filterable_layer,
            run: halftone,
            journal: true,
        },
        CommandSpec {
            id: REMOVE_WHITE,
            label: "Remove White Background…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"detectColor":bool=true (read the background colour on the image edges),"color":color=#ffffff (the background colour when it is not read),"tolerance":0..100=10 (% difference still taken as background; absorbs JPEG noise),"contour":0..10=2 (px of contour unmixed from the background),"removeHalo":bool=true (unmix the contour so no light halo is left),"interiorHoles":bool=false (also remove the background colour enclosed by the visual),"minHoleSize":1..1000000=100 (px; smaller enclosed areas stay),"holePoints":json (optional [[x, y], …] in document px: holes clicked by hand, each the clicked colour reached from there, its contour unmixed)} Removes the plain background from the image edges inwards on a copy of the layer named "Sans fond"; the source layer is hidden, unchanged"##,
            enabled: crate::filters::has_filterable_layer,
            run: remove_white,
            journal: true,
        },
        CommandSpec {
            id: COLOR_RANGE,
            label: "Color Range…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"select":"sampledColors|reds|yellows|greens|cyans|blues|magentas|highlights|midtones|shadows|skinTones|outOfGamut"="sampledColors","points":json ([[x, y], …] in document px: the colours to erase, picked on the image),"subtractPoints":json ([[x, y], …]: colours taken out of the range),"order":json (the clicks' order, "+" and "-"),"fuzziness":0..200=40,"localized":bool=false,"range":0..100=100,"tonalRange":json,"invert":bool=false} (Select › Color Range's settings). Erases the colour range, partially by its fuzziness, from a copy of the layer named "Sans fond"; the source layer is hidden, unchanged. Sampled Colors without a point erases nothing"##,
            enabled: crate::filters::has_filterable_layer,
            run: color_range,
            journal: true,
        },
        CommandSpec {
            id: FLAT_COLOR,
            label: "Flat Color…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"autoColors":bool=true (palette size found from the image),"colorCount":2..32=8 (palette size when not automatic),"bandWidth":1..5=2 (px from a contour examined),"darkening":0..40=8 (ΔL* darker than the shape to count as fringe),"hueTolerance":0..50=15 (ΔH* hue distance to the shape),"edges":"sharp|antialias"="sharp" (sharp edges, or a 1 px blend of the two colours),"protectedColors":json (["#rrggbb", …]: colours never replaced, an outline's black)} Cleans the dark fringe an AI upscale leaves along flat colour shapes: the colours grouped in a palette (k-means in L*a*b*), the shapes found, and the pixels of the edge band darker than their shape and of its hue given the shape's colour (the median of its inner pixels). Alpha is kept. `highlight`: true paints the pixels changed magenta (preview)"##,
            enabled: crate::filters::has_filterable_layer,
            run: flat_color,
            journal: true,
        },
        CommandSpec {
            id: RISO,
            label: "Riso Effect…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"inks":json ([{"color":"#rrggbb","opacity":0..100=92}, …]: 1 to 8 inks in printing order; opacity is how much an ink darkens those under it),"screen":"grain|points"="grain" (clustered stochastic grain, or round dots at each ink's angle),"frequency":5..150=25 (lines/inch at the document resolution),"minDot":0..50=5 (% density under which an ink is not printed),"offset":0..3=0.3 (mm: largest shift of an ink),"rotation":0..2=0.2 (degrees: largest turn of an ink),"grain":0..100=30 (% ink grain),"voids":0..100=15 (% ink voids),"roller":bool=false (roller marks),"seed":0..4294967295=1 (the draw of the registration and textures),"newDocument":bool=false (print the visible image into a new document instead),"output":str (a .png path: print the visible image there instead)} The visual as a risograph print on the active layer (or, with `newDocument` or `output`, the visible image printed into a new document and/or a PNG, the document left as it is): its colours separated into the inks (at most two overprinted per colour), each ink screened, slightly out of register and overprinted in order. Alpha becomes 0 or 1: the visual is the paper, its white kept where no ink lands; outside it the film stays clear"##,
            enabled: crate::filters::has_filterable_layer,
            run: riso,
            journal: true,
        },
        CommandSpec {
            id: REMOVE_SEMI_TRANSPARENT,
            label: "Remove Semi-Transparent Pixels…",
            menu: &["DTF"],
            shortcut: None,
            params: r##"{"threshold":1..100=62 (% opacity: at or above becomes opaque, below transparent),"width":1..64=2 (px of fringe treated around the transparency, holes included; pixels further inside are left alone)}"##,
            enabled: crate::filters::has_filterable_layer,
            run: remove_semi,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat Colour on the active layer: the dark fringe of a red square on blue takes the red;
    /// the inside, the blue and alpha stay; one history step; bad settings are refused.
    #[test]
    fn flat_color_cleans_the_fringe() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 40, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..40 {
                for x in 0..40 {
                    let inside = (10..30).contains(&x) && (10..30).contains(&y);
                    let edge = inside && (x < 12 || x >= 28 || y < 12 || y >= 28);
                    let px = if edge {
                        [0.55, 0.05, 0.05, 1.0]
                    } else if inside {
                        [0.85, 0.1, 0.1, 1.0]
                    } else {
                        [0.1, 0.2, 0.85, 1.0]
                    };
                    surf.write_pixel(x, y, &px);
                }
            }
            Ok(())
        })
        .unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        let px = |s: &Session, x: i32, y: i32| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(x, y, x + 1, y + 1));
        let before = s.active().unwrap().history.entries().len();
        s.execute(FLAT_COLOR, json!({"autoColors": false, "colorCount": 2})).unwrap();
        let p = px(&s, 10, 20);
        assert!((p[0] - 0.85).abs() < 0.02 && p[3] == 1.0, "{p:?}");
        assert!((px(&s, 2, 2)[2] - 0.85).abs() < 0.01, "the blue stays");
        assert_eq!(s.active().unwrap().history.entries().len(), before + 1);
        assert!(s.execute(FLAT_COLOR, json!({"bandWidth": 9})).is_err());
        assert!(s.execute(FLAT_COLOR, json!({"protectedColors": ["black"]})).is_err());
        assert!(s.execute(FLAT_COLOR, json!({"protectedColors": ["#000000"], "edges": "antialias"})).is_ok());
    }

    /// Riso Effect on the active layer: a pink square prints in its ink (opaque), the clear stays
    /// clear, alpha is 0 or 1, one history step; bad settings are refused.
    #[test]
    fn riso_prints_the_inks() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 40, "height": 40, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 10..30 {
                for x in 10..30 {
                    surf.write_pixel(x, y, &[0.91, 0.27, 0.49, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        let read = |s: &Session| s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 40, 40));
        let before = s.active().unwrap().history.entries().len();
        let inks = json!([{"color": "#e8457c", "opacity": 92}, {"color": "#2f6fb5"}]);
        s.execute(RISO, json!({"inks": inks, "offset": 0, "rotation": 0, "voids": 0, "grain": 0})).unwrap();
        let px = read(&s);
        assert_eq!(s.active().unwrap().history.entries().len(), before + 1);
        let at = |x: usize, y: usize| &px[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
        assert!(at(20, 20)[3] == 1.0 && (at(20, 20)[0] - 0.91).abs() < 0.03, "{:?}", at(20, 20));
        assert_eq!(at(2, 2)[3], 0.0);
        assert!(px.chunks(4).all(|p| p[3] == 0.0 || p[3] == 1.0));
        for bad in [
            json!({}),
            json!({"inks": []}),
            json!({"inks": [{"color": "pink"}]}),
            json!({"inks": [{"color": "#ffffff", "opacity": 300}]}),
            json!({"inks": inks, "screen": "lines"}),
            json!({"inks": inks, "frequency": 1000}),
            json!({"inks": inks, "roller": "yes"}),
            json!({"inks": (0..9).map(|_| json!({"color": "#000000"})).collect::<Vec<_>>()}),
        ] {
            assert!(s.execute(RISO, bad.clone()).is_err(), "{bad}");
        }
        assert!(s.execute(RISO, json!({"inks": inks, "screen": "points", "roller": true, "seed": 7})).is_ok());
        assert!(s.execute(RISO, json!({"inks": inks, "output": "/tmp/x.jpg"})).is_err());
        assert!(s.execute(RISO, json!({"inks": inks, "newDocument": "yes"})).is_err());
        // Into a new document and a PNG: the source document is left as it is.
        let source = read(&s);
        let docs = s.documents().len();
        let dir = std::env::temp_dir().join(format!("dtf-riso-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("print.png").to_string_lossy().into_owned();
        let r = s.execute(RISO, json!({"inks": inks, "newDocument": true, "output": png})).unwrap();
        assert_eq!(s.documents().len(), docs + 1);
        assert!(std::path::Path::new(&png).exists(), "{r}");
        assert!(r["name"].as_str().unwrap().ends_with("riso"));
        assert_eq!(s.documents()[0].doc.layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 40, 40)), source);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// DTF Color Range: the range picked on the image is erased on a copy "Sans fond" (partially by
    /// its fuzziness), the source is hidden and whole, one history step; without a sample nothing
    /// is done; the document's selection is kept.
    #[test]
    fn color_range_erases_on_a_copy() {
        let new = || {
            let mut s = Session::new();
            s.execute("file.new", json!({"width": 60, "height": 60, "resolution": 300, "background": "transparent"})).unwrap();
            s.edit("Paint", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for y in 0..60 {
                    for x in 0..60 {
                        // A white background around a red square.
                        let red = (20..40).contains(&x) && (20..40).contains(&y);
                        surf.write_pixel(x, y, &if red { [1.0, 0.0, 0.0, 1.0] } else { [1.0, 1.0, 1.0, 1.0] });
                    }
                }
                Ok(())
            })
            .unwrap();
            s
        };
        let alpha = |s: &Session, layer: photocraft_doc::LayerId, x: i32, y: i32| {
            s.active().unwrap().doc.layer(layer).unwrap().surface().unwrap().read_region(photocraft_geom::Rect::new(x, y, x + 1, y + 1))[3]
        };
        let mut s = new();
        let source = s.active().unwrap().active_layer.unwrap();
        let before = s.active().unwrap().history.entries().len();
        let range = json!({"select": "sampledColors", "points": [[2, 2]], "fuzziness": 10});
        s.execute(COLOR_RANGE, range.clone()).unwrap();
        let d = s.active().unwrap();
        let copy = d.active_layer.unwrap();
        assert_ne!(copy, source);
        assert_eq!(d.doc.layer(copy).unwrap().name, CUTOUT_LAYER);
        assert!(!d.doc.layer(source).unwrap().visible, "the source is hidden");
        assert!(d.doc.selection.is_none(), "no selection left behind");
        assert_eq!(d.history.entries().len(), before + 1, "one history step");
        assert_eq!(alpha(&s, copy, 2, 2), 0.0, "the white background is erased");
        assert_eq!(alpha(&s, copy, 30, 30), 1.0, "the red square stays");
        assert_eq!(alpha(&s, source, 2, 2), 1.0, "the source is untouched");
        // No point clicked: refused, nothing done (not the foreground colour).
        let mut s = new();
        let layers = s.active().unwrap().doc.layer_count();
        let err = s.execute(COLOR_RANGE, json!({"select": "sampledColors"})).unwrap_err().to_string();
        assert!(err.contains(NO_COLOR_RANGE_SAMPLE), "{err}");
        assert_eq!(s.active().unwrap().doc.layer_count(), layers);
        // A selection made before limits the range and is kept.
        let mut s = new();
        s.execute("select.all", json!({})).unwrap();
        s.execute(COLOR_RANGE, range).unwrap();
        assert!(s.active().unwrap().doc.selection.is_some(), "the selection is put back");
    }

    /// The screen runs band by band on the copy (little memory): the same pixels as the filter
    /// over the whole layer at once, without a seam between bands, progress up to the end.
    #[test]
    fn halftone_in_bands_matches_the_whole_layer_at_once() {
        let (w, h) = (2200u32, 600u32);
        assert!(band_rows(w, 4) < h as i32, "several bands");
        let mut s = Session::new();
        s.execute("file.new", json!({"width": w, "height": h, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Ramp", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..h as i32 {
                for x in 0..w as i32 {
                    let v = (x as f32 / w as f32 + y as f32 / h as f32) / 2.0;
                    surf.write_pixel(x, y, &[v, 1.0 - v, 0.3, 0.2 + 0.6 * v]);
                }
            }
            Ok(())
        })
        .unwrap();
        let source = s.active().unwrap().active_layer.unwrap();
        let before = s.active().unwrap().doc.layer(source).unwrap().surface().unwrap().clone();
        let job = crate::jobs::JobCtx::new();
        s.set_inline_job_ctx(Some(job.clone()));
        let params = json!({"mode": "darkGarment", "frequency": 40, "angle": 15});
        s.execute(HALFTONE, params.clone()).unwrap();
        assert!((job.fraction() - 1.0).abs() < 1e-6, "progress reaches the end: {}", job.fraction());
        // The whole layer at once, through the filter kernel.
        let d = s.active().unwrap();
        let mut p2 = params.clone();
        p2["__cellPx"] = json!(300.0 / 40.0);
        let fp = params_for(HALFTONE, &p2).unwrap();
        let format = before.format();
        let ctx = photocraft_algo::Ctx { bounds: d.doc.bounds(), mode: format.mode, alpha: format.alpha };
        let area = photocraft_algo::output_area(&fp, before.content_bounds(), d.doc.bounds(), None);
        let whole = photocraft_algo::kernel(&fp, &photocraft_algo::Image::read(&before, area), area, &ctx);
        let screened = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(area);
        assert_eq!(screened.len(), whole.len());
        let differ = screened.iter().zip(&whole).filter(|(a, b)| (*a - *b).abs() > 1.0 / 255.0).count();
        assert_eq!(differ, 0, "banded and whole differ on {differ} samples");
        // Undo: one step back to the document before the screen's last step.
        assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("DTF Halftone"));
    }

    fn session_with_ramp() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 200, "height": 40, "resolution": 300, "background": "transparent"})).unwrap();
        // Paint an alpha ramp on the active layer.
        s.edit("Ramp", |doc, active| {
            let id = active.unwrap();
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            for x in 0..200 {
                for y in 0..40 {
                    surf.write_pixel(x, y, &[1.0, 0.0, 0.0, x as f32 / 199.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    fn alphas(s: &Session) -> Vec<f32> {
        let d = s.active().unwrap();
        let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let surf = l.surface().unwrap();
        let mut v = vec![];
        for y in 0..40 {
            for x in 0..200 {
                v.push(surf.pixel(x, y)[3]);
            }
        }
        v
    }

    #[test]
    fn remove_semi_transparent_makes_the_fringe_binary_and_undoes() {
        let mut s = session_with_ramp();
        let before = alphas(&s);
        s.execute(REMOVE_SEMI_TRANSPARENT, json!({"threshold": 50})).unwrap();
        let a = alphas(&s);
        // The ramp starts transparent at x = 0: x = 1 and 2 are its fringe, the rest stays.
        let (w, changed) = (200, a.iter().zip(&before).filter(|(x, y)| x != y).count());
        assert!(changed > 0 && a.iter().step_by(w).all(|v| *v == 0.0));
        assert_eq!(a[100], before[100]);
        assert!(s.undo());
        assert_eq!(alphas(&s), before);
    }

    #[test]
    fn halftone_is_binary_and_uses_the_resolution() {
        let mut s = session_with_ramp();
        s.execute(HALFTONE, json!({"frequency": 30, "angle": 0, "minDot": 0, "maxDot": 100})).unwrap();
        let a = alphas(&s);
        assert!(a.iter().all(|v| *v == 0.0 || *v == 1.0));
        let mean: f32 = a.iter().sum::<f32>() / a.len() as f32;
        assert!((mean - 0.5).abs() < 0.08, "mean coverage {mean}");
    }

    #[test]
    fn halftone_builds_its_group_and_keeps_the_source() {
        let mut s = session_with_ramp();
        let source = s.active().unwrap().active_layer.unwrap();
        let before = alphas(&s);
        s.execute(HALFTONE, json!({"mode": "semiTransparent", "frequency": 30})).unwrap();
        let d = s.active().unwrap();
        let names: Vec<String> = d.doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect();
        for want in [HALFTONE_GROUP, HALFTONE_LAYER] {
            assert!(names.iter().any(|n| n == want), "{want} in {names:?}");
        }
        assert!(!names.iter().any(|n| n == HALFTONE_BACKGROUND), "no control fill for the semi-transparent pixels: {names:?}");
        let src = d.doc.layer(source).unwrap();
        assert!(!src.visible, "the source is hidden");
        assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().name, HALFTONE_LAYER);
        // The group is open: the Layers panel, revealing the copy, would otherwise open it while
        // the screen runs, and the app discards a job whose document changed.
        let group = d.doc.walk().into_iter().find(|(_, _, l)| l.name == HALFTONE_GROUP).map(|(_, _, l)| l.content.clone());
        assert!(matches!(group, Some(photocraft_doc::LayerContent::Group(g)) if g.expanded), "the Halftone DTF group is open");
        // The screened copy is binary; the source keeps its soft alpha.
        assert!(alphas(&s).iter().all(|v| *v == 0.0 || *v == 1.0));
        let surf = d.doc.layer(source).unwrap().surface().unwrap();
        assert!((surf.pixel(100, 5)[3] - before[5 * 200 + 100]).abs() < 1e-6);
        // Opaque areas stay solid in semi-transparent mode.
        assert_eq!(alphas(&s)[5 * 200 + 199], 1.0);
        // The structure step and the screen undo back to the original.
        assert!(s.undo() && s.undo());
        assert_eq!(s.active().unwrap().doc.layers.len(), 1);
        assert!(s.active().unwrap().doc.layers[0].visible);
    }

    #[test]
    fn halftone_control_fill_follows_the_garment() {
        for (mode, want) in [("darkGarment", Some("#231c1c")), ("lightGarment", Some("#ffffff")), ("semiTransparent", None)] {
            let mut s = session_with_ramp();
            s.execute(HALFTONE, json!({"mode": mode})).unwrap();
            let d = s.active().unwrap();
            let fill = d.doc.walk().into_iter().find(|(_, _, l)| l.name == HALFTONE_BACKGROUND).map(|(_, _, l)| l.clone());
            assert_eq!(fill.is_some(), want.is_some(), "{mode}");
            if let (Some(l), Some(hex)) = (fill, want) {
                let photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Solid(c)) = &l.content else { panic!("{mode}: not a solid fill") };
                let rgb = [0, 1, 2].map(|i| (c.c[i] * 255.0).round() as u8);
                assert_eq!(format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]), hex, "{mode}");
            }
        }
    }

    /// A white 30 × 20 picture (as a JPEG opens: a Background layer) with a black square.
    fn session_with_logo() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 30, "height": 20, "resolution": 300, "background": "white"})).unwrap();
        s.edit("Logo", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 5..15 {
                for x in 10..20 {
                    let c = if (13..17).contains(&x) && (8..12).contains(&y) { 1.0 } else { 0.0 };
                    surf.write_pixel(x, y, &[c, c, c, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    #[test]
    fn remove_white_cuts_out_a_copy_and_keeps_the_source() {
        let mut s = session_with_logo();
        let source = s.active().unwrap().active_layer.unwrap();
        s.execute(REMOVE_WHITE, json!({})).unwrap();
        let d = s.active().unwrap();
        let copy = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert_eq!(copy.name, CUTOUT_LAYER);
        let surf = copy.surface().unwrap();
        assert_eq!(surf.pixel(0, 0)[3], 0.0, "the white around is removed");
        assert_eq!(surf.pixel(11, 6)[3], 1.0, "the visual stays");
        assert_eq!(surf.pixel(15, 10)[3], 1.0, "the white inside stays (interior holes off)");
        let src = d.doc.layer(source).unwrap();
        assert!(!src.visible, "the source is hidden");
        assert_eq!(src.surface().unwrap().pixel(0, 0)[3], 1.0, "and untouched");
        // With interior holes, the white square inside goes too.
        let mut s = session_with_logo();
        s.execute(REMOVE_WHITE, json!({"interiorHoles": true, "minHoleSize": 4})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(15, 10)[3], 0.0);
        // The copy and the cut-out undo back to the picture alone.
        assert!(s.undo() && s.undo());
        assert_eq!(s.active().unwrap().doc.layers.len(), 1);
        assert!(s.active().unwrap().doc.layers[0].visible);
        assert!(s.execute(REMOVE_WHITE, json!({"color": "white"})).is_err());
        assert!(s.execute(REMOVE_WHITE, json!({"tolerance": 300})).is_err());
    }

    #[test]
    fn bad_params_are_refused_without_editing() {
        let mut s = session_with_ramp();
        let before = alphas(&s);
        assert!(s.execute(HALFTONE, json!({"shape": "star"})).is_err());
        assert!(s.execute(HALFTONE, json!({"frequency": 0})).is_err());
        assert!(s.execute(HALFTONE, json!({"target": 3})).is_err());
        assert!(s.execute(REMOVE_SEMI_TRANSPARENT, json!({"threshold": 500})).is_err());
        assert_eq!(alphas(&s), before);
    }





    #[test]
    fn vectorization_sizes_and_colour_counts() {
        assert_eq!(vector_scale(1000), Some(3), "3 000 px is as close to 2 500 as 2 000: the larger");
        assert_eq!(vector_scale(700), Some(4));
        assert_eq!(vector_scale(1499), Some(2));
        assert_eq!(vector_scale(1500), None);
        assert_eq!(vector_scale(30), Some(4));
        let flat: Vec<f32> = (0..1000).flat_map(|i| if i % 3 == 0 { [1.0, 0.0, 0.0, 1.0] } else { [0.1, 0.2, 0.9, 1.0] }).collect();
        assert_eq!(dominant_colours(&flat), 2);
        let gradient: Vec<f32> = (0..65_536).flat_map(|i| [(i % 256) as f32 / 255.0, (i / 256) as f32 / 255.0, 0.5, 1.0]).collect();
        assert!(dominant_colours(&gradient) > VECTOR_MAX_COLOURS);
        assert_eq!(dominant_colours(&[0.3, 0.3, 0.3, 0.0]), 0, "transparent pixels don't count");
    }

    /// A small transparent logo from a JPEG: laid on white, enlarged ×4 by the network, its edges
    /// white (not black, not transparent).
    #[test]
    fn optimize_for_vectorization_prepares_the_pixels() {
        let (w, h) = (30u32, 20u32);
        let px: Vec<[f32; 4]> = (0..w * h).map(|i| if (6..14).contains(&(i / w)) && (9..21).contains(&(i % w)) { [0.8, 0.1, 0.1, 1.0] } else { [0.0, 0.0, 0.0, 0.0] }).collect();
        let p = prepare_for_vectorization(w, h, &px, true, &photocraft_raster::Interrupt::NONE).unwrap();
        assert_eq!((p.width, p.height, p.scale, p.unsuitable()), (120, 80, Some(4), false));
        let at = |x: u32, y: u32| p.px[(y * p.width + x) as usize];
        for c in [at(0, 0), at(119, 79), at(60, 2)] {
            assert!(c[3] == 1.0 && c[0] > 0.95 && c[1] > 0.95 && c[2] > 0.95, "white: {c:?}");
        }
        let c = at(60, 40);
        assert!(c[0] > 0.6 && c[1] < 0.3, "{c:?}");
        assert!(!p.png().unwrap().is_empty());
        // Long enough: as it is, on white; a gradient is flagged.
        let (w, h) = (1600u32, 40u32);
        let grad: Vec<[f32; 4]> = (0..w * h).map(|i| [(i % w) as f32 / w as f32, (i / w) as f32 / h as f32, 0.4, 1.0]).collect();
        let p = prepare_for_vectorization(w, h, &grad, false, &photocraft_raster::Interrupt::NONE).unwrap();
        assert_eq!((p.width, p.scale, p.unsuitable()), (1600, None, true));
        assert!(from_jpeg(None, "logo.JPG") && from_jpeg(Some("/a/b.jpeg"), "x") && !from_jpeg(Some("/a/b.png"), "b.png"));
    }

    /// The command leaves the document alone and writes the prepared PNG.
    #[test]
    fn optimize_for_vectorization_writes_a_png() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 1600, "height": 100, "resolution": 300, "background": "white"})).unwrap();
        let path = std::env::temp_dir().join(format!("dtf-vecto-{}.png", std::process::id())).to_string_lossy().into_owned();
        let r = s.execute(OPTIMIZE_VECTOR, json!({"path": path})).unwrap();
        assert_eq!((r["width"].as_u64(), r["scale"].as_u64()), (Some(1600), None), "{r}");
        assert!(std::fs::metadata(&path).is_ok_and(|m| m.len() > 0));
        assert_eq!(s.documents().len(), 1);
        let _ = std::fs::remove_file(path);
    }

    /// A resolution given (Print Conformity's buttons) sets the copy's ppi, whatever keepPrintSize.
    #[test]
    fn ai_upscale_takes_the_resolution_given() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 24, "height": 16, "resolution": 72, "background": "white"})).unwrap();
        s.execute(UPSCALE, json!({"scale": "3", "resolution": 300})).unwrap();
        let d = s.active().unwrap();
        assert_eq!((d.doc.size.width, d.doc.size.height), (72, 48));
        assert!((d.doc.resolution_dpi - 300.0).abs() < 0.01);
        assert!(s.execute(UPSCALE, json!({"scale": "2", "resolution": 5000})).is_err());
    }

    #[test]
    fn ai_upscale_doubles_the_document_and_keeps_print_size() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 24, "height": 16, "resolution": 150, "background": "transparent"})).unwrap();
        s.edit("Dot", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 4..12 {
                for x in 6..18 {
                    surf.write_pixel(x, y, &[0.9, 0.2, 0.1, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
        let r = s.execute(UPSCALE, json!({"scale": "2"})).unwrap();
        assert_eq!((r["width"].as_u64(), r["height"].as_u64()), (Some(48), Some(32)), "{r}");
        let d = s.active().unwrap();
        assert_eq!((d.doc.size.width, d.doc.size.height), (48, 32));
        assert!((d.doc.resolution_dpi - 300.0).abs() < 0.01);
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        let c = surf.pixel(24, 16);
        assert!(c[3] > 0.9 && c[0] > 0.7 && c[1] < 0.4, "the red block is enlarged: {c:?}");
        assert!(surf.pixel(2, 2)[3] < 0.05, "transparent corner stays clear");
        // The upscale runs on a copy named "<name> x2"; the original keeps its size.
        assert_eq!(s.documents().len(), 2);
        assert!(d.doc.name.ends_with(" x2"), "{}", d.doc.name);
        assert_eq!(s.documents()[0].doc.size.width, 24);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.size.width, 24);
        assert!(s.execute(UPSCALE, json!({"scale": "5"})).is_err());
    }


    /// Started as in the app (`Session::start`), the enlargement and the screen run as background
    /// jobs after their copy and layers, so the progress dialog shows and the window stays live.
    #[test]
    fn upscale_and_halftone_run_as_background_jobs() {
        use crate::jobs::Started;
        let wait = |s: &mut Session| {
            let t = std::time::Instant::now();
            while !s.jobs().is_empty() {
                s.poll_jobs();
                assert!(t.elapsed().as_secs() < 120, "the job did not finish");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 24, "height": 16, "resolution": 72, "background": "white"})).unwrap();
        let r = s.start(UPSCALE, json!({"scale": "2"})).unwrap();
        assert!(matches!(r, Started::Job(_)), "AI Upscale ran inline");
        assert_eq!(s.documents().len(), 2);
        let copy = s.active().unwrap().doc.id;
        assert!(s.job_on(copy).is_some(), "the job runs on the copy");
        wait(&mut s);
        assert_eq!(s.active().unwrap().doc.size.width, 48);
        let mut s = session_with_ramp();
        let r = s.start(HALFTONE, json!({"frequency": 30})).unwrap();
        assert!(matches!(r, Started::Job(_)), "DTF Halftone ran inline");
        wait(&mut s);
        assert!(alphas(&s).iter().all(|v| *v == 0.0 || *v == 1.0));
    }

    #[test]
    fn control_background_goes_under_a_background_layer_picture() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 30, "height": 20, "background": "white"})).unwrap();
        s.execute(CONTROL_BACKGROUND, json!({})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.doc.layers.len(), 2);
        assert_eq!(d.doc.layers[0].name, BACKFILL, "the fill is at the bottom");
        assert!(!d.doc.is_background(d.doc.layers[1].id));
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    }

    /// After Print Conformity (2 px of transparency around the visual), Remove White Background
    /// still reads the background colour and removes it.
    #[test]
    fn the_cutout_works_after_conformity() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 60, "height": 40, "resolution": 300, "background": "white"})).unwrap();
        s.execute("select.rect", json!({"x": 20, "y": 10, "width": 20, "height": 20})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute(CONFORMITY, json!({"width": 0, "height": 0, "resolution": 300})).unwrap();
        s.execute(REMOVE_WHITE, json!({})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surf.pixel(5, 5)[3], 0.0, "the white background is removed");
        assert_eq!(surf.pixel(30, 20)[3], 1.0, "the visual stays");
    }

    /// Holes clicked by hand are cut with the background, in the same step.
    #[test]
    fn clicked_holes_are_cut_with_the_background() {
        let mut s = session_with_logo();
        s.execute(REMOVE_WHITE, json!({"holePoints": [[14.6, 9.2]]})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!((surf.pixel(14, 9)[3], surf.pixel(2, 2)[3], surf.pixel(11, 6)[3]), (0.0, 0.0, 1.0));
    }

    /// An already transparent file: nothing is detected, nothing removed, the user is told.
    #[test]
    fn an_already_transparent_file_is_not_cut_into() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 30, "height": 30, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Logo", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..30 {
                for x in 0..30 {
                    let d = ((x as f32 - 14.5).powi(2) + (y as f32 - 14.5).powi(2)).sqrt();
                    let c = if d < 4.0 { [1.0, 1.0, 1.0, 1.0] } else if d < 9.0 { [0.7, 0.5, 0.3, 1.0] } else if d < 12.0 { [0.3, 0.2, 0.1, 1.0] } else { [0.0; 4] };
                    surf.write_pixel(x, y, &c);
                }
            }
            Ok(())
        })
        .unwrap();
        let layer = s.active().unwrap().active_layer.unwrap();
        assert_eq!(detected_background(&s.active().unwrap().doc, layer, 10.0), None);
        let layers = s.active().unwrap().doc.layers.len();
        assert!(s.execute(REMOVE_WHITE, json!({})).unwrap_err().to_string().contains("No plain background"));
        assert_eq!(s.active().unwrap().doc.layers.len(), layers, "no copy made");
        // A hole clicked in the white centre is still cut, the dark outline stays.
        s.execute(REMOVE_WHITE, json!({"holePoints": [[15, 15]]})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!((surf.pixel(15, 15)[3], surf.pixel(15, 4)[3]), (0.0, 1.0));
        // A white file is detected as white.
        let s = session_with_logo();
        let st = s.active().unwrap();
        assert!(detected_background(&st.doc, st.active_layer.unwrap(), 10.0).is_some_and(|c| c.iter().all(|v| *v > 0.99)));
    }

    /// Remove Semi-Transparent Pixels works on the fringe only (the antialiasing inside stays).
    #[test]
    fn transparent_pixels_work_on_the_fringe_only() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 30, "height": 10, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Visual", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for x in 5..25 {
                for y in 2..8 {
                    let a = if x == 5 { 0.4 } else if x == 15 { 0.5 } else { 1.0 };
                    surf.write_pixel(x, y, &[0.1, 0.1, 0.1, a]);
                }
            }
            Ok(())
        })
        .unwrap();
        s.execute(REMOVE_SEMI_TRANSPARENT, json!({"threshold": 62, "width": 2})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!((surf.pixel(5, 4)[3], surf.pixel(10, 4)[3]), (0.0, 1.0));
        assert!((surf.pixel(15, 4)[3] - 0.5).abs() < 0.01, "the semi-transparent pixel inside stays");
    }

    /// Remove Fringe recolours the edge of the holes too, not only the outer edge.
    #[test]
    fn defringe_treats_the_edge_of_the_holes() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 20, "height": 20, "resolution": 300, "background": "transparent"})).unwrap();
        s.edit("Visual", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 2..18 {
                for x in 2..18 {
                    // Red, a white line around the hole (8..12), the hole transparent.
                    let hole = (8..12).contains(&x) && (8..12).contains(&y);
                    let line = (7..13).contains(&x) && (7..13).contains(&y);
                    let c = if hole { [0.0, 0.0, 0.0, 0.0] } else if line { [1.0, 1.0, 1.0, 1.0] } else { [1.0, 0.0, 0.0, 1.0] };
                    surf.write_pixel(x, y, &c);
                }
            }
            Ok(())
        })
        .unwrap();
        s.execute(DEFRINGE, json!({"width": 1})).unwrap();
        let d = s.active().unwrap();
        let px = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().pixel(7, 10);
        assert!(px[1] < 0.01 && px[0] > 0.99, "the white line around the hole is recoloured: {px:?}");
    }

    /// A trimmed visual gets 2 px of transparency on every side, after the resize.
    #[test]
    fn conformity_leaves_a_transparent_margin_around_a_trimmed_visual() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 100, "height": 100, "resolution": 300, "background": "transparent"})).unwrap();
        s.execute("select.rect", json!({"x": 20, "y": 30, "width": 40, "height": 20})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        // 40 px wide at 300 ppi stays 40 px: 40 / 300 * 2.54 cm.
        s.execute(CONFORMITY, json!({"width": 40.0 / 300.0 * 2.54, "height": 0, "resolution": 300})).unwrap();
        let d = s.active().unwrap();
        assert_eq!((d.doc.size.width, d.doc.size.height), (44, 24));
        let px = photocraft_compose::flatten(&d.doc);
        let alpha = |x: usize, y: usize| px.px[y * 44 + x][3];
        assert_eq!((alpha(0, 0), alpha(1, 12), alpha(2, 12), alpha(41, 12), alpha(42, 12)), (0.0, 0.0, 1.0, 1.0, 0.0));
        assert_eq!(d.doc.layers[0].name, "origin");
    }

    /// A second control background (another colour) replaces the first: one "backfill" only.
    #[test]
    fn control_background_replaces_the_previous_one() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 30, "height": 20, "background": "transparent"})).unwrap();
        s.execute(CONTROL_BACKGROUND, json!({"color": "#231c1c"})).unwrap();
        s.execute(CONTROL_BACKGROUND, json!({"color": "#ffffff"})).unwrap();
        let d = s.active().unwrap();
        let fills = d.doc.walk().into_iter().filter(|(_, _, l)| l.name == BACKFILL).count();
        assert_eq!((fills, d.doc.layers.len()), (1, 2));
        s.execute(REMOVE_CONTROL_BACKGROUND, json!({})).unwrap();
        assert_eq!(s.active().unwrap().doc.layers.len(), 1);
    }

    #[test]
    fn conformity_keeps_the_proportions() {
        // 200 × 100 px at 300 ppi: 10 cm wide is 1181 px, the height follows.
        assert_eq!(conformity_size(200, 100, 10.0, 0.0, 300.0), Some((1181, 591)));
        assert_eq!(conformity_size(200, 100, 0.0, 10.0, 300.0), Some((2362, 1181)));
        // Both sides: the largest size that fits inside 10 × 10 cm.
        assert_eq!(conformity_size(200, 100, 10.0, 10.0, 300.0), Some((1181, 591)));
        assert_eq!(conformity_size(100, 200, 10.0, 10.0, 300.0), Some((591, 1181)));
        assert_eq!(conformity_size(200, 100, 0.0, 0.0, 300.0), None);
    }

    #[test]
    fn upscale_copy_takes_the_scale_in_its_name_and_the_original_folder() {
        let (name, hint) = upscale_copy_name("BOISERIE.png", Some("/films/BOISERIE.png"), 3.0);
        assert_eq!(name, "BOISERIE x3");
        // Compared as paths: Windows joins the name with `\`.
        assert_eq!(hint.map(std::path::PathBuf::from), Some(std::path::Path::new("/films").join("BOISERIE x3.png")));
        assert_eq!(upscale_copy_name("Untitled-1", None, 2.0), ("Untitled-1 x2".to_string(), None));
    }

    #[test]
    fn workflow_windows_run_their_steps() {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 300, "height": 200, "resolution": 72, "background": "white"})).unwrap();
        let r = s.execute(CONFORMITY, json!({"height": 10, "resolution": 300, "trim": false})).unwrap();
        assert_eq!(r["height"], 1181, "10 cm at 300 ppi: {r}");
        let d = s.active().unwrap();
        assert!(!d.doc.is_background(d.doc.layers[0].id));
        assert_eq!(d.doc.layers[0].name, "origin");
        s.execute(CONTROL_BACKGROUND, json!({"color": "#102030"})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.doc.layers.len(), 2);
        assert_eq!(d.doc.layers[0].name, BACKFILL, "the fill is at the bottom");
        assert_eq!(d.doc.layer(d.active_layer.unwrap()).unwrap().name, "origin", "the artwork stays targeted");
        s.execute(SATURATION, json!({"saturation": 20})).unwrap();
        s.execute(SHARPEN, json!({})).unwrap();
        s.execute(DEFRINGE, json!({"width": 2})).unwrap();
        let r = s.execute(REMOVE_CONTROL_BACKGROUND, json!({})).unwrap();
        assert_eq!(r["deleted"], 1);
        assert!(s.execute(REMOVE_CONTROL_BACKGROUND, json!({})).is_err());
        assert!(s.execute(CONTROL_BACKGROUND, json!({"color": "red"})).is_err());
        assert!(s.execute(CONFORMITY, json!({"depth": "32"})).is_err());
    }

    #[test]
    fn disabled_without_a_document() {
        let s = Session::new();
        assert!(!s.is_enabled(HALFTONE));
        assert!(!s.is_enabled(REMOVE_SEMI_TRANSPARENT));
    }
}
