// DTF Craft — Copyright (c) 2026 Stéphane Glacet. Licensed under MIT OR Apache-2.0.
//! DTF › External Resources: web pages and files opened from the bottom of the DTF menu.
//!
//! * Two are provided with DTF Craft ([`BUILTINS`]): Stéphane Glacet's control target generator
//!   and Aetherium's Color Scheme Designer. They can be hidden, not deleted.
//! * The user adds their own in DTF › Manage Resources…: a name and an address, a web link
//!   (`https://…`, `www.…`) or a file or folder on this computer. They can be edited, moved up or
//!   down, deleted, and exported to a `.json` file or imported from one (the same list on every
//!   computer of a workshop).
//!
//! A click opens the link in the browser, or the file or folder with the system
//! (`Services::open_url`). The list is kept in the preferences ([`PREF`]), so it stays through
//! updates.
//!
//! Control channel: `ui.menu.invoke {"id":"dtf.resources","params":{"ui":{…}}}` with `add`
//! (`name`, `address`), `edit` (`index`, `name`, `address`), `remove` (index), `move` (`index`,
//! `by`: -1 or 1), `hide` (`id`, `hidden`), `import` (a path), `export` (a path), `close`.

use egui::RichText;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::file_dialog::{FileDialogAnswer, FileDialogRequest};
use crate::menus::MenuItem;
use crate::theme::Tokens;
use crate::widgets;

/// DTF › Manage Resources….
pub const MANAGE: &str = "dtf.resources";
pub const MANAGE_LABEL: &str = "Manage Resources…";
/// The heading above the resources in the DTF menu.
pub const HEADING_LABEL: &str = "External Resources";
/// A resource's menu id: this, then a provided one's id or the user's one's index.
pub const ITEM: &str = "dtf.resource.";
/// The preference holding the user's resources and the hidden provided ones.
pub const PREF: &str = "dtfCraft.resources";
/// The most resources a user adds.
pub const MAX_ITEMS: usize = 50;
const MAX_NAME: usize = 80;
const MAX_ADDRESS: usize = 2000;
/// An exported list's marker.
const FILE_KEY: &str = "dtfCraftResources";

/// The provided resources: id, name (English key, translated), address.
pub const BUILTINS: [(&str, &str, &str); 2] = [
    ("controlTarget", "Control Target Generator", "https://www.stephane-glacet.com/exemples/Generateur_Mire_Controle_1-41.html"),
    ("colorScheme", "Color Scheme Designer", "https://www.aetherium.fr/colorschemedesigner/"),
];

/// One of the user's resources.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Resource {
    pub name: String,
    pub address: String,
}

/// What the preferences keep.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The provided resources hidden from the menu (their ids).
    pub hidden: Vec<String>,
    pub items: Vec<Resource>,
}

/// The Manage Resources window: the fields of the resource being added or edited.
#[derive(Clone, Debug, Default)]
pub struct Manager {
    name: String,
    address: String,
    /// The user's resource being edited (none: a new one).
    editing: Option<usize>,
    message: String,
}

