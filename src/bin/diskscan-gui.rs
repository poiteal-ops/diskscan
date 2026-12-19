// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! diskscan-gui: an interactive disk explorer.
//!
//!   diskscan-gui            choose a drive or folder, then explore it
//!   diskscan-gui PATH       start scanning PATH straight away
//!
//! Screens: picker → scanning → explorer (treemap, pie of the biggest items,
//! sortable list). The only thing it does to the disk is read folder listings;
//! the right-click menu shows an item in File Explorer, where you act yourself.

use std::f32::consts::TAU;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Key, Layout, Mesh, Pos2, ProgressBar, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use egui_extras::{Column, TableBuilder};

use diskscan::actions::{self, Reveal};
use diskscan::export;
use diskscan::filetype::{self, Group};
use diskscan::scan::{self, Progress};
use diskscan::tree::{Kind, NO_PARENT, NodeId, ROOT, Tree};
use diskscan::treemap::{self, Tile};
use diskscan::volume::{self, Drive};
use diskscan::{human_bytes, thousands};

fn main() -> eframe::Result {
    let start = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("diskscan")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "diskscan",
        options,
        Box::new(move |cc| {
            // Arrows such as ↑ ↓ are only in the bundled monospace font (Hack):
            // let proportional text fall back to it.
            let mut fonts = egui::FontDefinitions::default();
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.push("Hack".to_owned());
            }
            cc.egui_ctx.set_fonts(fonts);
            Ok(Box::new(App::new(start)))
        }),
    )
}

// ---------------------------------------------------------------- state

/// A scan running on a background thread.
struct ScanJob {
    root: PathBuf,
    progress: Arc<Progress>,
    handle: JoinHandle<Option<Tree>>,
    /// Rescanning this folder of the open tree, instead of a new scan.
    rescan_of: Option<NodeId>,
    /// Bytes we expect to find (the drive's used space), for a progress fraction.
    expected_bytes: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Name,
    Size,
    Files,
}

/// The treemap's tiles and mesh, rebuilt only when the folder, the area or
/// the tree changes.
struct LayoutCache {
    folder: NodeId,
    rect: Rect,
    generation: u64,
    tiles: Vec<Tile>,
    mesh: Arc<Mesh>,
}

/// What the UI asked for this frame. Collected while drawing (when the tree is
/// borrowed) and applied afterwards.
enum Action {
    Open(NodeId),
    Select(NodeId),
    ClearSelection,
    Up,
    Reveal(NodeId),
    CopyPath(NodeId),
    Rescan,
    Export,
    NewScan,
    StartScan(PathBuf),
    CancelScan,
}

struct App {
    drives: Vec<Drive>,
    tree: Option<Tree>,
    /// Bumped whenever the tree changes, to invalidate the layout cache.
    generation: u64,
    scan: Option<ScanJob>,
    /// Scan this path on the first frame (command-line argument).
    start: Option<PathBuf>,
    current: NodeId,
    selected: Option<NodeId>,
    sort: (SortBy, bool), // column, descending
    layout: Option<LayoutCache>,
    /// The item a context menu on the treemap or pie was opened for.
    menu_target: Option<NodeId>,
    /// Scroll the list to the selection on the next frame.
    scroll_list: bool,
    pending_reveal: Option<JoinHandle<io::Result<()>>>,
    /// The status bar's message: the last action's result or error.
    message: Option<String>,
}

impl App {
    fn new(start: Option<PathBuf>) -> Self {
        App {
            drives: volume::list_drives(),
            tree: None,
            generation: 0,
            scan: None,
            start,
            current: ROOT,
            selected: None,
            sort: (SortBy::Size, true),
            layout: None,
            menu_target: None,
            scroll_list: false,
            pending_reveal: None,
            message: None,
        }
    }

    fn start_scan(&mut self, root: PathBuf, rescan_of: Option<NodeId>, ctx: &egui::Context) {
        if self.scan.is_some() {
            return;
        }
        let expected_bytes = match (rescan_of, &self.tree) {
            (Some(at), Some(tree)) => Some(tree.node(at).on_disk + tree.node(at).link_dup),
            _ if volume::is_volume_root(&root) => volume::disk_space(&root).ok().map(|(total, free)| total - free),
            _ => None,
        };
        let progress = Arc::new(Progress::default());
        let (p, r, ctx) = (Arc::clone(&progress), root.clone(), ctx.clone());
        let handle = thread::spawn(move || {
            let tree = scan::scan(&r, &p, scan::default_threads());
            ctx.request_repaint(); // wake the UI to pick up the result
            tree
        });
        self.message = None;
        self.scan = Some(ScanJob { root, progress, handle, rescan_of, expected_bytes });
    }

