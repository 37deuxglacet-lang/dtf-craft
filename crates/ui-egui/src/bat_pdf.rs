// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! The Mockup's proof sheet (bon à tirer): an A4 PDF, one page per visual.
//!
//! Each page: the workshop's logo and the sheet's number and date; the client, the product and
//! the technique; the mockup with the visual's outline and its sizes; the visual alone on a
//! checkerboard; its size, placement, position from the neckline and resolution; its colours;
//! the workshop's own note; the two signature boxes; the workshop's details at the foot.
//!
//! Written like the colour sheet (standard Helvetica, WinAnsi text, RGB images with their
//! transparency as a soft mask). A logo from a PDF or an Illustrator file is placed as it is,
//! vector, by `photocraft_io::pdf_stamp`; any other logo is an image.

use std::sync::Arc;

use crate::color_sheet::{Font, PAGE_H, PAGE_W, Page, fit, hex, rgb_ops, stream, wrap};

/// A logo: pixels (straight RGBA, 8 bits: width, height, pixels) or a PDF page drawn as it is.
#[derive(Clone, Debug, PartialEq)]
pub enum Art {
    Image(usize, usize, Vec<u8>),
    Vector { bytes: Arc<Vec<u8>>, page: usize },
}

/// The workshop's details: the sheet's header and footer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workshop {
    pub logo: Option<Art>,
    pub name: String,
    pub address: String,
    pub phone: String,
    pub email: String,
    pub website: String,
    pub siret: String,
    pub note: String,
}

/// One of a visual's colours.
#[derive(Clone, Debug, PartialEq)]
pub struct BatColor {
    pub rgb: [u8; 3],
    /// The nearest swatch of the loaded book.
    pub swatch: Option<String>,
}

/// One visual's page.
#[derive(Clone, Debug, PartialEq)]
pub struct BatPage {
    /// The mockup, straight RGBA.
    pub mockup: (usize, usize, Vec<u8>),
    /// The visual's outline on the mockup (its pixels).
    pub outline: Vec<[f64; 2]>,
    /// The neckline marker and the axis through it, on the mockup.
    pub neck: Option<[f64; 2]>,
    pub width_cm: f64,
    pub height_cm: f64,
    pub placement: String,
    /// "Top 8.0 cm below the neckline…" (none: no marker).
    pub position: Option<String>,
    pub resolution: String,
    pub file_name: String,
    pub logo: Art,
    pub colors: Vec<BatColor>,
}

/// Everything the sheet shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bat {
    pub number: String,
    pub date: String,
    pub client: String,
    pub reference: String,
    pub product: String,
    pub quantity: String,
    pub workshop: Workshop,
    pub pages: Vec<BatPage>,
}

const MARGIN: f64 = 40.0;
const INK: [u8; 3] = [0x1c, 0x1c, 0x1c];
const DIM: [u8; 3] = [0x6b, 0x6b, 0x72];
const NAVY: [u8; 3] = [0x1f, 0x2a, 0x44];
const MAGENTA: [u8; 3] = [0xc0, 0x26, 0xa8];
/// Most colours listed per visual.
pub const MAX_COLORS: usize = 10;

fn or_dash(s: &str) -> String {
    if s.trim().is_empty() { "—".into() } else { s.trim().to_string() }
}

/// A rectangle's border, `y` its top.
fn frame(p: &mut Page, x: f64, y: f64, w: f64, h: f64, grey: f64) {
    p.ops.push_str(&format!("q {grey:.3} G 0.75 w {x:.2} {:.2} {w:.2} {h:.2} re S Q\n", PAGE_H - y - h));
}

fn fill_rect(p: &mut Page, x: f64, y: f64, w: f64, h: f64, rgb: [u8; 3]) {
    p.ops.push_str(&format!("q {} rg {x:.2} {:.2} {w:.2} {h:.2} re f Q\n", rgb_ops(rgb), PAGE_H - y - h));
}

/// A light checkerboard (transparency) filling the box.
fn checker(p: &mut Page, x: f64, y: f64, w: f64, h: f64) {
    fill_rect(p, x, y, w, h, [255, 255, 255]);
    let s = 8.0;
    let mut ops = format!("q {} rg\n", rgb_ops([0xe9, 0xe9, 0xec]));
    let (nx, ny) = ((w / s).ceil() as usize, (h / s).ceil() as usize);
    for j in 0..ny {
        for i in 0..nx {
            if (i + j) % 2 == 1 {
                let (cx, cy) = (x + i as f64 * s, y + j as f64 * s);
                let (cw, ch) = (s.min(x + w - cx), s.min(y + h - cy));
                ops.push_str(&format!("{cx:.2} {:.2} {cw:.2} {ch:.2} re\n", PAGE_H - cy - ch));
            }
        }
    }
    ops.push_str("f Q\n");
    p.ops.push_str(&ops);
}

