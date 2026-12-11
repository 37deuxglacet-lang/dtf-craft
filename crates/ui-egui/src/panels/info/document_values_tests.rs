// Added for DTF Craft (2026) by Stéphane Glacet, MIT OR Apache-2.0. See MODIFICATIONS.md.
//! The Info panel's Document Values: in a CMYK document the pointer and the Color Samplers read
//! the document's own C, M, Y and K values (a pure cyan patch reads 100/0/0/0, not the 73/15/0/0
//! its clipped sRGB converts to). Off, the readouts are converted from the screen RGB.

use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_geom::Rect;
use serde_json::json;

use super::info_panel;
use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

const INKS: [[f32; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A 40 × 10 untagged CMYK 8-bit chart: pure C, M, Y and K bands, 10 px wide each.
fn chart() -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 10, "mode": "cmyk", "depth": 8, "background": "white"})).unwrap();
    app.session
        .edit("chart", |doc, _| {
            let surf = doc.layers[0].surface_mut().unwrap();
            let alpha = surf.format().alpha;
            for (i, ink) in INKS.iter().enumerate() {
                let mut px = ink.to_vec();
                if alpha {
                    px.push(1.0);
                }
                let x = i as i32 * 10;
                surf.fill_rect(Rect::new(x, 0, x + 10, 10), &px);
            }
            Ok(())
        })
        .unwrap();
    app
}

#[test]
fn samplers_and_pointer_read_the_document_inks() {
    let mut app = chart();
    for i in 0..4 {
        app.run("view.colorSamplers.add", json!({"x": i * 10 + 5, "y": 5})).unwrap();
    }
    app.hover_doc = Some([5.5, 5.5]);
    let mut h = Harness::builder().with_size(vec2(340.0, 500.0)).build_ui_state(|ui, app: &mut PhotocraftApp| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Pro);
    h.run_steps(3);
    assert!(h.query_by_label("Document Values").is_some(), "the option shows for a CMYK document");
    for want in ["C:100% M:0% Y:0% K:0%", "C:0% M:100% Y:0% K:0%", "C:0% M:0% Y:100% K:0%", "C:0% M:0% Y:0% K:100%"] {
        assert_eq!(h.query_all_by_label_contains(want).count(), 1, "{want}");
    }
    // The pointer over the cyan band: C 100 %, the other three 0 %.
    assert_eq!(h.query_all_by_label("100%").count(), 1, "pointer C");
    assert_eq!(h.query_all_by_label("0%").count(), 3, "pointer M, Y, K");
    // Off: converted from the screen RGB, so the out-of-gamut cyan no longer reads 100/0/0/0.
    h.state_mut().ui.info_document_values = false;
    h.run_steps(3);
    assert_eq!(h.query_all_by_label_contains("C:100% M:0% Y:0% K:0%").count(), 0);
    assert_eq!(h.query_all_by_label("100%").count(), 0);
}

#[test]
fn no_option_outside_cmyk() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(340.0, 400.0)).build_ui_state(|ui, app: &mut PhotocraftApp| info_panel(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::ThemeKind::Pro);
    h.run_steps(3);
    assert!(h.query_by_label("Document Values").is_none());
}

/// The Eyedropper keeps the inks it read: the foreground (and with ⌥ the background) remembers
/// them, so the Color Picker shows 100/0/0/0 and fills use those inks.
#[test]
fn the_eyedropper_keeps_the_inks_for_the_color_picker() {
    let mut app = chart();
    app.ui.tool = Tool::Eyedropper;
    for size in [1, 3] {
        app.ui.tool_options.eyedropper_size = size;
        let click = |app: &mut PhotocraftApp, x: f64, mods: egui::Modifiers| {
            tool_event(app, ToolEvent::Down { x, y: 5.5, pressure: 1.0 }, mods);
            tool_event(app, ToolEvent::Up { x, y: 5.5 }, mods);
        };
        click(&mut app, 5.5, egui::Modifiers::NONE);
        click(&mut app, 15.5, egui::Modifiers::ALT);
        let [r, g, b, _] = app.session.tools.foreground;
        assert_eq!(app.session.tools.picked_cmyk([r, g, b]), Some(INKS[0]), "size {size}: foreground");
        let [r, g, b, _] = app.session.tools.background;
        assert_eq!(app.session.tools.picked_cmyk([r, g, b]), Some(INKS[1]), "size {size}: background");
        let id = crate::dialogs::color_picker_ui::open(&mut app, "foreground");
        let fields = app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields.clone();
        assert_eq!(crate::dialogs::color_picker_ui::current(&fields).cmyk, INKS[0], "size {size}: the picker shows the inks");
        // The picker's own eyedropper keeps them too.
        crate::dialogs::color_picker_ui::sample_at(&mut app, 35.5, 5.5);
        let fields = app.ui.dialogs.iter().find(|d| d.id == id).unwrap().fields.clone();
        assert_eq!(crate::dialogs::color_picker_ui::current(&fields).cmyk, INKS[3], "size {size}: the picker's eyedropper");
        app.ui.dialogs.clear();
    }
}