pub fn saved(app: &PhotocraftApp) -> Saved {
    app.session.prefs().dialogs.get(PREF).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

fn save(app: &mut PhotocraftApp, s: &Saved) {
    let v = serde_json::to_value(s).unwrap_or(Value::Null);
    app.session.prefs.edit(|p| p.dialogs.insert(PREF.into(), v));
}

/// Whether `address` is a web link (else a file or folder).
pub fn is_web(address: &str) -> bool {
    let a = address.trim().to_ascii_lowercase();
    a.starts_with("https://") || a.starts_with("http://") || a.starts_with("www.")
}

/// The URI scheme `address` starts with (`mailto`, `ftp`…), lowercase; a Windows drive letter
/// (`C:`) is not one.
fn scheme(address: &str) -> Option<String> {
    let (head, _) = address.split_once(':')?;
    let ok = head.len() >= 2
        && head.starts_with(|c: char| c.is_ascii_alphabetic())
        && head.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    ok.then(|| head.to_ascii_lowercase())
}

/// `name` and `address` checked and trimmed: a name, a web link or a path, within bounds. Only
/// http(s) links: no other scheme reaches the system's opener.
pub fn checked(name: &str, address: &str) -> Result<Resource, String> {
    let (name, address) = (name.trim(), address.trim());
    if name.is_empty() {
        return Err(tl!("Give the resource a name").to_string());
    }
    if address.is_empty() {
        return Err(tl!("Give a web address, or a file or folder on this computer").to_string());
    }
    if name.chars().count() > MAX_NAME || address.chars().count() > MAX_ADDRESS {
        return Err(tl!("The name or the address is too long").to_string());
    }
    if !is_web(address) && scheme(address).is_some_and(|s| s != "file") {
        return Err(tl!("Only web links (https://…) and files or folders on this computer").to_string());
    }
    if name.chars().any(char::is_control) || address.chars().any(char::is_control) {
        return Err(tl!("The name or the address has a line break").to_string());
    }
    Ok(Resource { name: name.to_string(), address: address.to_string() })
}

/// The menu's resources: id, name, address; the provided ones not hidden, then the user's.
pub fn entries(app: &PhotocraftApp) -> Vec<(String, String, String)> {
    let s = saved(app);
    let builtins =
        BUILTINS.iter().filter(|(id, ..)| !s.hidden.iter().any(|h| h == id)).map(|(id, name, url)| (format!("{ITEM}{id}"), name.to_string(), url.to_string()));
    let mine = s.items.iter().enumerate().map(|(i, r)| (format!("{ITEM}{i}"), r.name.clone(), r.address.clone()));
    builtins.chain(mine).collect()
}

fn item(id: &str, label: &str, enabled: bool) -> MenuItem {
    MenuItem { id: id.into(), label: label.into(), path: vec!["DTF".into()], shortcut: None, enabled, checked: None, color: None }
}

/// At the end of the DTF menu, after a separator: the heading, the resources, a separator and
/// Manage Resources….
pub fn insert_menu_items(app: &PhotocraftApp, items: &mut Vec<MenuItem>) {
    let Some(last) = items.iter().rposition(|i| i.path.first().map(String::as_str) == Some("DTF")) else { return };
    let mut add = vec![item("---", "---", false)];
    let entries = entries(app);
    if !entries.is_empty() {
        add.push(item("dtf.resources.heading", HEADING_LABEL, false));
        add.extend(entries.iter().map(|(id, name, _)| item(id, name, true)));
        add.push(item("---", "---", false));
    }
    add.push(item(MANAGE, MANAGE_LABEL, true));
    for (k, it) in add.into_iter().enumerate() {
        items.insert(last + 1 + k, it);
    }
}

/// Whether `id` is one of this module's commands.
pub fn handles(id: &str) -> bool {
    id == MANAGE || id.starts_with(ITEM)
}

/// Opens `address`: a web link in the browser, a file or folder with the system.
pub fn open_address(app: &mut PhotocraftApp, ctx: &egui::Context, name: &str, address: &str) -> Result<Value, String> {
    let address = address.trim();
    let target = if address.to_ascii_lowercase().starts_with("www.") { format!("https://{address}") } else { address.to_string() };
    let opened = match app.services.open_url.as_ref() {
        Some(f) => f(&target),
        None => Err(String::new()),
    };
    match opened {
        Ok(()) => {}
        Err(_) if is_web(&target) => ctx.open_url(egui::OpenUrl::new_tab(&target)),
        Err(e) => {
            let msg = crate::i18n::fmt(tl!("{name} can't be opened: {error}"), &[("name", name), ("error", &e)]);
            app.ui.status = msg.clone();
            return Err(msg);
        }
    }
    app.ui.status = crate::i18n::fmt(tl!("Opened: {name}"), &[("name", name)]);
    Ok(json!({"opened": target}))
}

/// The menu commands: `Some` for this module's ids.
pub fn menu(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id == MANAGE {
        if app.resources.is_none() {
            app.resources = Some(Manager::default());
        }
        return Some(match params.get("ui") {
            Some(ui) => control(app, ui),
            None => Ok(describe(app)),
        });
    }
    let key = id.strip_prefix(ITEM)?;
    let found = entries(app).into_iter().find(|(i, ..)| i == id).or_else(|| {
        // A hidden provided one stays reachable by its id (the control channel).
        BUILTINS.iter().find(|(b, ..)| *b == key).map(|(_, n, u)| (id.to_string(), n.to_string(), u.to_string()))
    });
    Some(match found {
        Some((_, name, address)) => {
            let name = crate::i18n::t(&name).to_string();
            open_address(app, ctx, &name, &address)
        }
        None => Err(format!("no resource {key}")),
    })
}

fn describe(app: &PhotocraftApp) -> Value {
    let s = saved(app);
    json!({
        "builtins": BUILTINS.iter().map(|(id, name, url)| json!({"id": id, "name": name, "address": url, "hidden": s.hidden.iter().any(|h| h == id)})).collect::<Vec<_>>(),
        "items": s.items,
        "open": app.resources.is_some(),
        "editing": app.resources.as_ref().and_then(|m| m.editing),
        "message": app.resources.as_ref().map(|m| m.message.clone()),
    })
}

// ---------------------------------------------------------------- changing the list

pub fn add(app: &mut PhotocraftApp, name: &str, address: &str) -> Result<(), String> {
    let r = checked(name, address)?;
    let mut s = saved(app);
    if s.items.len() >= MAX_ITEMS {
        return Err(crate::i18n::fmt(tl!("At most {n} resources"), &[("n", &MAX_ITEMS.to_string())]));
    }
    s.items.push(r);
    save(app, &s);
    Ok(())
}

pub fn edit(app: &mut PhotocraftApp, index: usize, name: &str, address: &str) -> Result<(), String> {
    let r = checked(name, address)?;
    let mut s = saved(app);
    let slot = s.items.get_mut(index).ok_or("no such resource")?;
    *slot = r;
    save(app, &s);
    Ok(())
}

pub fn remove(app: &mut PhotocraftApp, index: usize) {
    let mut s = saved(app);
    if index < s.items.len() {
        s.items.remove(index);
        save(app, &s);
    }
}

/// Moves resource `index` one place up (`by` < 0) or down.
pub fn move_by(app: &mut PhotocraftApp, index: usize, by: i64) {
    let mut s = saved(app);
    let to = if by < 0 { index.checked_sub(1) } else { index.checked_add(1) };
    if let Some(to) = to.filter(|to| *to < s.items.len())
        && index < s.items.len()
    {
        s.items.swap(index, to);
        save(app, &s);
    }
}

/// Hides (or shows again) a provided resource.
pub fn hide(app: &mut PhotocraftApp, id: &str, hidden: bool) -> Result<(), String> {
    if !BUILTINS.iter().any(|(b, ..)| *b == id) {
        return Err(format!("no provided resource {id}"));
    }
    let mut s = saved(app);
    s.hidden.retain(|h| h != id);
    if hidden {
        s.hidden.push(id.to_string());
    }
    save(app, &s);
    Ok(())
}

/// The user's list as a file's contents.
pub fn export_json(app: &PhotocraftApp) -> String {
    let s = saved(app);
    serde_json::to_string_pretty(&json!({FILE_KEY: 1, "items": s.items})).unwrap_or_default()
}

/// A list's resources added after the user's own (those already there, same address, skipped);
/// how many were added.
pub fn import_json(app: &mut PhotocraftApp, text: &str) -> Result<usize, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| tl!("This file isn't a DTF Craft resource list").to_string())?;
    let list = v.get("items").and_then(Value::as_array).filter(|_| v.get(FILE_KEY).is_some()).ok_or(tl!("This file isn't a DTF Craft resource list"))?;
    let mut s = saved(app);
    let mut added = 0;
    for r in list.iter().take(MAX_ITEMS * 4) {
        let (Some(name), Some(address)) = (r.get("name").and_then(Value::as_str), r.get("address").and_then(Value::as_str)) else { continue };
        let Ok(r) = checked(name, address) else { continue };
        if s.items.len() >= MAX_ITEMS {
            break;
        }
        if !s.items.iter().any(|x| x.address == r.address) {
            s.items.push(r);
            added += 1;
        }
    }
    save(app, &s);
    Ok(added)
}