/// The image `k` fitted in the box, centred; its placed rectangle (x, top y, scale).
fn place_image(p: &mut Page, k: usize, (iw, ih): (usize, usize), x: f64, y: f64, bw: f64, bh: f64) -> (f64, f64, f64) {
    if iw == 0 || ih == 0 {
        return (x, y, 0.0);
    }
    let s = (bw / iw as f64).min(bh / ih as f64);
    let (w, h) = (iw as f64 * s, ih as f64 * s);
    let (x, y) = (x + (bw - w) / 2.0, y + (bh - h) / 2.0);
    p.ops.push_str(&format!("q {w:.3} 0 0 {h:.3} {x:.3} {:.3} cm /Im{k} Do Q\n", PAGE_H - y - h));
    (x, y, s)
}

/// A dimension line from `a` to `b` (page points, y from the top) with its ticks and its label.
fn dimension(p: &mut Page, a: [f64; 2], b: [f64; 2], label: &str, vertical: bool) {
    let c = rgb_ops(MAGENTA);
    let (ax, ay, bx, by) = (a[0], PAGE_H - a[1], b[0], PAGE_H - b[1]);
    let t = 3.0;
    let ticks = if vertical {
        format!("{:.2} {ay:.2} m {:.2} {ay:.2} l {:.2} {by:.2} m {:.2} {by:.2} l", ax - t, ax + t, bx - t, bx + t)
    } else {
        format!("{ax:.2} {:.2} m {ax:.2} {:.2} l {bx:.2} {:.2} m {bx:.2} {:.2} l", ay - t, ay + t, by - t, by + t)
    };
    p.ops.push_str(&format!("q {c} RG 0.8 w {ax:.2} {ay:.2} m {bx:.2} {by:.2} l {ticks} S Q\n"));
    let w = crate::color_sheet::width(Font::Bold, 7.5, label);
    if vertical {
        let my = (a[1] + b[1]) / 2.0 + 2.5;
        p.text(Font::Bold, 7.5, a[0] + 5.0, my, MAGENTA, label);
    } else {
        p.text(Font::Bold, 7.5, (a[0] + b[0]) / 2.0 - w / 2.0, a[1] - 4.0, MAGENTA, label);
    }
}

/// A label above one or two lines, in a bordered box (`y` its top).
fn info_box(p: &mut Page, x: f64, y: f64, w: f64, h: f64, label: &str, lines: &[String]) {
    frame(p, x, y, w, h, 0.80);
    p.text(Font::Bold, 7.0, x + 7.0, y + 11.0, DIM, &fit(Font::Bold, 7.0, &label.to_uppercase(), w - 14.0));
    for (i, l) in lines.iter().take(2).enumerate() {
        p.text(Font::Regular, 9.0, x + 7.0, y + 24.0 + 12.0 * i as f64, INK, &fit(Font::Regular, 9.0, l, w - 14.0));
    }
}

/// A placed vector logo: its page, the box (x, top y, w, h) in page points (y from the top).
struct VectorAt {
    page: usize,
    art: Art,
    rect: [f64; 4],
}

/// The logo in the box: an image registered in `images`, or a vector page placed afterwards.
#[allow(clippy::too_many_arguments)]
fn logo(p: &mut Page, page: usize, art: &Art, x: f64, y: f64, w: f64, h: f64, images: &mut Vec<(usize, usize, Vec<u8>)>, vectors: &mut Vec<VectorAt>) {
    match art {
        Art::Image(iw, ih, px) => {
            let k = images.len();
            images.push((*iw, *ih, px.clone()));
            place_image(p, k, (*iw, *ih), x, y, w, h);
        }
        Art::Vector { .. } => vectors.push(VectorAt { page, art: art.clone(), rect: [x, y, w, h] }),
    }
}

