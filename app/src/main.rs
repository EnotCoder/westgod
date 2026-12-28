fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 880.0])
            .with_min_inner_size([1020.0, 640.0])
            .with_title("westgod"),
        ..Default::default()
    };
    let res = eframe::run_native(
        "westgod",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    );
    if let Err(err) = &res {
        eprintln!("Не удалось запустить игру: {err}");
    }
    res
}

mod map;
mod menu;
mod panels;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Galley, Key, Pos2, Rect, RichText, Stroke,
    TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use engine::data::parse_hex;
use engine::render::MapRenderer;
use game::{Game, Ideology, Scenario};
use map::{PointerDrag, Xf};
use menu::{Screen, Tool};

const PANEL_BG: Color32 = Color32::from_rgb(12, 20, 32);
const PANEL_BG2: Color32 = Color32::from_rgb(18, 29, 46);
const ROW_BG: Color32 = Color32::from_rgb(23, 38, 60);
const BORDER: Color32 = Color32::from_rgb(35, 54, 80);
const TEXT: Color32 = Color32::from_rgb(228, 237, 248);
const TEXT_DIM: Color32 = Color32::from_rgb(136, 155, 178);
const ACCENT: Color32 = Color32::from_rgb(255, 201, 92);
const ACCENT2: Color32 = Color32::from_rgb(92, 180, 255);
const RED: Color32 = Color32::from_rgb(255, 98, 98);
const GREEN: Color32 = Color32::from_rgb(118, 222, 154);

