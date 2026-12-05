// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! A page of a PDF (or of an Illustrator file saved with PDF content) placed, as it is, in a
//! rectangle of another PDF's page: its content becomes a form XObject with its own resources,
//! so the drawing stays vector, untouched (DTF Craft's proof sheet: the vector logo).
//!
//! The source's objects are copied under new numbers; what the page does not reach (its
//! catalog, the other pages, Illustrator's private data) is pruned before saving.

use crate::IoError;

/// One page placed in another PDF.
#[derive(Clone, Debug)]
pub struct Stamp {
    /// The page it goes on (0-based).
    pub page: usize,
    /// The source file's bytes.
    pub source: std::sync::Arc<Vec<u8>>,
    /// The source page (1-based).
    pub source_page: usize,
    /// The box it is fitted in, centred, proportions kept: x, y (bottom left), width, height in
    /// points.
    pub rect: [f64; 4],
}

/// Most stamps in one call.
pub const MAX_STAMPS: usize = 64;

/// `base` with every stamp drawn over its page.
#[cfg(not(target_arch = "wasm32"))]
pub fn stamp_pages(base: &[u8], stamps: &[Stamp]) -> Result<Vec<u8>, IoError> {
    if stamps.is_empty() {
        return Ok(base.to_vec());
    }
    if stamps.len() > MAX_STAMPS {
        return Err(IoError::Unsupported(format!("at most {MAX_STAMPS} pages placed at once")));
    }
    // A hostile source must give an error, not take the app down.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| native::stamp(base, stamps)))
        .unwrap_or_else(|_| Err(IoError::Unsupported("this PDF could not be read".into())))
}

/// PDF pages are not placed in the web build.
#[cfg(target_arch = "wasm32")]
pub fn stamp_pages(_base: &[u8], _stamps: &[Stamp]) -> Result<Vec<u8>, IoError> {
    Err(IoError::Unsupported("placing a PDF page needs the desktop build".into()))
}

/// The page's box (CropBox, else MediaBox), in points: x0, y0, x1, y1.
#[cfg(not(target_arch = "wasm32"))]
pub fn page_box(bytes: &[u8], page: usize) -> Result<[f64; 4], IoError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let doc = lopdf::Document::load_mem(bytes).map_err(native::err)?;
        let id = *doc.get_pages().get(&(page as u32)).ok_or_else(|| IoError::Unsupported(format!("the PDF has no page {page}")))?;
        native::page_box(&doc, id)
    }))
    .unwrap_or_else(|_| Err(IoError::Unsupported("this PDF could not be read".into())))
}