    /// Take over a finished scan, and the result of a finished "Show in Explorer".
    fn poll_background(&mut self) {
        if self.scan.as_ref().is_some_and(|job| job.handle.is_finished()) {
            let job = self.scan.take().expect("checked above");
            match (job.handle.join(), job.rescan_of) {
                (Ok(Some(sub)), Some(at)) => {
                    if let Some(tree) = &mut self.tree {
                        let took = sub.elapsed;
                        tree.graft(at, sub);
                        if !tree.is_live(self.current) {
                            self.current = at;
                        }
                        if self.selected.is_some_and(|s| !tree.is_live(s)) {
                            self.selected = None;
                        }
                        self.message = Some(format!(
                            "Rescanned {} at {} in {:.1} s",
                            job.root.display(),
                            diskscan::local_clock(),
                            took.as_secs_f64()
                        ));
                    }
                }
                (Ok(Some(tree)), None) => {
                    self.tree = Some(tree);
                    self.current = ROOT;
                    self.selected = None;
                }
                (Ok(None), _) => self.message = Some("Scan cancelled".into()),
                (Err(_), _) => self.message = Some("The scan stopped because of an internal error".into()),
            }
            self.generation += 1;
            self.layout = None;
        }
        if self.pending_reveal.as_ref().is_some_and(|h| h.is_finished()) {
            match self.pending_reveal.take().expect("checked above").join() {
                Ok(Ok(())) => {}
                Ok(Err(err)) => self.message = Some(format!("Could not show it in File Explorer: {err}")),
                Err(_) => self.message = Some("Could not show it in File Explorer".into()),
            }
        }
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        let action = match action {
            Action::StartScan(path) => return self.start_scan(path, None, ctx),
            Action::CancelScan => {
                if let Some(job) = &self.scan {
                    job.progress.cancel();
                }
                return;
            }
            Action::NewScan => {
                if let Some(job) = &self.scan {
                    job.progress.cancel(); // a rescan still running
                }
                self.tree = None;
                self.layout = None;
                self.selected = None;
                self.current = ROOT;
                self.message = None;
                self.drives = volume::list_drives();
                return;
            }
            other => other,
        };
        let Some(tree) = &self.tree else { return };
        match action {
            Action::Open(id) => {
                if tree.node(id).is_dir() {
                    self.current = id;
                    self.scroll_list = true;
                }
            }
            Action::Select(id) => {
                self.selected = Some(id);
                self.scroll_list = true;
            }
            Action::ClearSelection => self.selected = None,
            Action::Up => {
                let parent = tree.node(self.current).parent;
                if parent != NO_PARENT {
                    self.selected = Some(self.current);
                    self.current = parent;
                    self.scroll_list = true;
                }
            }
            Action::Reveal(id) => {
                let how = if tree.node(id).is_dir() { Reveal::OpenFolder } else { Reveal::SelectItem };
                self.pending_reveal = Some(actions::show_in_explorer(tree.path(id), how));
            }
            Action::CopyPath(id) => {
                let path = tree.path(id).display().to_string();
                ctx.copy_text(path.clone());
                self.message = Some(format!("Copied {path}"));
            }
            Action::Rescan => {
                let path = tree.path(self.current);
                self.start_scan(path, Some(self.current), ctx);
            }
            Action::Export => {
                let dialog = rfd::FileDialog::new()
                    .set_title("Export this folder as JSON")
                    .set_file_name("diskscan-audit.json")
                    .add_filter("JSON", &["json"]);
                if let Some(path) = dialog.save_file() {
                    let json = export::audit_json(tree, self.current);
                    self.message = Some(match export::write_json(&path, &json) {
                        Ok(()) => format!("Exported {}", path.display()),
                        Err(err) => format!("Export failed: {err}"),
                    });
                }
            }
            Action::StartScan(_) | Action::CancelScan | Action::NewScan => {}
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(path) = self.start.take() {
            self.start_scan(path, None, &ctx);
        }
        self.poll_background();
        if self.scan.is_some() || self.pending_reveal.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        let mut actions = Vec::new();
        match (&self.tree, &self.scan) {
            (None, Some(job)) => scanning_ui(ui, job, &mut actions),
            (None, None) => picker_ui(ui, &self.drives, self.message.as_deref(), &mut actions),
            (Some(_), _) => self.explorer_ui(ui, &mut actions),
        }
        if self.tree.is_some() && !ctx.egui_wants_keyboard_input() {
            ui.input(|i| {
                if i.key_pressed(Key::Backspace) {
                    actions.push(Action::Up);
                }
                if i.key_pressed(Key::Escape) {
                    actions.push(Action::ClearSelection);
                }
            });
        }
        for action in actions {
            self.apply(action, &ctx);
        }
    }
}

// ---------------------------------------------------------------- picker and scanning screens

fn picker_ui(ui: &mut Ui, drives: &[Drive], message: Option<&str>, actions: &mut Vec<Action>) {
    egui::CentralPanel::default().show(ui, |ui| {
        ui.add_space(12.0);
        ui.heading("What do you want to scan?");
        ui.add_space(12.0);
        egui::Grid::new("drives").num_columns(7).spacing([18.0, 10.0]).striped(true).show(ui, |ui| {
            for title in ["Drive", "Name", "Type", "Used", "Size", "Free", ""] {
                ui.label(RichText::new(title).weak());
            }
            ui.end_row();
            for d in drives {
                ui.label(RichText::new(d.root.display().to_string()).strong());
                ui.label(&d.label);
                ui.label(d.kind.label());
                match d.space {
                    Some((total, free)) => {
                        let used = total - free;
                        let frac = if total > 0 { used as f32 / total as f32 } else { 0.0 };
                        ui.add(
                            ProgressBar::new(frac)
                                .desired_width(180.0)
                                .text(format!("{} used ({:.0}%)", human_bytes(used), frac * 100.0)),
                        );
                        ui.label(human_bytes(total));
                        ui.label(human_bytes(free));
                    }
                    None => {
                        ui.weak("not ready");
                        ui.label("");
                        ui.label("");
                    }
                }
                if ui.add_enabled(d.space.is_some(), Button::new("Scan")).clicked() {
                    actions.push(Action::StartScan(d.root.clone()));
                }
                ui.end_row();
            }
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if ui.button("Choose folder…").clicked()
                && let Some(path) = rfd::FileDialog::new().set_title("Choose a folder to scan").pick_folder()
            {
                actions.push(Action::StartScan(path));
            }
            if ui.button("Refresh drives").clicked() {
                actions.push(Action::NewScan);
            }
        });
        ui.add_space(18.0);
        ui.weak("diskscan only reads folder listings. It never opens, changes or deletes a file.");
        ui.weak("Run it as administrator to include folders that are otherwise denied.");
        if let Some(message) = message {
            ui.add_space(10.0);
            ui.label(message);
        }
    });
}

fn scanning_ui(ui: &mut Ui, job: &ScanJob, actions: &mut Vec<Action>) {
    let p = &job.progress;
    let files = p.files.load(Ordering::Relaxed);
    let folders = p.folders.load(Ordering::Relaxed);
    let bytes = p.bytes.load(Ordering::Relaxed);
    egui::CentralPanel::default().show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.3);
            ui.heading(format!("Scanning {}", job.root.display()));
            ui.add_space(12.0);
            let bar = match job.expected_bytes {
                Some(expected) if expected > 0 => {
                    ProgressBar::new((bytes as f32 / expected as f32).min(0.99)).show_percentage()
                }
                _ => ProgressBar::new(0.0).animate(true),
            };
            ui.add(bar.desired_width(480.0));
            ui.add_space(8.0);
            ui.label(format!("{} files · {} folders · {}", thousands(files), thousands(folders), human_bytes(bytes)));
            ui.add(egui::Label::new(RichText::new(p.current_folder().display().to_string()).weak()).truncate());
            ui.add_space(12.0);
            if ui.button("Cancel").clicked() {
                actions.push(Action::CancelScan);
            }
        });
    });
}