/// The workshop's details on one or two lines, and the page number.
fn footer(p: &mut Page, ws: &Workshop, n: usize, of: usize) {
    let y = PAGE_H - MARGIN + 6.0;
    p.line(MARGIN, PAGE_W - MARGIN, y - 12.0, 0.5, 0.75);
    let parts: Vec<&str> = [&ws.name, &ws.address, &ws.phone, &ws.email, &ws.website, &ws.siret].iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    let page = crate::i18n::fmt(tl!("Page {n} / {of}"), &[("n", &n.to_string()), ("of", &of.to_string())]);
    let pw = crate::color_sheet::width(Font::Regular, 7.5, &page);
    p.text_right(Font::Regular, 7.5, PAGE_W - MARGIN, y, DIM, &page);
    let lines = wrap(Font::Regular, 7.5, &parts.join(" · "), PAGE_W - 2.0 * MARGIN - pw - 16.0);
    for (i, l) in lines.iter().take(2).enumerate() {
        p.text(Font::Regular, 7.5, MARGIN, y + 10.0 * i as f64 - if lines.len() > 1 { 5.0 } else { 0.0 }, DIM, l);
    }
}

/// The sheet as a PDF file.
pub fn pdf(b: &Bat) -> Result<Vec<u8>, String> {
    if b.pages.is_empty() {
        return Err(tl!("Add a visual first").to_string());
    }
    let mut pages: Vec<Page> = Vec::new();
    // Images by page: (page, image).
    let mut images: Vec<Vec<(usize, usize, Vec<u8>)>> = Vec::new();
    let mut vectors: Vec<VectorAt> = Vec::new();
    let n = b.pages.len();
    let ws = &b.workshop;
    let cw = PAGE_W - 2.0 * MARGIN;
    for (i, v) in b.pages.iter().enumerate() {
        let mut p = Page::default();
        let mut imgs: Vec<(usize, usize, Vec<u8>)> = Vec::new();
        // Header: the workshop's logo, the title, number and date.
        if let Some(art) = &ws.logo {
            logo(&mut p, i, art, MARGIN, 30.0, 150.0, 54.0, &mut imgs, &mut vectors);
        } else if !ws.name.trim().is_empty() {
            p.text(Font::Bold, 14.0, MARGIN, 62.0, NAVY, &fit(Font::Bold, 14.0, ws.name.trim(), 220.0));
        }
        p.text_right(Font::Bold, 21.0, PAGE_W - MARGIN, 52.0, NAVY, &fit(Font::Bold, 21.0, &tl!("PROOF SHEET").to_uppercase(), 300.0));
        let number = crate::i18n::fmt(tl!("No. {number}"), &[("number", &or_dash(&b.number))]);
        p.text_right(Font::Regular, 9.5, PAGE_W - MARGIN, 68.0, INK, &fit(Font::Regular, 9.5, &number, 300.0));
        let issued = crate::i18n::fmt(tl!("Issued {date} · Visual {n} / {of}"), &[("date", &b.date), ("n", &(i + 1).to_string()), ("of", &n.to_string())]);
        p.text_right(Font::Regular, 9.5, PAGE_W - MARGIN, 81.0, INK, &fit(Font::Regular, 9.5, &issued, 300.0));
        p.ops.push_str(&format!("q {} RG 1.6 w {MARGIN:.2} {:.2} m {:.2} {:.2} l S Q\n", rgb_ops(NAVY), PAGE_H - 94.0, PAGE_W - MARGIN, PAGE_H - 94.0));
        // Client, product, technique.
        let (bw, gap, by) = ((cw - 16.0) / 3.0, 8.0, 104.0);
        let quantity = crate::i18n::fmt(tl!("Quantity: {n}"), &[("n", &or_dash(&b.quantity))]);
        let reference = crate::i18n::fmt(tl!("Ref. {reference}"), &[("reference", &or_dash(&b.reference))]);
        let file = crate::i18n::fmt(tl!("File: {name}"), &[("name", &v.file_name)]);
        info_box(&mut p, MARGIN, by, bw, 46.0, tl!("Client"), &[or_dash(&b.client), reference]);
        info_box(&mut p, MARGIN + bw + gap, by, bw, 46.0, tl!("Product"), &[or_dash(&b.product), quantity]);
        info_box(&mut p, MARGIN + 2.0 * (bw + gap), by, bw, 46.0, tl!("Technique"), &[tl!("DTF Transfer").to_string(), file]);
        // The mockup, the visual's outline and its sizes.
        let (mx, my, mw, mh) = (MARGIN, 164.0, 292.0, 400.0);
        fill_rect(&mut p, mx, my, mw, mh, [0xf1, 0xf1, 0xf3]);
        let k = imgs.len();
        imgs.push(v.mockup.clone());
        let (ox, oy, s) = place_image(&mut p, k, (v.mockup.0, v.mockup.1), mx + 6.0, my + 6.0, mw - 12.0, mh - 12.0);
        let to_page = |q: [f64; 2]| [ox + q[0] * s, oy + q[1] * s];
        if let Some(neck) = v.neck {
            let q = to_page(neck);
            let (top, bottom) = (oy, oy + v.mockup.1 as f64 * s);
            p.ops.push_str(&format!("q {} RG 0.6 w [3 2] 0 d {:.2} {:.2} m {:.2} {:.2} l S Q\n", rgb_ops(MAGENTA), q[0], PAGE_H - top, q[0], PAGE_H - bottom));
            p.ops.push_str(&format!("q 1 g {} RG 1 w {:.2} {:.2} 5.2 5.2 re B Q\n", rgb_ops(MAGENTA), q[0] - 2.6, PAGE_H - q[1] - 2.6));
        }
        if v.outline.len() >= 3 && s > 0.0 {
            let pts: Vec<[f64; 2]> = v.outline.iter().map(|q| to_page(*q)).collect();
            let mut path = format!("q {} RG 1 w ", rgb_ops(MAGENTA));
            for (j, q) in pts.iter().enumerate() {
                path.push_str(&format!("{:.2} {:.2} {} ", q[0], PAGE_H - q[1], if j == 0 { "m" } else { "l" }));
            }
            path.push_str("h S Q\n");
            p.ops.push_str(&path);
            let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q[0]), a.1.max(q[0])));
            let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q[1]), a.1.max(q[1])));
            let cm = |v: f64| format!("{} cm", crate::color_sheet::decimal(v, 1));
            dimension(&mut p, [x0, y0 - 6.0], [x1, y0 - 6.0], &cm(v.width_cm), false);
            dimension(&mut p, [x1 + 6.0, y0], [x1 + 6.0, y1], &cm(v.height_cm), true);
        }
        // The visual alone, then its details.
        let (rx, rw) = (MARGIN + mw + 16.0, cw - mw - 16.0);
        p.text(
            Font::Bold,
            10.0,
            rx,
            my + 9.0,
            INK,
            &fit(Font::Bold, 10.0, if matches!(v.logo, Art::Vector { .. }) { tl!("Visual (vector)") } else { tl!("Visual") }, rw),
        );
        checker(&mut p, rx, my + 16.0, rw, 118.0);
        frame(&mut p, rx, my + 16.0, rw, 118.0, 0.80);
        logo(&mut p, i, &v.logo, rx + 8.0, my + 24.0, rw - 16.0, 102.0, &mut imgs, &mut vectors);
        let mut y = my + 150.0;
        let mut rows: Vec<(&str, String)> = vec![
            (tl!("Size"), format!("{} × {} cm", crate::color_sheet::decimal(v.width_cm, 1), crate::color_sheet::decimal(v.height_cm, 1))),
            (tl!("Placement"), or_dash(&v.placement)),
        ];
        if let Some(pos) = &v.position {
            rows.push((tl!("Position"), pos.clone()));
        }
        rows.push((tl!("Resolution"), v.resolution.clone()));
        let lw = 62.0;
        for (label, value) in rows {
            let lines = wrap(Font::Regular, 8.5, &value, rw - lw);
            p.text(Font::Regular, 8.0, rx, y, DIM, &fit(Font::Regular, 8.0, label, lw - 4.0));
            for (j, l) in lines.iter().enumerate() {
                p.text(Font::Regular, 8.5, rx + lw, y + 11.0 * j as f64, INK, l);
            }
            y += 11.0 * lines.len().max(1) as f64 + 4.0;
            p.line(rx, rx + rw, y - 8.0, 0.4, 0.88);
        }
        y += 8.0;
        p.text(Font::Bold, 10.0, rx, y, INK, tl!("Colors"));
        y += 8.0;
        for c in v.colors.iter().take(MAX_COLORS) {
            p.patch(rx, y, 13.0, 13.0, c.rgb);
            let text = format!("{}  {} {} {} {}", hex(c.rgb), tl!("RGB"), c.rgb[0], c.rgb[1], c.rgb[2]);
            p.text(Font::Regular, 8.5, rx + 19.0, y + 9.5, INK, &fit(Font::Regular, 8.5, &text, rw - 19.0));
            y += 17.0;
            if let Some(sw) = &c.swatch {
                p.text(
                    Font::Regular,
                    8.0,
                    rx + 19.0,
                    y - 3.5,
                    DIM,
                    &fit(Font::Regular, 8.0, &crate::i18n::fmt(tl!("Nearest: {swatch}"), &[("swatch", sw)]), rw - 19.0),
                );
                y += 8.0;
            }
        }
        // The workshop's note, the signatures, the footer.
        let mut y = (my + mh).max(y) + 18.0;
        for l in wrap(Font::Regular, 8.5, ws.note.trim(), cw).iter().take(6) {
            p.text(Font::Regular, 8.5, MARGIN, y, INK, l);
            y += 11.0;
        }
        // The signatures at the foot of the page, below the note.
        let sh = 72.0;
        let y = (y + 6.0).max(PAGE_H - MARGIN - 34.0 - sh).min(PAGE_H - MARGIN - 20.0 - sh);
        let sw = (cw - 10.0) / 2.0;
        for (j, label) in [tl!("Workshop"), tl!("Client: approved for printing")].iter().enumerate() {
            let x = MARGIN + j as f64 * (sw + 10.0);
            frame(&mut p, x, y, sw, sh, 0.70);
            p.text(Font::Bold, 7.0, x + 7.0, y + 11.0, DIM, &fit(Font::Bold, 7.0, &label.to_uppercase(), sw - 14.0));
            p.text(Font::Regular, 8.0, x + 7.0, y + 23.0, DIM, &fit(Font::Regular, 8.0, tl!("Name, date, signature"), sw - 14.0));
        }
        footer(&mut p, ws, i + 1, n);
        pages.push(p);
        images.push(imgs);
    }
    let base = write(&pages, &images);
    if vectors.is_empty() {
        return Ok(base);
    }
    let stamps: Vec<photocraft_io::pdf_stamp::Stamp> = vectors
        .into_iter()
        .filter_map(|v| match v.art {
            Art::Vector { bytes, page } => {
                let [x, y, w, h] = v.rect;
                Some(photocraft_io::pdf_stamp::Stamp { page: v.page, source: bytes, source_page: page, rect: [x, PAGE_H - y - h, w, h] })
            }
            Art::Image(..) => None,
        })
        .collect();
    photocraft_io::pdf_stamp::stamp_pages(&base, &stamps).map_err(|e| e.to_string())
}