fn ideology_color(ideology: Ideology) -> Color32 {
    let [r, g, b] = ideology.color();
    Color32::from_rgb(r, g, b)
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GalleyKey {
    kind: u8,
    text: String,
    size_q: u32,
    wrap_q: u32,
}

#[derive(Clone, Copy)]
struct Flash {
    region: usize,
    color: [u8; 3],
    start: f64,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct MapTileKey {
    level: u8,
    x: i32,
    y: i32,
}

struct CachedMapTile {
    texture: TextureHandle,
    last_used: u64,
}

pub struct App {
    game: Game,
    renderer: MapRenderer,
    map_tiles: HashMap<MapTileKey, CachedMapTile>,
    map_tile_clock: u64,
    tex: Option<TextureHandle>,
    border_tex: Option<TextureHandle>,
    coast_tex: Option<TextureHandle>,
    front_tex: Option<TextureHandle>,
    /// Cached text layouts for map labels so frames do not re-layout fonts.
    galley_cache: RefCell<HashMap<GalleyKey, Arc<Galley>>>,
    /// Clean map mode (toggled with H): hide all UI, labels and markers.
    map_only: bool,
    rendered_version: u64,
    rendered_front_key: u64,
    start: Instant,

    view_zoom: f32,
    view_pan: Vec2,
    last_map_rect: Rect,

    tool: Tool,
    selected_region: Option<usize>,
    selected_country: Option<usize>,
    paint_target: Option<usize>,
    pending_country: Option<usize>,
    hovered_region: Option<usize>,
    drag: Option<PointerDrag>,
    last_painted: Option<usize>,

    paused: bool,
    speed_idx: usize,
    accum: f32,
    flashes: Vec<Flash>,

    bold_fam: FontFamily,
    rename_buf: String,
    rename_for: Option<usize>,

    screen: Screen,
    game_started: bool,
    menu_was_paused: bool,
}

const SPEEDS: [f32; 4] = [1.0, 2.0, 4.0, 8.0];

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;

        // ---- Fonts --------------------------------------------------------
        let mut fonts = egui::FontDefinitions::default();
        let mut bold_fam = FontFamily::Proportional;
        let reg = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
        let bold = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
        let reg_ok = if let Ok(bytes) = std::fs::read(reg) {
            fonts.font_data.insert(
                "noto-reg".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            true
        } else {
            false
        };
        let bold_ok = if let Ok(bytes) = std::fs::read(bold) {
            fonts.font_data.insert(
                "noto-bold".to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            true
        } else {
            false
        };
        if reg_ok {
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                list.insert(0, "noto-reg".to_owned());
            }
            if let Some(list) = fonts.families.get_mut(&FontFamily::Monospace) {
                list.push("noto-reg".to_owned());
            }
        }
        if reg_ok && bold_ok {
            let fam = FontFamily::Name("bold".into());
            fonts.families.insert(
                fam.clone(),
                vec!["noto-bold".to_owned(), "noto-reg".to_owned()],
            );
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                // keep regular as default, bold is opt-in
                list.push("noto-bold".to_owned());
            }
            bold_fam = fam;
        }
        ctx.set_fonts(fonts);

        // ---- Visual style -------------------------------------------------
        let mut v = egui::Visuals::dark();
        v.panel_fill = PANEL_BG;
        v.window_fill = PANEL_BG2;
        v.extreme_bg_color = Color32::from_rgb(8, 14, 24);
        v.faint_bg_color = Color32::from_rgb(17, 28, 44);
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = Color32::from_rgb(46, 84, 128);
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT2);
        v.widgets.noninteractive.bg_fill = PANEL_BG;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        v.widgets.inactive.bg_fill = ROW_BG;
        v.widgets.inactive.weak_bg_fill = ROW_BG;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.corner_radius = CornerRadius::same(6);
        v.widgets.hovered.bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(70, 110, 160));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.hovered.corner_radius = CornerRadius::same(6);
        v.widgets.active.bg_fill = Color32::from_rgb(45, 76, 116);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(45, 76, 116);
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT2);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::same(6);
        v.widgets.open.bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.open.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(70, 110, 160));
        v.widgets.open.corner_radius = CornerRadius::same(6);
        ctx.set_visuals(v);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        ctx.set_style(style);

        // ---- Game + initial map texture ----------------------------------
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678_9ABC_DEF0);
        let game = Game::new_scenario(seed, Scenario::Europe1939);
        let mut renderer = MapRenderer::new(&game.data);
        renderer.rebuild_full(&game.data, &game.owner, &game.countries);
        let tex = ctx.load_texture("europe_map", renderer.image(), TextureOptions::LINEAR);
        let border_tex = ctx.load_texture(
            "europe_border",
            renderer.border_image(),
            TextureOptions::LINEAR,
        );
        let coast_tex = ctx.load_texture(
            "europe_coast",
            renderer.coast_image(),
            TextureOptions::LINEAR,
        );
        let front_tex = ctx.load_texture(
            "europe_front",
            renderer.front_overlay_image(),
            TextureOptions::LINEAR,
        );

        App {
            rendered_version: game.visual_version,
            rendered_front_key: 0,
            game,
            renderer,
            map_tiles: HashMap::new(),
            map_tile_clock: 0,
            tex: Some(tex),
            border_tex: Some(border_tex),
            coast_tex: Some(coast_tex),
            front_tex: Some(front_tex),
            galley_cache: RefCell::new(HashMap::new()),
            map_only: false,
            start: Instant::now(),
            view_zoom: 1.0,
            view_pan: Vec2::ZERO,
            last_map_rect: Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 800.0)),
            tool: Tool::Cursor,
            selected_region: None,
            selected_country: None,
            paint_target: None,
            pending_country: None,
            hovered_region: None,
            drag: None,
            last_painted: None,
            paused: true,
            speed_idx: 0,
            accum: 0.0,
            flashes: Vec::new(),
            bold_fam,
            rename_buf: String::new(),
            rename_for: None,
            screen: Screen::MainMenu,
            game_started: false,
            menu_was_paused: true,
        }
    }

    fn bold(&self, size: f32) -> FontId {
        FontId::new(size, self.bold_fam.clone())
    }

    fn rich_bold(&self, text: impl Into<String>, size: f32, color: Color32) -> RichText {
        RichText::new(text)
            .size(size)
            .color(color)
            .family(self.bold_fam.clone())
    }

    /// Lay out map text once and reuse the galley across frames. The text is
    /// laid out with a placeholder color so the same galley can be drawn as a
    /// bright label or as its dark shadow.
    fn cached_galley(
        &self,
        painter: &egui::Painter,
        kind: u8,
        text: &str,
        font_size: f32,
        wrap: Option<f32>,
    ) -> Arc<Galley> {
        let size_q = (font_size * 4.0).round().max(1.0) as u32;
        let wrap_q = wrap.map(|w| w.round().max(1.0) as u32).unwrap_or(0);
        let key = GalleyKey {
            kind,
            text: text.to_string(),
            size_q,
            wrap_q,
        };
        if let Some(g) = self.galley_cache.borrow().get(&key) {
            return g.clone();
        }
        let size = size_q as f32 / 4.0;
        let font = if kind == 2 {
            FontId::proportional(size)
        } else {
            self.bold(size)
        };
        let galley = match wrap {
            Some(_) => painter.layout(text.to_string(), font, Color32::PLACEHOLDER, wrap_q as f32),
            None => painter.layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER),
        };
        let mut cache = self.galley_cache.borrow_mut();
        if cache.len() > 2048 {
            cache.clear();
        }
        cache.insert(key, galley.clone());
        galley
    }

    // ---------------------------------------------------------------------
    // View helpers
    // ---------------------------------------------------------------------
    fn fit_scale(&self, rect: Rect) -> f32 {
        let aspect = self.game.data.aspect;
        let pad = 16.0;
        ((rect.width() - 2.0 * pad) / aspect)
            .min(rect.height() - 2.0 * pad)
            .max(10.0)
    }

    fn compute_xf(&self, rect: Rect) -> Xf {
        let aspect = self.game.data.aspect;
        let fit = self.fit_scale(rect);
        let scale = fit * self.view_zoom;
        let center = rect.center() + self.view_pan;
        let origin = center - vec2(aspect * 0.5 * scale, 0.5 * scale);
        Xf { origin, scale }
    }

    fn clamp_pan(&mut self, rect: Rect) {
        if self.view_zoom <= 1.0001 {
            self.view_zoom = 1.0;
            self.view_pan = Vec2::ZERO;
            return;
        }
        let aspect = self.game.data.aspect;
        let fit = self.fit_scale(rect);
        let map_w = aspect * fit * self.view_zoom;
        let map_h = fit * self.view_zoom;
        let max_x = ((map_w - rect.width()) * 0.5).max(0.0) + 60.0;
        let max_y = ((map_h - rect.height()) * 0.5).max(0.0) + 60.0;
        self.view_pan.x = self.view_pan.x.clamp(-max_x, max_x);
        self.view_pan.y = self.view_pan.y.clamp(-max_y, max_y);
    }

    fn zoom_at(&mut self, rect: Rect, cursor: Pos2, factor: f32) {
        let xf = self.compute_xf(rect);
        let w = xf.screen_to_world(cursor);
        let new_zoom = (self.view_zoom * factor).clamp(1.0, 12.0);
        if new_zoom <= 1.001 {
            self.view_zoom = 1.0;
            self.view_pan = Vec2::ZERO;
            return;
        }
        let aspect = self.game.data.aspect;
        let fit = self.fit_scale(rect);
        let scale = fit * new_zoom;
        let wc = vec2(w[0] - aspect * 0.5, w[1] - 0.5);
        let pan_new = cursor - rect.center() - wc * scale;
        self.view_zoom = new_zoom;
        self.view_pan = pan_new;
        self.clamp_pan(rect);
    }

    fn reset_view(&mut self) {
        self.view_zoom = 1.0;
        self.view_pan = Vec2::ZERO;
    }

    fn reset_play_session(&mut self) {
        self.paused = true;
        self.accum = 0.0;
        self.selected_region = None;
        self.selected_country = None;
        self.paint_target = None;
        self.pending_country = None;
        self.hovered_region = None;
        self.drag = None;
        self.last_painted = None;
        self.tool = Tool::Cursor;
        self.flashes.clear();
        self.rename_for = None;
        self.rename_buf.clear();
        self.view_zoom = 1.0;
        self.view_pan = Vec2::ZERO;
        self.rendered_version = 0;
        self.rendered_front_key = 0;
    }

    /// Start a fresh game of the chosen era from the era-select screen.
    fn start_new_game(&mut self, scenario: Scenario) {
        if self.game.scenario == scenario {
            self.game.reset();
        } else {
            self.game.switch_scenario(scenario);
        }
        self.reset_play_session();
        self.map_only = false;
        self.game_started = true;
        self.menu_was_paused = true;
        self.screen = Screen::Playing;
    }

    fn continue_game(&mut self) {
        if self.game_started {
            self.paused = self.menu_was_paused;
            self.screen = Screen::Playing;
        }
    }

    fn open_main_menu(&mut self) {
        if self.screen != Screen::Playing {
            return;
        }
        self.menu_was_paused = self.paused;
        self.paused = true;
        self.drag = None;
        self.pending_country = None;
        self.map_only = false;
        self.screen = Screen::MainMenu;
    }
    fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
        self.pending_country = None;
        self.drag = None;
        self.last_painted = None;
    }

    fn cancel_action(&mut self) {
        if self.pending_country.take().is_some() {
            self.tool = Tool::Cursor;
        } else if self.tool != Tool::Cursor {
            self.tool = Tool::Cursor;
        } else if self.selected_region.take().is_some() {
            // keep country selected
        } else {
            self.selected_country = None;
        }
        self.drag = None;
        self.last_painted = None;
    }

    // ---------------------------------------------------------------------
    // Simulation & texture
    // ---------------------------------------------------------------------
    fn simulate(&mut self, ctx: &egui::Context) {
        if !self.paused {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            let mult = SPEEDS[self.speed_idx];
            self.accum += dt * 2.5 * mult;
            let mut ticks = 0;
            while self.accum >= 1.0 && ticks < 12 {
                self.game.tick_day();
                self.accum -= 1.0;
                ticks += 1;
            }
            if ticks == 12 {
                self.accum = self.accum.min(0.5);
            }
        }
        let now = self.start.elapsed().as_secs_f64();
        if !self.game.pending_captures.is_empty() {
            for (region, color) in self.game.pending_captures.drain(..) {
                self.flashes.push(Flash {
                    region,
                    color,
                    start: now,
                });
            }
            if self.flashes.len() > 80 {
                let excess = self.flashes.len() - 80;
                self.flashes.drain(0..excess);
            }
        }
        self.flashes.retain(|f| now - f.start < 0.9);
    }

    fn front_key(fronts: &[game::FrontView]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        for f in fronts {
            mix(f.target as u64);
            mix(f.from as u64);
            mix(f.progress.to_bits() as u64);
            mix((f.color[0] as u64) << 16 | (f.color[1] as u64) << 8 | f.color[2] as u64);
            mix(f.naval as u64);
        }
        h
    }

    fn upload_full_textures(&mut self, ctx: &egui::Context) {
        let img = self.renderer.image();
        if let Some(tex) = &mut self.tex {
            tex.set(img, TextureOptions::LINEAR);
        } else {
            self.tex = Some(ctx.load_texture("europe_map", img, TextureOptions::LINEAR));
        }
        let border = self.renderer.border_image();
        if let Some(tex) = &mut self.border_tex {
            tex.set(border, TextureOptions::LINEAR);
        } else {
            self.border_tex =
                Some(ctx.load_texture("europe_border", border, TextureOptions::LINEAR));
        }
        let coast = self.renderer.coast_image();
        if let Some(tex) = &mut self.coast_tex {
            tex.set(coast, TextureOptions::LINEAR);
        } else {
            self.coast_tex = Some(ctx.load_texture("europe_coast", coast, TextureOptions::LINEAR));
        }
        let fronts = self.renderer.front_overlay_image();
        if let Some(tex) = &mut self.front_tex {
            tex.set(fronts, TextureOptions::LINEAR);
        } else {
            self.front_tex = Some(ctx.load_texture("europe_front", fronts, TextureOptions::LINEAR));
        }
    }

    fn rebuild_texture_if_needed(&mut self, ctx: &egui::Context) {
        let fronts = self.game.front_views();
        let front_key = Self::front_key(&fronts);

        // Full repaint on startup and after reset.
        if self.rendered_version == 0 {
            self.map_tiles.clear();
            self.game.dirty_regions.clear();
            self.renderer
                .rebuild_full(&self.game.data, &self.game.owner, &self.game.countries);
            // `rebuild_full` clears the front layer, so repaint the currently
            // active fronts before uploading the fresh textures.
            self.renderer.update_fronts(&self.game.data, &fronts);
            self.upload_full_textures(ctx);
            self.rendered_version = self.game.visual_version;
            self.rendered_front_key = front_key;
            return;
        }

        let dirty = std::mem::take(&mut self.game.dirty_regions);
        if !dirty.is_empty() {
            self.map_tiles.clear();
            let rects = self.renderer.update(
                &self.game.data,
                &self.game.owner,
                &self.game.countries,
                &dirty,
            );
            if let Some(tex) = &mut self.tex {
                for (min, max) in rects {
                    let sub = self.renderer.sub_image(min, max);
                    tex.set_partial([min[0], min[1]], sub, TextureOptions::LINEAR);
                    let border_sub = self.renderer.border_sub_image(min, max);
                    if let Some(border_tex) = &mut self.border_tex {
                        border_tex.set_partial(
                            [min[0], min[1]],
                            border_sub,
                            TextureOptions::LINEAR,
                        );
                    }
                }
            }
        }

        // Front overlays live on their own transparent texture, so advancing
        // fronts never repaint region fills or borders.
        if front_key != self.rendered_front_key {
            let rects = self.renderer.update_fronts(&self.game.data, &fronts);
            if let Some(tex) = &mut self.front_tex {
                for (min, max) in rects {
                    let sub = self.renderer.front_sub_image(min, max);
                    tex.set_partial([min[0], min[1]], sub, TextureOptions::LINEAR);
                }
            }
            self.rendered_front_key = front_key;
        }
        self.rendered_version = self.game.visual_version;
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (space, esc, r, h, m, k1, k2, k3, k4, k5) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::R),
                i.key_pressed(Key::H),
                i.key_pressed(Key::M),
                i.key_pressed(Key::Num1),
                i.key_pressed(Key::Num2),
                i.key_pressed(Key::Num3),
                i.key_pressed(Key::Num4),
                i.key_pressed(Key::Num5),
            )
        });
        if space {
            self.paused = !self.paused;
        }
        if h {
            self.map_only = !self.map_only;
        }
        if m {
            self.open_main_menu();
        }
        if esc {
            self.open_main_menu();
        }
        if r {
            self.reset_view();
        }
        if k1 {
            self.set_tool(Tool::Cursor);
        }
        if k2 {
            self.set_tool(Tool::Assign);
        }
        if k3 {
            self.set_tool(Tool::NewCountry);
        }
        if k4 {
            self.set_tool(Tool::War);
        }
        if k5 {
            self.set_tool(Tool::Peace);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        match self.screen {
            Screen::MainMenu => {
                self.show_main_menu(ctx);
                return;
            }
            Screen::EraSelect => {
                self.show_era_select(ctx);
                return;
            }
            Screen::Playing => {}
        }

        // Keep selected country in sync with the owner of the selected region.
        if let Some(rid) = self.selected_region {
            if let Some(owner) = self.game.owner.get(rid).copied().flatten() {
                if self.selected_country != Some(owner) {
                    self.selected_country = Some(owner);
                    self.rename_for = None;
                }
            }
        }

        self.handle_shortcuts(ctx);
        self.simulate(ctx);
        self.rebuild_texture_if_needed(ctx);

        if !self.map_only {
            let top_frame = egui::Frame::new()
                .fill(PANEL_BG)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .stroke(Stroke::new(1.0_f32, BORDER));
            egui::TopBottomPanel::top("top_bar")
                .frame(top_frame)
                .show(ctx, |ui| self.show_top(ui));
            if self.screen != Screen::Playing {
                ctx.request_repaint();
                return;
            }

            let side_frame = egui::Frame::new()
                .fill(PANEL_BG)
                .inner_margin(egui::Margin::symmetric(10, 10));
            let win_w = ctx.screen_rect().width();
            let (left_w, right_w) = if win_w < 1120.0 {
                (206.0, 268.0)
            } else {
                (262.0, 332.0)
            };
            egui::SidePanel::left("left_panel")
                .resizable(false)
                .exact_width(left_w)
                .frame(side_frame)
                .show(ctx, |ui| self.show_left(ui));
            egui::SidePanel::right("right_panel")
                .resizable(false)
                .exact_width(right_w)
                .frame(side_frame)
                .show(ctx, |ui| self.show_right(ui));
        }

        let map_frame = egui::Frame::new()
            .fill(Color32::from_rgb(5, 10, 19))
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default()
            .frame(map_frame)
            .show(ctx, |ui| self.show_map(ui));

        // Rebuild map if a click in the panels/map changed ownership; keep
        // animations smooth while unpaused.
        let dirty = self.rendered_version != self.game.visual_version;
        let animating = !self.flashes.is_empty() || self.drag.is_some();
        if dirty || animating || !self.paused {
            ctx.request_repaint();
        }
    }
}