#[cfg(target_arch = "wasm32")]
pub fn page_box(_bytes: &[u8], _page: usize) -> Result<[f64; 4], IoError> {
    Err(IoError::Unsupported("placing a PDF page needs the desktop build".into()))
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

    use super::Stamp;
    use crate::IoError;

    /// Parent links followed for inherited page attributes.
    const MAX_DEPTH: usize = 32;

    pub(super) fn err(e: lopdf::Error) -> IoError {
        IoError::Unsupported(format!("PDF: {e}"))
    }

    fn num(o: &Object) -> Option<f64> {
        match o {
            Object::Integer(i) => Some(*i as f64),
            Object::Real(r) => Some(f64::from(*r)),
            _ => None,
        }
    }

    /// `key` on the page or the nearest Pages node above it, references followed.
    fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
        let mut id = page;
        for _ in 0..MAX_DEPTH {
            let dict = doc.get_dictionary(id).ok()?;
            if let Ok(v) = dict.get(key) {
                return Some(match v {
                    Object::Reference(r) => doc.get_object(*r).ok()?.clone(),
                    o => o.clone(),
                });
            }
            id = dict.get(b"Parent").and_then(Object::as_reference).ok()?;
        }
        None
    }

    fn rect_of(doc: &Document, o: &Object) -> Option<[f64; 4]> {
        let a = match o {
            Object::Array(a) => a.clone(),
            Object::Reference(r) => doc.get_object(*r).ok()?.as_array().ok()?.clone(),
            _ => return None,
        };
        let v: Vec<f64> = a.iter().filter_map(|o| num(o).or_else(|| o.as_reference().ok().and_then(|r| doc.get_object(r).ok()).and_then(num))).collect();
        let [x0, y0, x1, y1] = <[f64; 4]>::try_from(v).ok()?;
        let r = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
        (r.iter().all(|v| v.is_finite()) && r[2] - r[0] > 0.0 && r[3] - r[1] > 0.0).then_some(r)
    }

    pub(super) fn page_box(doc: &Document, page: ObjectId) -> Result<[f64; 4], IoError> {
        ["CropBox", "MediaBox"]
            .iter()
            .find_map(|k| inherited(doc, page, k.as_bytes()).and_then(|o| rect_of(doc, &o)))
            .ok_or_else(|| IoError::Unsupported("the PDF page has no size".into()))
    }

    pub(super) fn stamp(base: &[u8], stamps: &[Stamp]) -> Result<Vec<u8>, IoError> {
        let mut doc = Document::load_mem(base).map_err(err)?;
        let pages = doc.get_pages();
        for (n, s) in stamps.iter().enumerate() {
            let target = *pages.get(&(s.page as u32 + 1)).ok_or_else(|| IoError::Unsupported(format!("no page {} to place on", s.page + 1)))?;
            let [x, y, w, h] = s.rect;
            if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
                return Err(IoError::Unsupported("the place for the PDF page has no area".into()));
            }
            let mut src = Document::load_mem(&s.source).map_err(err)?;
            src.renumber_objects_with(doc.max_id + 1);
            let sid = *src.get_pages().get(&(s.source_page as u32)).ok_or_else(|| IoError::Unsupported(format!("the PDF has no page {}", s.source_page)))?;
            let bbox = page_box(&src, sid)?;
            let content = src.get_page_content(sid).map_err(err)?;
            let resources = inherited(&src, sid, b"Resources").unwrap_or_else(|| Object::Dictionary(Dictionary::new()));
            doc.max_id = doc.max_id.max(src.max_id);
            doc.objects.extend(std::mem::take(&mut src.objects));
            let mut form = Dictionary::new();
            form.set("Type", Object::Name(b"XObject".to_vec()));
            form.set("Subtype", Object::Name(b"Form".to_vec()));
            form.set("BBox", Object::Array(bbox.iter().map(|v| Object::Real(*v as f32)).collect()));
            form.set("Resources", resources);
            let mut stream = Stream::new(form, content);
            let _ = stream.compress();
            let form_id = doc.add_object(stream);
            // Fitted in the box, centred, proportions kept.
            let (bw, bh) = (bbox[2] - bbox[0], bbox[3] - bbox[1]);
            let k = (w / bw).min(h / bh);
            let (tx, ty) = (x + (w - bw * k) / 2.0 - bbox[0] * k, y + (h - bh * k) / 2.0 - bbox[1] * k);
            let name = format!("DtfStamp{n}");
            let ops = format!("q {k:.6} 0 0 {k:.6} {tx:.4} {ty:.4} cm /{name} Do Q\n");
            add_xobject(&mut doc, target, &name, form_id)?;
            let mut ops_stream = Stream::new(Dictionary::new(), ops.into_bytes());
            let _ = ops_stream.compress();
            let ops_id = doc.add_object(ops_stream);
            append_content(&mut doc, target, ops_id)?;
        }
        doc.prune_objects();
        let mut out = Vec::new();
        doc.save_to(&mut out).map_err(|e| IoError::Unsupported(format!("PDF: {e}")))?;
        Ok(out)
    }

    /// `/name` → `form` in the page's /Resources /XObject, wherever they sit (inline or referenced).
    fn add_xobject(doc: &mut Document, page: ObjectId, name: &str, form: ObjectId) -> Result<(), IoError> {
        let bad = || IoError::Unsupported("the page's resources could not be read".into());
        let res = match doc.get_dictionary(page).map_err(err)?.get(b"Resources") {
            Ok(Object::Reference(r)) => Some(*r),
            Ok(Object::Dictionary(_)) => None,
            _ => {
                doc.get_dictionary_mut(page).map_err(err)?.set("Resources", Object::Dictionary(Dictionary::new()));
                None
            }
        };
        let xobj_ref = {
            let dict = match res {
                Some(r) => doc.get_dictionary(r).map_err(err)?,
                None => doc.get_dictionary(page).map_err(err)?.get(b"Resources").and_then(Object::as_dict).map_err(|_| bad())?,
            };
            match dict.get(b"XObject") {
                Ok(Object::Reference(r)) => Some(*r),
                _ => None,
            }
        };
        let xdict: &mut Dictionary = match xobj_ref {
            Some(r) => doc.get_dictionary_mut(r).map_err(err)?,
            None => {
                let resources: &mut Dictionary = match res {
                    Some(r) => doc.get_dictionary_mut(r).map_err(err)?,
                    None => doc.get_dictionary_mut(page).map_err(err)?.get_mut(b"Resources").and_then(Object::as_dict_mut).map_err(|_| bad())?,
                };
                if !matches!(resources.get(b"XObject"), Ok(Object::Dictionary(_))) {
                    resources.set("XObject", Object::Dictionary(Dictionary::new()));
                }
                resources.get_mut(b"XObject").and_then(Object::as_dict_mut).map_err(|_| bad())?
            }
        };
        xdict.set(name.as_bytes().to_vec(), Object::Reference(form));
        Ok(())
    }

    /// The page's contents with `stream` drawn last.
    fn append_content(doc: &mut Document, page: ObjectId, stream: ObjectId) -> Result<(), IoError> {
        let dict = doc.get_dictionary_mut(page).map_err(err)?;
        let mut list = match dict.get(b"Contents") {
            Ok(Object::Reference(r)) => vec![Object::Reference(*r)],
            Ok(Object::Array(a)) => a.clone(),
            _ => Vec::new(),
        };
        list.push(Object::Reference(stream));
        dict.set("Contents", Object::Array(list));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF of `w` × `h` points whose content is `ops`, with an extra page when
    /// `pages` is 2.
    fn pdf(w: f64, h: f64, ops: &[&str]) -> Vec<u8> {
        let n = ops.len();
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + 2 * i)).collect();
        let mut objs =
            vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), format!("<< /Type /Pages /Kids [{}] /Count {n} /MediaBox [0 0 {w} {h}] >>", kids.join(" "))];
        for (i, c) in ops.iter().enumerate() {
            objs.push(format!("<< /Type /Page /Parent 2 0 R /Contents {} 0 R /Resources << >> >>", 4 + 2 * i));
            objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).bytes());
        out
    }

    /// The source's page lands, vector, in the box: its content is in a form XObject the target
    /// page draws, and the page renders red where the box is.
    #[test]
    fn a_page_is_placed_as_a_vector_form() {
        let base = pdf(400.0, 300.0, &["0 0 1 rg 0 0 10 10 re f"]);
        // A red square filling a 100 × 50 page, then a second page.
        let logo = std::sync::Arc::new(pdf(100.0, 50.0, &["1 0 0 rg 0 0 100 50 re f", "0 1 0 rg 0 0 100 50 re f"]));
        let out = stamp_pages(&base, &[Stamp { page: 0, source: logo.clone(), source_page: 1, rect: [100.0, 100.0, 200.0, 200.0] }]).unwrap();
        let doc = lopdf::Document::load_mem(&out).unwrap();
        assert_eq!(doc.get_pages().len(), 1, "the source's pages are not added");
        let page = *doc.get_pages().get(&1).unwrap();
        let content = String::from_utf8_lossy(&doc.get_page_content(page).unwrap()).into_owned();
        assert!(content.contains("/DtfStamp0 Do"), "{content}");
        // 100 × 50 in a 200 × 200 box: scale 2, centred vertically (y 150).
        assert!(content.contains("q 2.000000 0 0 2.000000 100.0000 150.0000 cm"), "{content}");
        let forms: Vec<String> = doc
            .objects
            .values()
            .filter_map(|o| o.as_stream().ok())
            .filter(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).ok() == Some(b"Form".as_slice()))
            .map(|s| String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())).into_owned())
            .collect();
        assert_eq!(forms.len(), 1);
        assert!(forms[0].contains("1 0 0 rg"), "the drawing copied as it is: {}", forms[0]);
        assert!(!forms[0].contains("0 1 0 rg"), "only the asked page");
        // Rendered: red inside the box, the base's blue square kept.
        let (w, h, px) = crate::pdf_import::render_page_transparent(&out, 1, 72.0).map(|i| (i.width, i.height, i.rgba)).unwrap();
        assert_eq!((w, h), (400, 300));
        let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..((y * w + x) * 4 + 3) as usize];
        // Rows from the top: the 200 × 100 red page spans rows 50–150.
        assert_eq!(at(200, 100), [255, 0, 0]);
        assert_eq!(at(5, 295), [0, 0, 255]);
        assert_eq!(px[((20 * w + 150) * 4 + 3) as usize], 0, "above the fitted page: nothing");
        assert_eq!(page_box(&logo, 2).unwrap(), [0.0, 0.0, 100.0, 50.0]);
    }

    #[test]
    fn bad_input_is_an_error() {
        let base = pdf(400.0, 300.0, &["0 0 1 rg 0 0 10 10 re f"]);
        let logo = std::sync::Arc::new(pdf(100.0, 50.0, &["1 0 0 rg 0 0 100 50 re f"]));
        let s = |page, source_page, rect| Stamp { page, source: logo.clone(), source_page, rect };
        assert!(stamp_pages(&base, &[s(1, 1, [0.0, 0.0, 10.0, 10.0])]).is_err(), "no page 2");
        assert!(stamp_pages(&base, &[s(0, 3, [0.0, 0.0, 10.0, 10.0])]).is_err(), "no source page 3");
        assert!(stamp_pages(&base, &[s(0, 1, [0.0, 0.0, 0.0, 10.0])]).is_err(), "no area");
        assert!(stamp_pages(&base, &[s(0, 1, [f64::NAN, 0.0, 10.0, 10.0])]).is_err());
        let junk = Stamp { page: 0, source: std::sync::Arc::new(b"%PDF-1.4 junk".to_vec()), source_page: 1, rect: [0.0, 0.0, 10.0, 10.0] };
        assert!(stamp_pages(&base, &[junk]).is_err());
        assert!(stamp_pages(b"not a pdf", &[s(0, 1, [0.0, 0.0, 10.0, 10.0])]).is_err());
        assert_eq!(stamp_pages(&base, &[]).unwrap(), base);
        assert!(page_box(b"nope", 1).is_err());
    }
}
