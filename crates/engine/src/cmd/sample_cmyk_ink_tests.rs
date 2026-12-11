// Added for DTF Craft (2026) by Stéphane Glacet, MIT OR Apache-2.0. See MODIFICATIONS.md.
//! The Eyedropper, the Info panel and the Color Samplers read a CMYK document's own inks: pure
//! C, M, Y and K patches read exactly 100/0/0/0, 0/100/0/0, 0/0/100/0 and 0/0/0/100, instead of
//! an RGB reading clipped to sRGB and converted back through the CMYK profile (100 % cyan read
//! 73/15/0/0 that way).

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::sample_cmds::{SampleLayers, sample_at};
use crate::sampler_cmds::ink_percent;
use crate::{EngineError, Session};

/// The pure inks of the test chart, left to right, each a 10 px wide band.
const INKS: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A 40 × 10 CMYK chart of `depth` bits, its background holding the four [`INKS`] bands, no
/// profile embedded.
fn chart(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 40, "height": 10, "mode": "cmyk", "depth": depth, "background": "white"})).unwrap();
    s.edit("chart", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let fmt = surf.format();
        for (i, ink) in INKS.iter().enumerate() {
            let mut px = ink.to_vec();
            if fmt.alpha {
                px.push(1.0);
            }
            let x = i as i32 * 10;
            surf.fill_rect(Rect::new(x, 0, x + 10, 10), &px);
        }
        Ok(())
    })
    .unwrap();
    s
}

/// The centre of band `i`.
fn band(i: usize) -> (f64, f64) {
    (i as f64 * 10.0 + 5.5, 5.5)
}

#[test]
fn pure_inks_read_exactly_at_every_sample_size_and_depth() {
    for depth in [8, 16] {
        let s = chart(depth);
        let d = s.active().unwrap();
        for (i, ink) in INKS.iter().enumerate() {
            let (x, y) = band(i);
            for size in [1, 3, 5] {
                let sample = sample_at(&d.doc, d.active_layer, x, y, size, None, SampleLayers::All);
                assert_eq!(sample.cmyk, Some(*ink), "{depth} bit, band {i}, size {size}");
                assert_eq!(ink_percent(sample.cmyk.unwrap()), ink.map(|v| (v * 100.0) as i32));
                assert_eq!(sample.rgba[3], 1.0);
            }
        }
    }
}

#[test]
fn sample_color_returns_the_inks_on_request() {
    let mut s = chart(8);
    for (i, ink) in INKS.iter().enumerate() {
        let (x, y) = band(i);
        let v = s.execute("document.sampleColor", json!({"x": x, "y": y, "withCmyk": true})).unwrap();
        let cmyk: Vec<f32> = serde_json::from_value(v["cmyk"].clone()).unwrap();
        assert_eq!(cmyk, ink.to_vec(), "band {i}");
        // The RGB stays the screen colour, and is what the plain call returns.
        let rgba: Vec<f32> = serde_json::from_value(v["rgba"].clone()).unwrap();
        let plain: Vec<f32> = serde_json::from_value(s.execute("document.sampleColor", json!({"x": x, "y": y})).unwrap()).unwrap();
        assert_eq!(rgba, plain);
    }
    // 100 % cyan is outside sRGB: converting its RGB back to CMYK does not give 100/0/0/0, which
    // is why the inks are read from the channels.
    let rgb: Vec<f32> = serde_json::from_value(s.execute("document.sampleColor", json!({"x": 5.5, "y": 5.5})).unwrap()).unwrap();
    assert_ne!(crate::sampler_cmds::device_cmyk(rgb[0], rgb[1], rgb[2]), [100, 0, 0, 0]);
    // Off the canvas and in other modes there are no inks.
    let v = s.execute("document.sampleColor", json!({"x": -5, "y": 5, "withCmyk": true})).unwrap();
    assert_eq!(v["cmyk"], Value::Null);
    let mut rgb_doc = Session::new();
    rgb_doc.execute("file.new", json!({"width": 4, "height": 4, "background": "white"})).unwrap();
    let v = rgb_doc.execute("document.sampleColor", json!({"x": 1, "y": 1, "withCmyk": true})).unwrap();
    assert_eq!(v["rgba"], json!([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(v["cmyk"], Value::Null);
    for bad in [json!({"x": 1, "y": 1, "withCmyk": 1}), json!({"x": 1, "y": 1, "withCmyk": "yes"})] {
        assert!(matches!(s.execute("document.sampleColor", bad.clone()), Err(EngineError::BadParams { .. })), "{bad}");
    }
}

#[test]
fn color_samplers_read_the_document_values() {
    let mut s = chart(8);
    for i in 0..INKS.len() {
        let (x, y) = band(i);
        s.execute("view.colorSamplers.add", json!({"x": x, "y": y})).unwrap();
    }
    let read = |s: &mut Session, p: Value| -> Vec<Value> {
        let l = s.execute("view.colorSamplers.list", p).unwrap();
        l["samplers"].as_array().unwrap().iter().map(|p| p["cmyk"].clone()).collect()
    };
    let want = vec![json!([100, 0, 0, 0]), json!([0, 100, 0, 0]), json!([0, 0, 100, 0]), json!([0, 0, 0, 100])];
    assert_eq!(read(&mut s, json!({})), want);
    assert_eq!(read(&mut s, json!({"size": 3})), want);
    // Document Values off: the colour-managed conversion of the screen RGB, as before.
    let converted = read(&mut s, json!({"documentValues": false}));
    assert_ne!(converted[0], want[0], "cyan converted back from its clipped RGB");
    assert!(matches!(s.execute("view.colorSamplers.list", json!({"documentValues": "no"})), Err(EngineError::BadParams { .. })));
}