fn import_file(app: &mut PhotocraftApp, path: &str) -> Result<usize, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    import_bytes(app, &bytes)
}

fn import_bytes(app: &mut PhotocraftApp, bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() > 4 << 20 {
        return Err(tl!("This file isn't a DTF Craft resource list").to_string());
    }
    import_json(app, &String::from_utf8_lossy(bytes))
}

fn export_file(app: &PhotocraftApp, path: &str) -> Result<(), String> {
    std::fs::write(path, export_json(app)).map_err(|e| format!("{path}: {e}"))
}

fn set_message(app: &mut PhotocraftApp, msg: String) {
    if let Some(m) = app.resources.as_mut() {
        m.message = msg;
    }
}

fn imported_message(n: usize) -> String {
    crate::i18n::fmt(tl!("{n} resources added"), &[("n", &n.to_string())])
}

fn control(app: &mut PhotocraftApp, ui: &Value) -> Result<Value, String> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(a) = ui.get("add") {
        add(app, &s(a, "name"), &s(a, "address"))?;
    }
    if let Some(e) = ui.get("edit") {
        let i = e.get("index").and_then(Value::as_u64).ok_or("edit: give an `index`")? as usize;
        edit(app, i, &s(e, "name"), &s(e, "address"))?;
    }
    if let Some(i) = ui.get("remove").and_then(Value::as_u64) {
        remove(app, i as usize);
    }
    if let Some(m) = ui.get("move") {
        let i = m.get("index").and_then(Value::as_u64).ok_or("move: give an `index`")? as usize;
        move_by(app, i, m.get("by").and_then(Value::as_i64).unwrap_or(1));
    }
    if let Some(h) = ui.get("hide") {
        hide(app, &s(h, "id"), h.get("hidden").and_then(Value::as_bool).unwrap_or(true))?;
    }
    if let Some(p) = ui.get("import").and_then(Value::as_str) {
        let n = import_file(app, p)?;
        set_message(app, imported_message(n));
    }
    if let Some(p) = ui.get("export").and_then(Value::as_str) {
        export_file(app, p)?;
    }
    if ui.get("close").and_then(Value::as_bool) == Some(true) {
        app.resources = None;
    }
    Ok(describe(app))
}