/// Small helper so main can read a hex color if needed elsewhere.
#[allow(dead_code)]
pub fn color_from_hex(s: &str) -> Color32 {
    let [r, g, b] = parse_hex(s);
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::map::{
        RASTER_TILE_ZOOM, SOLDIER_REVEAL_END, paint_soldiers, soldier_position, soldier_reveal,
    };
    use super::*;
    use eframe::egui::{Context, LayerId, RawInput};
    use game::{Country, Soldier, SoldierSide};

    fn sample_country(color: [u8; 3]) -> Country {
        Country {
            name: "Тест".to_string(),
            color,
            army: 100.0,
            capital: None,
            capital_name: String::new(),
            capital_pos: None,
            alive: true,
            ideology: Ideology::Democracy,
            ideology_since: 0,
        }
    }

    fn sample_soldier(owner: usize, side: SoldierSide, pos: [f32; 2]) -> Soldier {
        Soldier {
            owner,
            enemy: 1,
            war: (0, 1),
            region: 0,
            from: 0,
            side,
            slot: 0,
            pos,
            prev_pos: pos,
            goal: pos,
            speed: 0.006,
            spawn_day: 0,
        }
    }

    fn painted_soldier_shapes(
        zoom: f32,
        soldiers: &[Soldier],
        countries: &[Country],
        day_fraction: f32,
    ) -> usize {
        let ctx = Context::default();
        let mut raw = RawInput::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 820.0));
        raw.screen_rect = Some(screen);
        let xf = Xf {
            origin: pos2(0.0, 0.0),
            scale: 1600.0,
        };
        let out = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            paint_soldiers(
                &painter,
                &xf,
                soldiers,
                countries,
                screen,
                zoom,
                day_fraction,
            );
        });
        out.shapes.len()
    }

    #[test]
    fn soldiers_render_only_when_zoomed_in_and_are_viewport_culled() {
        let countries = vec![sample_country([210, 120, 90])];
        let soldiers = vec![
            sample_soldier(0, SoldierSide::Defender, [0.50, 0.40]),
            sample_soldier(0, SoldierSide::Attacker, [0.55, 0.42]),
        ];
        assert_eq!(soldier_reveal(1.0), 0.0);
        assert_eq!(
            painted_soldier_shapes(1.0, &soldiers, &countries, 0.0),
            0,
            "soldiers must stay hidden on the wide political map"
        );
        assert_eq!(
            painted_soldier_shapes(1.99, &soldiers, &countries, 0.0),
            0,
            "soldiers must stay hidden until zoomed in"
        );
        let visible = painted_soldier_shapes(2.3, &soldiers, &countries, 0.0);
        assert!(visible >= 2, "soldier dots should be painted: {visible}");
        assert!(soldier_reveal(2.3) > 0.0 && soldier_reveal(2.3) < 1.0);
        assert_eq!(soldier_reveal(SOLDIER_REVEAL_END), 1.0);

        let offscreen = vec![sample_soldier(0, SoldierSide::Attacker, [3.0, 3.0])];
        assert_eq!(
            painted_soldier_shapes(2.3, &offscreen, &countries, 0.0),
            0,
            "soldiers outside the viewport must be culled"
        );
        assert_eq!(painted_soldier_shapes(8.0, &offscreen, &countries, 0.0), 0);
    }

    #[test]
    fn overview_vector_borders_are_viewport_culled() {
        let game = Game::new(42);
        let ctx = Context::default();
        let mut raw = RawInput::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 820.0));
        raw.screen_rect = Some(screen);
        let aspect = game.data.aspect;
        let zoom = RASTER_TILE_ZOOM;
        let scale = ((1200.0 - 32.0) / aspect).min(820.0 - 32.0) * zoom;
        let origin = pos2(600.0 - aspect * 0.5 * scale, 410.0 - 0.5 * scale);
        let xf = Xf { origin, scale };
        let out = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(LayerId::background());
            App::paint_vector_borders(&painter, &xf, &game.data, &game.owner, screen);
            App::paint_vector_lines(
                &painter,
                &game.data.coast,
                &xf,
                screen,
                Stroke::new(2.3_f32, Color32::WHITE),
            );
        });

        assert!(out.shapes.len() > 0);
        assert!(out.shapes.len() < 15_000);
    }

    #[test]
    fn raster_tile_has_expected_size_and_renders_land_fill() {
        let game = Game::new(42);
        let (rid, label) = game
            .data
            .regions
            .iter()
            .enumerate()
            .find_map(|(rid, region)| {
                (game.owner[rid].is_some()
                    && engine::data::region_at(&game.data, region.label[0], region.label[1])
                        == Some(rid))
                .then_some((rid, region.label))
            })
            .expect("map should contain an owned region with an interior label");
        let world_size = 0.25;
        let origin = [
            (label[0] / world_size).floor() * world_size,
            (label[1] / world_size).floor() * world_size,
        ];
        let image = engine::render::render_tile(
            &game.data,
            &game.owner,
            &game.countries,
            origin,
            world_size,
            1024.0,
        );
        let side =
            (engine::render::RASTER_TILE_PIXELS + engine::render::RASTER_TILE_PADDING * 2) as usize;
        assert_eq!(image.size, [side, side]);

        let country = &game.countries[game.owner[rid].unwrap()];
        let variation = ((rid as u32).wrapping_mul(2_654_435_761) >> 24) & 0xff;
        let brightness = 0.93 + variation as f32 / 255.0 * 0.10;
        let expected = country
            .color
            .map(|channel| (channel as f32 * brightness) as u8);
        let px =
            (engine::render::RASTER_TILE_PADDING as f32 + (label[0] - origin[0]) * 1024.0) as usize;
        let py =
            (engine::render::RASTER_TILE_PADDING as f32 + (label[1] - origin[1]) * 1024.0) as usize;
        let matching_pixels = (py.saturating_sub(2)..=(py + 2).min(side - 1))
            .flat_map(|y| (px.saturating_sub(2)..=(px + 2).min(side - 1)).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let color = image.pixels[y * side + x];
                color.r().abs_diff(expected[0]) <= 2
                    && color.g().abs_diff(expected[1]) <= 2
                    && color.b().abs_diff(expected[2]) <= 2
            })
            .count();
        assert!(
            matching_pixels > 0,
            "tile should contain the owner's land color"
        );
    }

    #[test]
    fn soldier_positions_interpolate_between_simulation_days() {
        let mut s = sample_soldier(0, SoldierSide::Attacker, [0.0, 0.0]);
        s.prev_pos = [0.10, 0.20];
        s.pos = [0.30, 0.40];
        let a = soldier_position(&s, 0.0);
        let b = soldier_position(&s, 0.5);
        let c = soldier_position(&s, 1.0);
        assert!((a[0] - 0.10).abs() < 1e-6 && (a[1] - 0.20).abs() < 1e-6);
        assert!((b[0] - 0.20).abs() < 1e-6 && (b[1] - 0.30).abs() < 1e-6);
        assert!((c[0] - 0.30).abs() < 1e-6 && (c[1] - 0.40).abs() < 1e-6);
        // Clamping keeps dots stable if a frame arrives with a stale fraction.
        assert_eq!(soldier_position(&s, -1.0), a);
        assert_eq!(soldier_position(&s, 2.0), c);
    }

    #[test]
    fn dump_preview() {
        let g = Game::new(42);
        let mut r = engine::render::MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        let img = r.image();
        let mut out = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
        let data = &img.pixels;
        for px in data {
            out.extend_from_slice(&[px.r(), px.g(), px.b()]);
        }
        std::fs::write("/tmp/opencode/map_preview.ppm", out).unwrap();
    }

    #[test]
    fn incremental_update_returns_small_rects() {
        let mut g = Game::new(999);
        let de = g
            .data
            .countries
            .iter()
            .position(|c| c.code == "DE")
            .unwrap();
        let fr = g
            .data
            .countries
            .iter()
            .position(|c| c.code == "FR")
            .unwrap();
        let mut r = engine::render::MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        g.declare_war(de, fr);
        let mut saw_front = false;
        for _ in 0..200 {
            g.tick_day();
            let dirty = std::mem::take(&mut g.dirty_regions);
            if !dirty.is_empty() {
                for (min, max) in r.update(&g.data, &g.owner, &g.countries, &dirty) {
                    assert!(max[0] <= r.width as usize && max[1] <= r.height as usize);
                    let img = r.sub_image(min, max);
                    assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
                    assert!(
                        (max[0] - min[0]) * (max[1] - min[1]) < (r.width * r.height / 4) as usize
                    );
                }
            }
            let fronts = g.front_views();
            saw_front |= !fronts.is_empty();
            for (min, max) in r.update_fronts(&g.data, &fronts) {
                let img = r.front_sub_image(min, max);
                assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
            }
        }
        assert!(saw_front, "war should have produced a front");
    }
}