// ---------------------------------------------------------------- explorer screen

impl App {
    fn explorer_ui(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let Some(tree) = self.tree.as_ref() else { return };
        let (current, selected) = (self.current, self.selected);

        egui::Panel::top("nav").show(ui, |ui| nav_bar(ui, tree, current, self.scan.as_ref(), actions));
        egui::Panel::bottom("status").show(ui, |ui| status_bar(ui, tree, selected, self.message.as_deref()));
        egui::Panel::right("side").default_size(400.0).size_range(260.0..=800.0).show(ui, |ui| {
            pie_ui(ui, tree, current, selected, &mut self.menu_target, actions);
            ui.separator();
            let scroll = std::mem::take(&mut self.scroll_list);
            list_ui(ui, tree, current, selected, &mut self.sort, scroll, actions);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let view = TreemapView { tree, current, selected, generation: self.generation };
            treemap_ui(ui, &view, &mut self.layout, &mut self.menu_target, actions);
            legend_ui(ui);
        });
    }
}

fn nav_bar(ui: &mut Ui, tree: &Tree, current: NodeId, scan: Option<&ScanJob>, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let can_go_up = tree.node(current).parent != NO_PARENT;
        if ui.add_enabled(can_go_up, Button::new("↑ Up")).on_hover_text("Backspace").clicked() {
            actions.push(Action::Up);
        }
        ui.separator();
        let chain: Vec<NodeId> = tree.ancestors(current).collect();
        for (i, &id) in chain.iter().rev().enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            if ui.selectable_label(id == current, tree.name(id).as_ref()).clicked() && id != current {
                actions.push(Action::Open(id));
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("New scan").clicked() {
                actions.push(Action::NewScan);
            }
            if ui
                .button("Export JSON…")
                .on_hover_text("Save this folder's totals in v1's --audit JSON format")
                .clicked()
            {
                actions.push(Action::Export);
            }
            match scan {
                Some(job) => {
                    if ui.button("Cancel").clicked() {
                        actions.push(Action::CancelScan);
                    }
                    ui.label(format!("Rescanning… {} files", thousands(job.progress.files.load(Ordering::Relaxed))));
                    ui.spinner();
                }
                None => {
                    if ui
                        .button("Rescan this folder")
                        .on_hover_text("Refresh this folder after changing something in File Explorer")
                        .clicked()
                    {
                        actions.push(Action::Rescan);
                    }
                }
            }
        });
    });
}