fn write(pages: &[Page], images: &[Vec<(usize, usize, Vec<u8>)>]) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    // 1 catalog, 2 pages, 3–5 fonts, then per page: its images and their masks, the page, its
    // contents.
    let mut ids = Vec::new();
    let mut next = 6;
    for imgs in images {
        let first = next;
        next += 2 * imgs.len();
        ids.push((first, next));
        next += 2;
    }
    let kids: Vec<String> = ids.iter().map(|(_, page)| format!("{page} 0 R")).collect();
    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(&mut out, format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).as_bytes());
    for base in ["Helvetica", "Helvetica-Bold", "Courier"] {
        obj(&mut out, format!("<< /Type /Font /Subtype /Type1 /BaseFont /{base} /Encoding /WinAnsiEncoding >>").as_bytes());
    }
    for ((page, imgs), (first, page_id)) in pages.iter().zip(images).zip(&ids) {
        for (k, (w, h, px)) in imgs.iter().enumerate() {
            let (w, h) = ((*w).max(1), (*h).max(1));
            let mut rgb = Vec::with_capacity(w * h * 3);
            let mut alpha = Vec::with_capacity(w * h);
            for q in px.chunks_exact(4).take(w * h) {
                rgb.extend_from_slice(&q[..3]);
                alpha.push(q[3]);
            }
            rgb.resize(w * h * 3, 255);
            alpha.resize(w * h, 0);
            let mask = first + 2 * k + 1;
            obj(
                &mut out,
                &stream(&format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {mask} 0 R"), &rgb),
            );
            obj(&mut out, &stream(&format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8"), &alpha));
        }
        let xobjects: String = (0..imgs.len()).map(|k| format!("/Im{k} {} 0 R ", first + 2 * k)).collect();
        obj(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.2} {PAGE_H:.2}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R >> /XObject << {xobjects}>> >> /Contents {} 0 R >>",
                page_id + 1
            )
            .as_bytes(),
        );
        let content = format!("q 1 g 0 0 {PAGE_W:.2} {PAGE_H:.2} re f Q\n{}", page.ops);
        obj(&mut out, &stream("", content.as_bytes()));
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1).as_bytes());
    out
}