// ---------------------------------------------------------------- the window

#[derive(Default)]
struct Actions {
    hide: Option<(&'static str, bool)>,
    up: Option<usize>,
    down: Option<usize>,
    edit: Option<usize>,
    remove: Option<usize>,
    open: Option<(String, String)>,
    submit: bool,
    cancel_edit: bool,
    browse_file: bool,
    browse_folder: bool,
    import: bool,
    export: bool,
    close: bool,
}

/// A small icon button with its tooltip as accessible name.
fn icon_button(ui: &mut egui::Ui, icon: &str, tip: &str, t: &Tokens) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::vec2(24.0, 22.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, t.field);
    }
    let tint = if resp.hovered() { t.text } else { t.text_dim };
    crate::icons::image(icon, 14.0, tint).paint_at(ui, egui::Rect::from_center_size(r.center(), egui::vec2(14.0, 14.0)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    resp.on_hover_text(tip)
}

/// An address cut to `max` characters, its end kept.
fn short(address: &str, max: usize) -> String {
    let n = address.chars().count();
    if n <= max { address.to_string() } else { format!("…{}", address.chars().skip(n - max + 1).collect::<String>()) }
}

pub fn show(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let _dtf = crate::dtf_i18n::scope();
    let Some(mut m) = app.resources.take() else { return };
    let s = saved(app);
    let t = Tokens::get(ctx);
    let mut act = Actions::default();
    egui::Modal::new(egui::Id::unique("dtf-resources")).show(ctx, |ui| {
        ui.set_width(600.0);
        ui.label(RichText::new(tl!("External Resources")).strong().size(15.0));
        ui.add_space(4.0);
        ui.label(RichText::new(tl!("Web pages, files or folders opened from the bottom of the DTF menu.")).color(t.text_dim));
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            egui::Grid::new("dtf-resources-grid").num_columns(3).striped(true).spacing([10.0, 6.0]).min_col_width(40.0).show(ui, |ui| {
                ui.label(RichText::new(tl!("Name")).size(11.5).color(t.text_faint));
                ui.label(RichText::new(tl!("Address")).size(11.5).color(t.text_faint));
                ui.label("");
                ui.end_row();
                for (id, name, url) in BUILTINS {
                    let hidden = s.hidden.iter().any(|h| h == id);
                    let name = crate::i18n::t(name);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).color(if hidden { t.text_faint } else { t.text }));
                        ui.label(RichText::new(tl!("provided")).size(10.5).color(t.text_faint));
                    });
                    if ui.link(RichText::new(short(url, 44)).size(11.5)).on_hover_text(url).clicked() {
                        act.open = Some((name.to_string(), url.to_string()));
                    }
                    ui.horizontal(|ui| {
                        let (icon, tip) = if hidden { ("eye-off", tl!("Show in the Menu")) } else { ("eye", tl!("Hide from the Menu")) };
                        if icon_button(ui, icon, tip, &t).clicked() {
                            act.hide = Some((id, !hidden));
                        }
                    });
                    ui.end_row();
                }
                let n = s.items.len();
                for (i, r) in s.items.iter().enumerate() {
                    let on = m.editing == Some(i);
                    ui.label(RichText::new(&r.name).color(if on { t.accent } else { t.text }));
                    let icon = if is_web(&r.address) { "external-link" } else { "folder" };
                    ui.horizontal(|ui| {
                        let (at, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        crate::icons::image(icon, 12.0, t.text_faint).paint_at(ui, at);
                        if ui.link(RichText::new(short(&r.address, 42)).size(11.5)).on_hover_text(&r.address).clicked() {
                            act.open = Some((r.name.clone(), r.address.clone()));
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_enabled_ui(i > 0, |ui| {
                            if icon_button(ui, "chevron-up", tl!("Move Up"), &t).clicked() {
                                act.up = Some(i);
                            }
                        });
                        ui.add_enabled_ui(i + 1 < n, |ui| {
                            if icon_button(ui, "chevron-down", tl!("Move Down"), &t).clicked() {
                                act.down = Some(i);
                            }
                        });
                        if icon_button(ui, "pencil", tl!("Edit"), &t).clicked() {
                            act.edit = Some(i);
                        }
                        if icon_button(ui, "trash", tl!("Delete"), &t).clicked() {
                            act.remove = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
            if s.items.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(tl!("No resources of your own yet: add one below.")).size(11.5).color(t.text_faint));
            }
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.label(RichText::new(if m.editing.is_some() { tl!("Edit the Resource") } else { tl!("Add a Resource") }).strong());
        ui.add_space(4.0);
        let label_w = 70.0;
        ui.horizontal(|ui| {
            crate::gang_sheet_ui::fixed_label(ui, RichText::new(tl!("Name")).color(t.text_dim), label_w, 24.0);
            let w = ui.available_width();
            widgets::text_field_ex(ui, egui::Id::unique("dtf-resource-name"), &mut m.name, tl!("Supplier's ink sheet"), w, false, Some(MAX_NAME))
                .accessible_name(tl!("Name"));
        });
        ui.horizontal(|ui| {
            crate::gang_sheet_ui::fixed_label(ui, RichText::new(tl!("Address")).color(t.text_dim), label_w, 24.0);
            let bw = widgets::button_width(ui, &[tl!("File…"), tl!("Folder…")]);
            let w = (ui.available_width() - 2.0 * bw - 16.0).max(120.0);
            widgets::text_field_ex(
                ui,
                egui::Id::unique("dtf-resource-address"),
                &mut m.address,
                tl!("https://… or a file or folder"),
                w,
                false,
                Some(MAX_ADDRESS),
            )
            .accessible_name(tl!("Address"));
            if widgets::secondary_button(ui, tl!("File…"), bw).on_hover_text(tl!("A file on this computer")).clicked() {
                act.browse_file = true;
            }
            if widgets::secondary_button(ui, tl!("Folder…"), bw).on_hover_text(tl!("A folder on this computer")).clicked() {
                act.browse_folder = true;
            }
        });
        if !m.message.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(&m.message).size(11.5).color(t.warning));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if widgets::secondary_button(ui, tl!("Import a List…"), 0.0).on_hover_text(tl!("Adds the resources of a list exported from DTF Craft")).clicked()
            {
                act.import = true;
            }
            if widgets::secondary_button(ui, tl!("Export the List…"), 0.0).on_hover_text(tl!("Your resources in a .json file, for another computer")).clicked()
            {
                act.export = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary_button(ui, tl!("Close"), 90.0).clicked() {
                    act.close = true;
                }
                let submit = if m.editing.is_some() { tl!("Save") } else { tl!("Add") };
                if widgets::secondary_button(ui, submit, 90.0).clicked() {
                    act.submit = true;
                }
                if m.editing.is_some() && widgets::secondary_button(ui, tl!("Cancel"), 90.0).clicked() {
                    act.cancel_edit = true;
                }
            });
        });
    });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        act.close = true;
    }
    apply(app, ctx, m, act);
}