fn status_bar(ui: &mut Ui, tree: &Tree, selected: Option<NodeId>, message: Option<&str>) {
    let root = tree.node(ROOT);
    ui.horizontal(|ui| {
        let mut text = format!("{} files · {} on disk", thousands(root.files), human_bytes(root.on_disk));
        if root.link_dup > 0 {
            text += &format!(" · {} more in hard-link copies", human_bytes(root.link_dup));
        }
        text += &format!(" · scanned {} in {:.1} s", tree.scanned_at, tree.elapsed.as_secs_f64());
        ui.label(text);
        if root.unreadable > 0 {
            ui.separator();
            ui.label(RichText::new(format!("{} folders could not be read", thousands(root.unreadable.into()))).color(WARN))
                .on_hover_text("Access was denied. Run diskscan as administrator for complete totals.");
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let right = match (message, selected) {
                (Some(m), _) => m.to_string(),
                (None, Some(id)) => format!("{}  ·  {}", tree.path(id).display(), human_bytes(tree.node(id).on_disk)),
                (None, None) => String::new(),
            };
            ui.add(egui::Label::new(right).truncate());
        });
    });
}

// ---------------------------------------------------------------- colours

const WARN: Color32 = Color32::from_rgb(230, 170, 70);
const SELECTED: Color32 = Color32::from_rgb(255, 220, 60);

/// Pie slices and list swatches: the top 8 items, then "Other".
const PIE: [Color32; 8] = [
    Color32::from_rgb(90, 140, 240),
    Color32::from_rgb(240, 150, 60),
    Color32::from_rgb(70, 185, 130),
    Color32::from_rgb(225, 95, 140),
    Color32::from_rgb(160, 120, 240),
    Color32::from_rgb(230, 200, 80),
    Color32::from_rgb(70, 190, 215),
    Color32::from_rgb(190, 120, 80),
];
const PIE_OTHER: Color32 = Color32::from_rgb(115, 118, 128);
const PIE_SLICES: usize = 8;

fn group_color(g: Group) -> Color32 {
    let [r, gr, b] = g.rgb();
    Color32::from_rgb(r, gr, b)
}

/// Scale a colour's brightness (`f` > 1 lightens, < 1 darkens).
fn shade(c: Color32, f: f32) -> Color32 {
    let s = |v: u8| (f32::from(v) * f).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(s(c.r()), s(c.g()), s(c.b()))
}

// ---------------------------------------------------------------- treemap

struct TreemapView<'a> {
    tree: &'a Tree,
    current: NodeId,
    selected: Option<NodeId>,
    generation: u64,
}

fn to_tm(r: Rect) -> treemap::Rect {
    treemap::Rect::new(r.min.x, r.min.y, r.width(), r.height())
}

fn to_egui(r: treemap::Rect) -> Rect {
    Rect::from_min_size(pos2(r.x, r.y), vec2(r.w, r.h))
}

/// A quad with a colour per corner: the gradient gives each file a raised,
/// cushion-like look, so neighbouring files of one colour stay distinguishable.
fn add_quad(mesh: &mut Mesh, r: Rect, [tl, tr, br, bl]: [Color32; 4]) {
    let i = mesh.vertices.len() as u32;
    mesh.colored_vertex(r.left_top(), tl);
    mesh.colored_vertex(r.right_top(), tr);
    mesh.colored_vertex(r.right_bottom(), br);
    mesh.colored_vertex(r.left_bottom(), bl);
    mesh.add_triangle(i, i + 1, i + 2);
    mesh.add_triangle(i, i + 2, i + 3);
}

fn build_mesh(tree: &Tree, tiles: &[Tile]) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.reserve_vertices(tiles.len() * 4);
    mesh.reserve_triangles(tiles.len() * 2);
    for t in tiles {
        let r = to_egui(t.rect);
        if t.is_dir {
            // Folders: dark frames, a little lighter at each level.
            let c = Color32::from_gray(22 + 7 * t.depth.min(8) as u8);
            add_quad(&mut mesh, r, [c; 4]);
        } else {
            let base = group_color(filetype::group_of(&tree.name(t.node)));
            // A hairline gap between files, where there's room for it.
            let r = if r.width() > 4.0 && r.height() > 4.0 { r.shrink(0.5) } else { r };
            add_quad(&mut mesh, r, [shade(base, 1.3), shade(base, 1.0), shade(base, 0.6), shade(base, 0.9)]);
        }
    }
    mesh
}

fn treemap_ui(
    ui: &mut Ui,
    view: &TreemapView<'_>,
    cache: &mut Option<LayoutCache>,
    menu_target: &mut Option<NodeId>,
    actions: &mut Vec<Action>,
) {
    let tree = view.tree;
    let size = ui.available_size() - vec2(0.0, 28.0); // room for the legend
    let (resp, painter) = ui.allocate_painter(size.max(vec2(50.0, 50.0)), Sense::click());
    let rect = resp.rect;

    let stale = cache.as_ref().is_none_or(|c| c.folder != view.current || c.rect != rect || c.generation != view.generation);
    if stale {
        let tiles = treemap::layout_tree(tree, view.current, to_tm(rect), 2.0, 1.0);
        let mesh = Arc::new(build_mesh(tree, &tiles));
        *cache = Some(LayoutCache { folder: view.current, rect, generation: view.generation, tiles, mesh });
    }
    let Some(cache) = cache.as_ref() else { return };
    painter.add(Shape::Mesh(Arc::clone(&cache.mesh)));

    // Names of the biggest direct children, where they fit.
    let font = FontId::proportional(12.0);
    for t in cache.tiles.iter().filter(|t| t.depth == 1 && t.rect.w > 70.0 && t.rect.h > 22.0) {
        let r = to_egui(t.rect);
        let label = format!("{}  {}", tree.name(t.node), human_bytes(tree.node(t.node).on_disk));
        let clip = painter.with_clip_rect(r.shrink(2.0));
        let at = r.left_top() + vec2(4.0, 3.0);
        clip.text(at + vec2(1.0, 1.0), Align2::LEFT_TOP, &label, font.clone(), Color32::from_black_alpha(200));
        clip.text(at, Align2::LEFT_TOP, &label, font.clone(), Color32::WHITE);
    }

    if tree.node(view.current).on_disk == 0 {
        painter.text(rect.center(), Align2::CENTER_CENTER, "Nothing here takes space on disk", font, Color32::GRAY);
    }

    // Selection: the selected item's tile, or its nearest drawn ancestor.
    if let Some(sel) = view.selected
        && let Some(t) = tree.ancestors(sel).find_map(|a| cache.tiles.iter().find(|t| t.node == a && a != view.current))
    {
        painter.rect_stroke(to_egui(t.rect), 0.0, Stroke::new(2.0, SELECTED), StrokeKind::Inside);
    }

    let hovered = resp
        .hover_pos()
        .and_then(|p| treemap::hit_test(&cache.tiles, p.x, p.y))
        .map(|i| cache.tiles[i]);
    if let Some(t) = hovered {
        painter.rect_stroke(to_egui(t.rect), 0.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        let id = t.node;
        resp.clone().on_hover_ui_at_pointer(|ui| item_tooltip(ui, tree, view.current, id));
        if resp.clicked() {
            actions.push(Action::Select(id));
        }
        if resp.double_clicked()
            && let Some(child) = tree.child_toward(view.current, id)
            && tree.node(child).is_dir()
        {
            actions.push(Action::Open(child));
        }
        if resp.secondary_clicked() {
            *menu_target = Some(id);
            actions.push(Action::Select(id));
        }
    }
    if let Some(target) = *menu_target {
        resp.context_menu(|ui| item_menu(ui, tree, target, actions));
    }
}

fn legend_ui(ui: &mut Ui) {
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for g in Group::ALL {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(r, 2.0, group_color(g));
            ui.label(RichText::new(g.label()).small());
            ui.add_space(6.0);
        }
        ui.label(RichText::new("Dark frames: folders").small().weak())
            .on_hover_text("Double-click a folder to open it. Right-click any item to show it in File Explorer.");
    });
}