fn apply(app: &mut PhotocraftApp, ctx: &egui::Context, mut m: Manager, act: Actions) {
    if let Some((id, hidden)) = act.hide {
        let _ = hide(app, id, hidden);
    }
    if let Some(i) = act.up {
        move_by(app, i, -1);
        m.editing = m.editing.map(|e| {
            if e == i {
                i - 1
            } else if e + 1 == i {
                i
            } else {
                e
            }
        });
    }
    if let Some(i) = act.down {
        move_by(app, i, 1);
        m.editing = m.editing.map(|e| {
            if e == i {
                i + 1
            } else if e == i + 1 {
                i
            } else {
                e
            }
        });
    }
    if let Some(i) = act.edit
        && let Some(r) = saved(app).items.get(i)
    {
        m.name = r.name.clone();
        m.address = r.address.clone();
        m.editing = Some(i);
        m.message.clear();
    }
    if let Some(i) = act.remove {
        remove(app, i);
        m.editing = match m.editing {
            Some(e) if e == i => None,
            Some(e) if e > i => Some(e - 1),
            e => e,
        };
    }
    if act.cancel_edit {
        m = Manager::default();
    }
    if act.submit {
        let r = match m.editing {
            Some(i) => edit(app, i, &m.name, &m.address),
            None => add(app, &m.name, &m.address),
        };
        match r {
            Ok(()) => m = Manager::default(),
            Err(e) => m.message = e,
        }
    }
    if let Some((name, address)) = act.open
        && let Err(e) = open_address(app, ctx, &name, &address)
    {
        m.message = e;
    }
    let close = act.close;
    app.resources = if close { None } else { Some(m) };
    if close {
        return;
    }
    let initial_dir = crate::file_dialog::last_used_dir(&app.ui.recent_files);
    let r = if act.browse_file {
        Some(app.ask_file(FileDialogRequest::Open { multiple: false, initial_dir, extensions: None }, |app, answer| {
            if let (FileDialogAnswer::Paths(p), Some(m)) = (answer, app.resources.as_mut())
                && let Some(p) = p.into_iter().next()
            {
                m.address = p;
            }
            Ok(Value::Null)
        }))
    } else if act.browse_folder {
        Some(app.ask_folder(|app, path| {
            if let Some(m) = app.resources.as_mut() {
                m.address = path;
            }
            Ok(Value::Null)
        }))
    } else if act.import {
        Some(app.ask_file(FileDialogRequest::Open { multiple: false, initial_dir, extensions: Some(vec!["json".into()]) }, |app, answer| {
            let n = match answer {
                FileDialogAnswer::Paths(p) => match p.first() {
                    Some(p) => import_file(app, p),
                    None => Ok(0),
                },
                FileDialogAnswer::Contents(_, bytes) => import_bytes(app, &bytes),
                _ => Ok(0),
            };
            let msg = match n {
                Ok(n) => imported_message(n),
                Err(e) => e,
            };
            set_message(app, msg);
            Ok(Value::Null)
        }))
    } else if act.export {
        Some(app.pick_save("Ressources DTF Craft.json", |app, path| {
            let r = export_file(app, &path);
            let msg = match &r {
                Ok(()) => crate::i18n::fmt(tl!("List exported: {path}"), &[("path", &path)]),
                Err(e) => e.clone(),
            };
            set_message(app, msg);
            r.map(|_| Value::Null)
        }))
    } else {
        None
    };
    if let Some(Err(e)) = r
        && e != crate::file_dialog::CANCELLED
    {
        set_message(app, e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_with(opened: std::rc::Rc<std::cell::RefCell<Vec<String>>>) -> PhotocraftApp {
        PhotocraftApp::new(
            photocraft_engine::Session::new(),
            crate::Services {
                open_url: Some(Box::new(move |u: &str| {
                    opened.borrow_mut().push(u.to_string());
                    Ok(())
                })),
                ..Default::default()
            },
        )
    }

    fn dtf_ids(app: &PhotocraftApp) -> Vec<String> {
        crate::menus::menu_items(app).into_iter().filter(|i| i.path.first().map(String::as_str) == Some("DTF")).map(|i| i.id).collect()
    }

    /// The two provided resources, then the user's, at the bottom of the DTF menu; a click opens
    /// the address.
    #[test]
    fn the_resources_end_the_dtf_menu_and_open_their_address() {
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let mut app = app_with(opened.clone());
        let ids = dtf_ids(&app);
        let tail: Vec<&str> = ids[ids.len() - 6..].iter().map(String::as_str).collect();
        assert_eq!(tail, ["---", "dtf.resources.heading", "dtf.resource.controlTarget", "dtf.resource.colorScheme", "---", MANAGE]);
        add(&mut app, "Mon nuancier", "www.example.com/nuancier").unwrap();
        add(&mut app, "Dossier clients", "D:\\Clients").unwrap();
        hide(&mut app, "colorScheme", true).unwrap();
        let ids = dtf_ids(&app);
        let tail: Vec<&str> = ids[ids.len() - 6..].iter().map(String::as_str).collect();
        assert_eq!(tail, ["dtf.resources.heading", "dtf.resource.controlTarget", "dtf.resource.0", "dtf.resource.1", "---", MANAGE]);
        let ctx = egui::Context::default();
        for id in ["dtf.resource.controlTarget", "dtf.resource.0", "dtf.resource.1"] {
            crate::menus::invoke(&mut app, &ctx, id, json!({})).unwrap();
        }
        assert_eq!(*opened.borrow(), [BUILTINS[0].2, "https://www.example.com/nuancier", "D:\\Clients"]);
        assert!(crate::menus::invoke(&mut app, &ctx, "dtf.resource.7", json!({})).is_err());
    }

    /// Checked: a name, an http(s) link or a path; no other scheme, no line break.
    #[test]
    fn only_web_links_and_paths_are_kept() {
        assert!(checked("", "https://a.fr").is_err());
        assert!(checked("A", " ").is_err());
        assert!(checked("A", "javascript:alert(1)").is_err());
        assert!(checked("A", "mailto:a@b.fr").is_err());
        assert!(checked("A", "C:\\Clients\\logo.pdf").is_ok(), "a drive letter is not a scheme");
        assert!(checked("A", "/home/a/Clients").is_ok());
        assert!(checked("A", "ftp://a.fr").is_err());
        assert!(checked("A", "smb://server/share").is_err());
        assert!(checked("A\nB", "https://a.fr").is_err());
        assert_eq!(checked("  A ", " https://a.fr ").unwrap(), Resource { name: "A".into(), address: "https://a.fr".into() });
        assert!(checked("A", "file:///home/a.pdf").is_ok());
        assert!(checked(&"x".repeat(MAX_NAME + 1), "https://a.fr").is_err());
    }

    /// Edit, move, delete; the list goes out to a file and comes back without duplicates.
    #[test]
    fn the_list_is_edited_and_shared_by_file() {
        let mut app = app_with(Default::default());
        let ctx = egui::Context::default();
        let ui = |v: Value| json!({"ui": v});
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"add": {"name": "A", "address": "https://a.fr"}}))).unwrap();
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"add": {"name": "B", "address": "https://b.fr"}}))).unwrap();
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"move": {"index": 1, "by": -1}}))).unwrap();
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"edit": {"index": 1, "name": "A2", "address": "https://a2.fr"}}))).unwrap();
        let names: Vec<String> = saved(&app).items.iter().map(|r| r.name.clone()).collect();
        assert_eq!(names, ["B", "A2"]);
        let dir = std::env::temp_dir().join(format!("dtf-resources-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("list.json").to_string_lossy().into_owned();
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"export": file}))).unwrap();
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"remove": 0}))).unwrap();
        assert_eq!(saved(&app).items.len(), 1);
        let v = crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"import": file}))).unwrap();
        assert_eq!(v["message"], "1 resources added", "B back, A2 already there");
        assert_eq!(saved(&app).items.len(), 2);
        assert!(import_json(&mut app, "{\"items\": []}").is_err(), "not a DTF Craft list");
        assert!(import_json(&mut app, "not json").is_err());
        assert!(crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"hide": {"id": "nope"}}))).is_err());
        crate::menus::invoke(&mut app, &ctx, MANAGE, ui(json!({"close": true}))).unwrap();
        assert!(app.resources.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn at_most_max_items() {
        let mut app = app_with(Default::default());
        for i in 0..MAX_ITEMS {
            add(&mut app, &format!("R{i}"), &format!("https://r{i}.fr")).unwrap();
        }
        assert!(add(&mut app, "one more", "https://x.fr").is_err());
    }

    /// Screenshots for review (`DTF_VISUALS=<folder>`): the DTF menu open on its resources, and
    /// Manage Resources… with two of the user's, in French.
    #[test]
    fn capture_resources() {
        let Some(out) = std::env::var_os("DTF_VISUALS").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&out).unwrap();
        let _fr = crate::i18n::language_scope(crate::i18n::Lang::from_pref("fr"));
        for (name, dialog) in [("ressources_menu", false), ("ressources_gerer", true)] {
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_max_steps(64).wgpu().build_eframe(move |cc| {
                crate::PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
                let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
                crate::dtf_panel::dtf_craft_startup(&mut app);
                add(&mut app, "Mon nuancier atelier", "https://www.example.com/nuancier").unwrap();
                add(&mut app, "Dossier fichiers clients", "D:\\Clients\\A traiter").unwrap();
                if dialog {
                    app.resources =
                        Some(Manager { name: "Fiche fournisseur encres".into(), address: "https://".into(), editing: None, message: String::new() });
                }
                app.beta = Default::default();
                app
            });
            h.state_mut().session.prefs.edit(|p| p.interface.language = "fr".into());
            h.run_steps(8);
            if !dialog {
                if let Some(n) = egui_kittest::kittest::Queryable::query_all_by_label(&h, "DTF").next() {
                    n.click();
                }
                h.run_steps(8);
            }
            h.render().unwrap().save(out.join(format!("{name}.png"))).unwrap();
        }
    }
}