// ---------------------------------------------------------------- shared item UI

fn kind_note(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::HardLink => Some("hard-link copy"),
        Kind::Unreadable => Some("could not be read"),
        Kind::Link => Some("link, not followed"),
        Kind::Dir | Kind::File => None,
    }
}

fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 { 0.0 } else { part as f64 * 100.0 / whole as f64 }
}

fn item_tooltip(ui: &mut Ui, tree: &Tree, current: NodeId, id: NodeId) {
    let n = tree.node(id);
    ui.label(RichText::new(tree.path(id).display().to_string()).strong());
    ui.label(format!(
        "{} on disk · {:.1}% of this folder",
        human_bytes(n.on_disk),
        percent(n.on_disk, tree.node(current).on_disk)
    ));
    match n.kind {
        Kind::Dir => {
            ui.label(format!("{} files", thousands(n.files)));
        }
        Kind::File => {
            ui.label(filetype::group_of(&tree.name(id)).label());
        }
        _ => {}
    }
    if n.kind == Kind::HardLink {
        ui.label(RichText::new(format!(
            "Hard-link copy of {}: counted once, under its first name. Deleting this name alone frees nothing.",
            human_bytes(n.link_dup)
        )).color(WARN));
    } else if n.link_dup > 0 {
        ui.label(format!("Also holds {} of hard-link copies, not counted again", human_bytes(n.link_dup)));
    }
    if n.unreadable > 0 {
        ui.label(RichText::new(format!("{} folders here could not be read", thousands(n.unreadable.into()))).color(WARN));
    }
}

/// The right-click menu. Its one action on the disk is to show the item in
/// File Explorer, where any deleting is done by hand.
fn item_menu(ui: &mut Ui, tree: &Tree, id: NodeId, actions: &mut Vec<Action>) {
    ui.label(RichText::new(tree.name(id).as_ref()).strong());
    ui.separator();
    if ui.button("Show in File Explorer").clicked() {
        actions.push(Action::Reveal(id));
    }
    if ui.button("Copy path").clicked() {
        actions.push(Action::CopyPath(id));
    }
}

// ---------------------------------------------------------------- pie

/// The pie's slices: the folder's biggest direct children, then "Other".
/// `None` marks the "Other" slice.
fn pie_slices(tree: &Tree, folder: NodeId) -> Vec<(Option<NodeId>, u64)> {
    let kids = tree.node(folder).children.iter().copied().filter(|&c| tree.node(c).on_disk > 0);
    let mut slices: Vec<(Option<NodeId>, u64)> = Vec::new();
    let mut other = 0u64;
    for (i, c) in kids.enumerate() {
        if i < PIE_SLICES {
            slices.push((Some(c), tree.node(c).on_disk));
        } else {
            other += tree.node(c).on_disk;
        }
    }
    if other > 0 {
        slices.push((None, other));
    }
    slices
}

fn slice_color(i: usize, id: Option<NodeId>) -> Color32 {
    if id.is_some() { PIE[i % PIE.len()] } else { PIE_OTHER }
}

fn fan(mesh: &mut Mesh, center: Pos2, radius: f32, a0: f32, a1: f32, color: Color32) {
    let steps = (((a1 - a0) / TAU) * 128.0).ceil().max(1.0) as u32;
    let c = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, color);
    for s in 0..=steps {
        let a = a0 + (a1 - a0) * s as f32 / steps as f32;
        mesh.colored_vertex(center + radius * Vec2::angled(a), color);
        if s > 0 {
            mesh.add_triangle(c, c + s, c + s + 1);
        }
    }
}

fn pie_ui(
    ui: &mut Ui,
    tree: &Tree,
    current: NodeId,
    selected: Option<NodeId>,
    menu_target: &mut Option<NodeId>,
    actions: &mut Vec<Action>,
) {
    let total = tree.node(current).on_disk;
    let slices = pie_slices(tree, current);
    let side = ui.available_width().min(300.0);
    let (resp, painter) = ui.allocate_painter(vec2(ui.available_width(), side), Sense::click());
    let center = resp.rect.center();
    let radius = side * 0.42;
    if total == 0 || slices.is_empty() {
        painter.circle_stroke(center, radius, Stroke::new(1.0, Color32::GRAY));
        painter.text(center, Align2::CENTER_CENTER, "Empty", FontId::proportional(14.0), Color32::GRAY);
        return;
    }

    // Angles run clockwise from 12 o'clock (screen y points down).
    let start = -TAU / 4.0;
    let mut bounds = Vec::with_capacity(slices.len());
    let mut acc = 0u64;
    for &(_, bytes) in &slices {
        let a0 = start + TAU * (acc as f64 / total as f64) as f32;
        acc += bytes;
        let a1 = start + TAU * (acc as f64 / total as f64) as f32;
        bounds.push((a0, a1));
    }

    let hovered = resp.hover_pos().and_then(|p| {
        let d = p - center;
        if d.length() > radius + 8.0 {
            return None;
        }
        let a = start + (d.y.atan2(d.x) - start).rem_euclid(TAU);
        bounds.iter().position(|&(a0, a1)| a >= a0 && a < a1)
    });
    let sel_child = selected.and_then(|s| tree.child_toward(current, s));

    let mut mesh = Mesh::default();
    for (i, (&(id, _), &(a0, a1))) in slices.iter().zip(&bounds).enumerate() {
        let mut color = slice_color(i, id);
        if hovered == Some(i) {
            color = shade(color, 1.2);
        }
        // The selected item's slice is pulled out a little.
        let pull = if id.is_some() && id == sel_child { 8.0 * Vec2::angled((a0 + a1) / 2.0) } else { Vec2::ZERO };
        fan(&mut mesh, center + pull, radius, a0, a1, color);
    }
    painter.add(Shape::mesh(mesh));
    // Thin separators between slices.
    let bg = ui.visuals().panel_fill;
    if slices.len() > 1 {
        for &(a0, _) in &bounds {
            painter.line_segment([center, center + radius * Vec2::angled(a0)], Stroke::new(1.5, bg));
        }
    }
    // Percentages on slices big enough to hold them.
    for (&(_, bytes), &(a0, a1)) in slices.iter().zip(&bounds) {
        let pct = percent(bytes, total);
        if pct >= 6.0 {
            let at = center + radius * 0.68 * Vec2::angled((a0 + a1) / 2.0);
            painter.text(at, Align2::CENTER_CENTER, format!("{pct:.0}%"), FontId::proportional(13.0), Color32::BLACK);
        }
    }

    if let Some(i) = hovered {
        let (id, bytes) = slices[i];
        match id {
            Some(id) => {
                resp.clone().on_hover_ui_at_pointer(|ui| item_tooltip(ui, tree, current, id));
                if resp.clicked() {
                    // A folder slice opens the folder; a file slice selects the file.
                    actions.push(if tree.node(id).is_dir() { Action::Open(id) } else { Action::Select(id) });
                }
                if resp.secondary_clicked() {
                    *menu_target = Some(id);
                    actions.push(Action::Select(id));
                }
            }
            None => {
                let count = tree.node(current).children.len().saturating_sub(PIE_SLICES);
                resp.clone().on_hover_text_at_pointer(format!(
                    "Other: {} items, {} ({:.1}%)",
                    thousands(count as u64),
                    human_bytes(bytes),
                    percent(bytes, total)
                ));
            }
        }
    }
    if let Some(target) = *menu_target {
        resp.context_menu(|ui| item_menu(ui, tree, target, actions));
    }
}

// ---------------------------------------------------------------- list

fn list_ui(
    ui: &mut Ui,
    tree: &Tree,
    current: NodeId,
    selected: Option<NodeId>,
    sort: &mut (SortBy, bool),
    scroll_to_selection: bool,
    actions: &mut Vec<Action>,
) {
    let folder = tree.node(current);
    let total = folder.on_disk;

    // Swatch colours follow the pie: the first 8 non-empty children by size.
    let pie_index = |id: NodeId| -> Option<usize> {
        folder.children.iter().filter(|&&c| tree.node(c).on_disk > 0).take(PIE_SLICES).position(|&c| c == id)
    };

    let mut rows: Vec<NodeId> = folder.children.clone();
    let (by, desc) = *sort;
    match by {
        SortBy::Size => {} // children are already largest first
        SortBy::Name => rows.sort_by_cached_key(|&c| tree.name(c).to_lowercase()),
        SortBy::Files => rows.sort_by_key(|&c| std::cmp::Reverse(tree.node(c).files)),
    }
    let natural_desc = by != SortBy::Name;
    if desc != natural_desc {
        rows.reverse();
    }

    let sel_child = selected.and_then(|s| tree.child_toward(current, s));
    let mut table = TableBuilder::new(ui)
        .striped(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::remainder().at_least(140.0).clip(true))
        .column(Column::exact(78.0))
        .column(Column::exact(54.0))
        .column(Column::exact(76.0));
    if scroll_to_selection && let Some(i) = rows.iter().position(|&r| Some(r) == sel_child) {
        table = table.scroll_to_row(i, Some(Align::Center));
    }

    let mut header_cell = |ui: &mut Ui, col: SortBy, title: &str, right: bool| {
        let arrow = if sort.0 == col { if sort.1 { " ↓" } else { " ↑" } } else { "" };
        let layout = if right { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) };
        ui.with_layout(layout, |ui| {
            if ui.selectable_label(sort.0 == col, format!("{title}{arrow}")).clicked() {
                *sort = if sort.0 == col { (col, !sort.1) } else { (col, col != SortBy::Name) };
            }
        });
    };
    table
        .header(22.0, |mut header| {
            header.col(|ui| header_cell(ui, SortBy::Name, "Name", false));
            header.col(|ui| header_cell(ui, SortBy::Size, "On disk", true));
            header.col(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.strong("%"));
            });
            header.col(|ui| header_cell(ui, SortBy::Files, "Files", true));
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                let id = rows[row.index()];
                let n = tree.node(id);
                row.set_selected(Some(id) == sel_child);
                row.col(|ui| {
                    let color = pie_index(id).map_or(PIE_OTHER, |i| PIE[i]);
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, if n.on_disk > 0 { color } else { Color32::TRANSPARENT });
                    let name = tree.name(id);
                    if n.is_dir() {
                        ui.add(egui::Label::new(RichText::new(format!("{name}\\")).strong()).truncate().selectable(false));
                    } else {
                        ui.add(egui::Label::new(name.as_ref()).truncate().selectable(false));
                    }
                    if let Some(note) = kind_note(n.kind) {
                        ui.label(RichText::new(note).small().color(WARN));
                    }
                });
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if n.kind == Kind::HardLink {
                            ui.weak("0 B");
                        } else {
                            ui.label(human_bytes(n.on_disk));
                        }
                    });
                });
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(format!("{:.1}", percent(n.on_disk, total)));
                    });
                });
                row.col(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(thousands(n.files));
                    });
                });
                let resp = row.response();
                if resp.clicked() {
                    actions.push(Action::Select(id));
                }
                if resp.double_clicked() && n.is_dir() {
                    actions.push(Action::Open(id));
                }
                let resp = resp.on_hover_ui(|ui| item_tooltip(ui, tree, current, id));
                resp.context_menu(|ui| item_menu(ui, tree, id, actions));
            });
        });
}
