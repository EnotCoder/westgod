use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Galley, Key,
    Layout, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Vec2, pos2, vec2,
};

use crate::data::{MapData, RegionDef, parse_hex, region_at};
use crate::game::{Country, EventKind, Game, Ideology, Scenario, Soldier, SoldierSide};
use crate::render::MapRenderer;
use crate::terrain::Terrain;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Cursor,
    Assign,
    NewCountry,
    War,
    Peace,
}

impl Tool {
    fn label(self) -> &'static str {
        match self {
            Tool::Cursor => "Курсор",
            Tool::Assign => "Земли",
            Tool::NewCountry => "Новая страна",
            Tool::War => "Война",
            Tool::Peace => "Мир",
        }
    }
    fn tip(self) -> &'static str {
        match self {
            Tool::Cursor => "Выбирать области и государства на карте",
            Tool::Assign => "Присваивать области выбранной стране (клик или перетаскивание)",
            Tool::NewCountry => "Создать новое государство из выбранной области",
            Tool::War => "Объявить войну: кликните по области первой страны, затем второй",
            Tool::Peace => "Заключить мир: кликните по области первой страны, затем второй",
        }
    }
}

/// Top-level screens before the map becomes interactive.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    MainMenu,
    EraSelect,
    Playing,
}

#[derive(Clone, Copy)]
struct Flash {
    region: usize,
    color: [u8; 3],
    start: f64,
}

#[derive(Clone, Copy)]
struct Xf {
    origin: Pos2,
    scale: f32,
}

impl Xf {
    fn world_to_screen(&self, p: [f32; 2]) -> Pos2 {
        self.origin + vec2(p[0] * self.scale, p[1] * self.scale)
    }
    fn screen_to_world(&self, p: Pos2) -> [f32; 2] {
        [
            (p.x - self.origin.x) / self.scale,
            (p.y - self.origin.y) / self.scale,
        ]
    }
    fn map_rect(&self, aspect: f32) -> Rect {
        Rect::from_min_max(
            self.origin,
            self.origin + vec2(aspect * self.scale, self.scale),
        )
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GalleyKey {
    kind: u8,
    text: String,
    size_q: u32,
    wrap_q: u32,
}

struct PointerDrag {
    button: PointerButton,
    start: Pos2,
    last: Pos2,
    moved: bool,
    painting: bool,
}

pub struct App {
    game: Game,
    renderer: MapRenderer,
    terrain: Terrain,
    tex: Option<TextureHandle>,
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
const SOLDIER_REVEAL_END: f32 = 2.45;

/// Soldier dots belong to the terrain layer: they stay hidden at the wide
/// political-map zoom and fade in only once the relief is visible.
fn soldier_reveal(zoom: f32) -> f32 {
    if zoom < crate::game::SOLDIER_MIN_ZOOM {
        return 0.0;
    }
    let t = ((zoom - crate::game::SOLDIER_MIN_ZOOM)
        / (SOLDIER_REVEAL_END - crate::game::SOLDIER_MIN_ZOOM))
        .clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Interpolated world position between the previous and current simulation
/// day. This keeps the dots running smoothly at 60 FPS on a fixed day step.
fn soldier_position(s: &Soldier, day_fraction: f32) -> [f32; 2] {
    let t = day_fraction.clamp(0.0, 1.0);
    [
        s.prev_pos[0] + (s.pos[0] - s.prev_pos[0]) * t,
        s.prev_pos[1] + (s.pos[1] - s.prev_pos[1]) * t,
    ]
}

/// Paint the animated soldier dots in world space. `day_fraction` is the
/// progress toward the next simulation day, used to interpolate between the
/// previous and current positions at full frame rate.
fn paint_soldiers(
    painter: &egui::Painter,
    xf: &Xf,
    soldiers: &[Soldier],
    countries: &[Country],
    clip: Rect,
    zoom: f32,
    day_fraction: f32,
) {
    let fade = soldier_reveal(zoom);
    if fade <= 0.0 || soldiers.is_empty() {
        return;
    }
    let base_r = 2.35 + 0.30 * (zoom - crate::game::SOLDIER_MIN_ZOOM).clamp(0.0, 6.0);
    // Defenders first, attackers on top: the advancing dots stay readable
    // while they push into the enemy garrison.
    for side in [SoldierSide::Defender, SoldierSide::Attacker] {
        for s in soldiers.iter().filter(|s| s.side == side) {
            let sp = xf.world_to_screen(soldier_position(s, day_fraction));
            let margin = base_r + 5.0;
            if sp.x < clip.left() - margin
                || sp.x > clip.right() + margin
                || sp.y < clip.top() - margin
                || sp.y > clip.bottom() + margin
            {
                continue;
            }
            let [r, g, b] = countries
                .get(s.owner)
                .map(|c| c.color)
                .unwrap_or([235, 240, 248]);
            let shadow = Color32::from_rgba_unmultiplied(2, 6, 12, (120.0 * fade) as u8);
            let outline = Color32::from_rgba_unmultiplied(7, 13, 22, (238.0 * fade) as u8);
            let fill = Color32::from_rgba_unmultiplied(r, g, b, (255.0 * fade) as u8);
            let highlight = Color32::from_rgba_unmultiplied(255, 255, 255, (110.0 * fade) as u8);
            painter.circle_filled(sp + vec2(0.9, 1.3), base_r + 1.0, shadow);
            painter.circle_filled(sp, base_r + 1.15, outline);
            painter.circle_filled(sp, base_r, fill);
            painter.circle_filled(
                sp + vec2(-base_r * 0.30, -base_r * 0.32),
                (base_r * 0.36).max(0.6),
                highlight,
            );
        }
    }
}

fn menu_button(
    ui: &mut egui::Ui,
    text: &str,
    width: f32,
    height: f32,
    primary: bool,
    bold_fam: &FontFamily,
) -> egui::Response {
    let (fill, stroke_col, text_col) = if primary {
        (
            ACCENT,
            Color32::from_rgb(255, 232, 170),
            Color32::from_rgb(18, 22, 30),
        )
    } else {
        (Color32::from_rgb(18, 31, 50), BORDER, TEXT)
    };
    let btn = egui::Button::new(
        RichText::new(text)
            .size(if primary { 17.0 } else { 14.5 })
            .color(text_col)
            .family(bold_fam.clone()),
    )
    .fill(fill)
    .stroke(Stroke::new(1.3_f32, stroke_col))
    .corner_radius(10.0)
    .min_size(vec2(width, height));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
}

/// One selectable era card on the scenario screen. The whole card is the
/// button, with a large year, summary and a highlighted call to action.
fn era_card(ui: &mut egui::Ui, scenario: Scenario, w: f32, h: f32, bold_fam: &FontFamily) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let accent = scenario.accent();
    let accent_col = Color32::from_rgb(accent[0], accent[1], accent[2]);

    p.rect_filled(
        rect.translate(vec2(0.0, 7.0)),
        16.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 100),
    );
    p.rect_filled(
        rect,
        16.0,
        if hovered {
            Color32::from_rgb(19, 35, 57)
        } else {
            Color32::from_rgb(12, 23, 39)
        },
    );
    p.rect_stroke(
        rect,
        16.0,
        Stroke::new(
            if hovered { 2.0_f32 } else { 1.2_f32 },
            if hovered { accent_col } else { BORDER },
        ),
        StrokeKind::Inside,
    );

    let pad = 22.0;
    let left = rect.left() + pad;
    let right = rect.right() - pad;

    // Small era badge in the top-right corner.
    let badge_galley = p.layout_no_wrap(
        scenario.badge().to_string(),
        FontId::new(10.5, bold_fam.clone()),
        accent_col,
    );
    let badge_w = badge_galley.size().x + 18.0;
    let badge_h = badge_galley.size().y + 8.0;
    let badge_rect = Rect::from_min_size(
        pos2(right - badge_w, rect.top() + pad + 4.0),
        vec2(badge_w, badge_h),
    );
    p.rect_filled(
        badge_rect,
        10.0,
        Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 28),
    );
    p.rect_stroke(
        badge_rect,
        10.0,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 160),
        ),
        StrokeKind::Inside,
    );
    p.galley(badge_rect.min + vec2(9.0, 4.0), badge_galley, accent_col);

    let year_galley = p.layout_no_wrap(
        scenario.label().to_string(),
        FontId::new(46.0, bold_fam.clone()),
        accent_col,
    );
    let mut y = rect.top() + pad;
    let year_h = year_galley.size().y;
    p.galley(pos2(left, y), year_galley, accent_col);
    y += year_h + 2.0;

    let title_galley = p.layout_no_wrap(
        scenario.title().to_string(),
        FontId::new(20.0, bold_fam.clone()),
        TEXT,
    );
    let title_h = title_galley.size().y;
    p.galley(pos2(left, y), title_galley, TEXT);
    y += title_h + 2.0;

    let date_galley = p.layout_no_wrap(
        scenario.date_label().to_string(),
        FontId::proportional(12.5),
        TEXT_DIM,
    );
    let date_h = date_galley.size().y;
    p.galley(pos2(left, y), date_galley, TEXT_DIM);
    y += date_h + 12.0;

    p.line_segment(
        [pos2(left, y), pos2(right, y)],
        Stroke::new(1.0_f32, BORDER),
    );
    y += 13.0;

    let desc_col = Color32::from_rgb(198, 212, 228);
    let desc_galley = p.layout(
        scenario.description().to_string(),
        FontId::proportional(13.0),
        desc_col,
        w - 2.0 * pad,
    );
    p.galley(pos2(left, y), desc_galley, desc_col);

    let btn_rect = Rect::from_min_size(
        pos2(left, rect.bottom() - pad - 42.0),
        vec2(right - left, 42.0),
    );
    let (btn_fill, btn_text) = if hovered {
        (accent_col, Color32::from_rgb(14, 20, 28))
    } else {
        (Color32::from_rgb(22, 39, 63), accent_col)
    };
    p.rect_filled(btn_rect, 9.0, btn_fill);
    p.rect_stroke(
        btn_rect,
        9.0,
        Stroke::new(
            1.1_f32,
            Color32::from_rgba_unmultiplied(
                accent[0],
                accent[1],
                accent[2],
                if hovered { 255 } else { 175 },
            ),
        ),
        StrokeKind::Inside,
    );
    p.text(
        btn_rect.center(),
        Align2::CENTER_CENTER,
        "Начать игру  >",
        FontId::new(14.5, bold_fam.clone()),
        btn_text,
    );

    let clicked = resp.clicked();
    resp.on_hover_text(format!("Начать игру: {}", scenario.title()));
    clicked
}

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
        let terrain = Terrain::generate(&game.data);
        let mut renderer = MapRenderer::new(&game.data);
        renderer.rebuild_full(&game.data, &game.owner, &game.countries);
        let tex = ctx.load_texture("europe_map", renderer.image(), TextureOptions::LINEAR);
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
            terrain,
            tex: Some(tex),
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

    fn switch_scenario(&mut self, scenario: Scenario) {
        if self.game.scenario == scenario {
            return;
        }
        self.game.switch_scenario(scenario);
        self.reset_play_session();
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

    /// Paint the current map as a dark, full-window backdrop for the menus.
    fn paint_menu_backdrop(&self, painter: &egui::Painter, rect: Rect, overlay_alpha: u8) {
        painter.rect_filled(rect, 0.0, Color32::from_rgb(5, 10, 19));
        if let Some(tex) = &self.tex {
            let map_aspect = self.game.data.aspect;
            let rect_aspect = (rect.width() / rect.height().max(1.0)).max(0.1);
            let uv = if rect_aspect > map_aspect {
                let visible = map_aspect / rect_aspect;
                Rect::from_min_max(
                    pos2((1.0 - visible) * 0.5, 0.0),
                    pos2((1.0 + visible) * 0.5, 1.0),
                )
            } else {
                let visible = rect_aspect / map_aspect;
                Rect::from_min_max(
                    pos2(0.0, (1.0 - visible) * 0.5),
                    pos2(1.0, (1.0 + visible) * 0.5),
                )
            };
            painter.image(
                tex.id(),
                rect,
                uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, 165),
            );
        }
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(5, 10, 19, overlay_alpha),
        );
    }

    fn show_main_menu(&mut self, ctx: &egui::Context) {
        let mut want_continue = false;
        let mut want_play = false;
        let mut want_quit = false;
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 180);
            let k = (rect.width() / 1440.0).clamp(0.72, 1.18);
            let btn_w = 330.0 * k;
            let btn_h = 54.0 * k;
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.16).max(26.0));
                ui.label(
                    RichText::new("ИСТОРИЧЕСКАЯ СТРАТЕГИЯ")
                        .size(12.0 * k)
                        .color(ACCENT2),
                );
                ui.add_space(2.0);
                ui.label(self.rich_bold("БОГ ЕВРОПЫ", 68.0 * k, ACCENT));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(
                        "Перекроите границы, разожгите войны и решите, какой будет Европа",
                    )
                    .size(15.0 * k)
                    .color(TEXT),
                );
                ui.add_space(36.0 * k);
                if self.game_started {
                    let resp = menu_button(ui, "ПРОДОЛЖИТЬ", btn_w, btn_h, true, &self.bold_fam)
                        .on_hover_text("Вернуться к текущей партии");
                    if resp.clicked() {
                        want_continue = true;
                    }
                    ui.add_space(10.0);
                    let resp = menu_button(
                        ui,
                        "ВЫБРАТЬ ЭПОХУ",
                        btn_w,
                        btn_h * 0.82,
                        false,
                        &self.bold_fam,
                    )
                    .on_hover_text("Начать новую партию");
                    if resp.clicked() {
                        want_play = true;
                    }
                } else {
                    let resp = menu_button(ui, "ИГРАТЬ", btn_w, btn_h, true, &self.bold_fam)
                        .on_hover_text("Выбрать эпоху и начать");
                    if resp.clicked() {
                        want_play = true;
                    }
                }
                ui.add_space(10.0);
                let resp = menu_button(ui, "ВЫХОД", btn_w, btn_h * 0.78, false, &self.bold_fam);
                if resp.clicked() {
                    want_quit = true;
                }
                if !self.game_started {
                    ui.add_space(26.0 * k);
                    ui.label(
                        RichText::new(
                            "Войны, революции, солдаты и передел границ — всё на одной карте",
                        )
                        .size(11.5)
                        .color(TEXT_DIM),
                    );
                }
            });
        });
        if want_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if want_continue {
            self.continue_game();
        } else if want_play {
            self.screen = Screen::EraSelect;
        }
    }

    fn show_era_select(&mut self, ctx: &egui::Context) {
        let mut chosen: Option<Scenario> = None;
        let mut back = false;
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 205);
            let k = (rect.width() / 1440.0).clamp(0.72, 1.18);
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.075).max(18.0));
                ui.label(self.rich_bold("ВЫБЕРИТЕ ЭПОХУ", 40.0 * k, TEXT));
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Каждая эпоха — своя карта Европы, страны, границы и войны")
                        .size(14.0 * k)
                        .color(TEXT_DIM),
                );
                ui.add_space(22.0 * k);
            });

            let gap = 26.0;
            let side = 34.0;
            let card_w = ((rect.width() - 2.0 * side - gap) * 0.5).clamp(300.0, 430.0);
            let card_h = (rect.height() * 0.50).clamp(300.0, 390.0);
            let total_w = card_w * 2.0 + gap;
            let left = ((rect.width() - total_w) * 0.5).max(12.0);
            ui.horizontal(|ui| {
                ui.add_space(left);
                if era_card(ui, Scenario::Europe1939, card_w, card_h, &self.bold_fam) {
                    chosen = Some(Scenario::Europe1939);
                }
                ui.add_space(gap);
                if era_card(ui, Scenario::Modern2022, card_w, card_h, &self.bold_fam) {
                    chosen = Some(Scenario::Modern2022);
                }
            });
            ui.add_space(18.0);
            ui.vertical_centered(|ui| {
                let resp = menu_button(ui, "< НАЗАД", 190.0 * k, 44.0, false, &self.bold_fam);
                if resp.clicked() {
                    back = true;
                }
            });
        });
        if let Some(scenario) = chosen {
            self.start_new_game(scenario);
        } else if back || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.screen = Screen::MainMenu;
        }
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

    fn front_key(fronts: &[crate::game::FrontView]) -> u64 {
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
            self.cancel_action();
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

    // ---------------------------------------------------------------------
    // Top bar
    // ---------------------------------------------------------------------
    fn show_top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let title = ui
                .add(
                    egui::Label::new(
                        RichText::new("БОГ ЕВРОПЫ")
                            .size(18.0)
                            .color(ACCENT)
                            .family(self.bold_fam.clone()),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_text("Вернуться в главное меню (M)");
            if title.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter().line_segment(
                    [
                        pos2(title.rect.left(), title.rect.bottom()),
                        pos2(title.rect.right(), title.rect.bottom()),
                    ],
                    Stroke::new(1.0_f32, ACCENT),
                );
            }
            if title.clicked() {
                self.open_main_menu();
            }
            ui.add_space(4.0);
            ui.separator();
            for tool in [
                Tool::Cursor,
                Tool::Assign,
                Tool::NewCountry,
                Tool::War,
                Tool::Peace,
            ] {
                let active = self.tool == tool;
                let text_color = if active {
                    Color32::from_rgb(18, 22, 30)
                } else {
                    TEXT
                };
                let btn = egui::Button::new(
                    RichText::new(tool.label())
                        .size(13.5)
                        .color(text_color)
                        .family(self.bold_fam.clone()),
                )
                .fill(if active {
                    ACCENT
                } else {
                    Color32::from_rgb(22, 36, 56)
                })
                .stroke(Stroke::new(1.0_f32, if active { ACCENT } else { BORDER }))
                .corner_radius(6.0);
                let resp = ui.add(btn).on_hover_text(tool.tip());
                if resp.clicked() {
                    self.set_tool(tool);
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(self.game.date_string())
                        .size(13.0)
                        .color(if self.paused { ACCENT } else { TEXT_DIM }),
                )
                .on_hover_text(format!("День {}", self.game.day));
                ui.add_space(4.0);
                for (idx, label) in [(3usize, "8×"), (2, "4×"), (1, "2×"), (0, "1×")] {
                    let active = self.speed_idx == idx && !self.paused;
                    let col = if active {
                        Color32::from_rgb(16, 24, 34)
                    } else if self.paused {
                        Color32::from_rgb(104, 122, 144)
                    } else {
                        TEXT
                    };
                    let btn = egui::Button::new(RichText::new(label).size(12.5).color(col))
                        .fill(if active {
                            ACCENT2
                        } else {
                            Color32::from_rgb(22, 36, 56)
                        })
                        .stroke(Stroke::new(1.0_f32, if active { ACCENT2 } else { BORDER }))
                        .corner_radius(5.0)
                        .min_size(vec2(36.0, 0.0));
                    if ui.add(btn).clicked() {
                        self.speed_idx = idx;
                        self.paused = false;
                    }
                }
                let pause_label = if self.paused {
                    "> Пуск"
                } else {
                    "Пауза"
                };
                let pause_btn = egui::Button::new(
                    RichText::new(pause_label)
                        .size(if self.paused { 14.0 } else { 13.0 })
                        .color(if self.paused {
                            Color32::from_rgb(22, 24, 28)
                        } else {
                            TEXT
                        })
                        .family(self.bold_fam.clone()),
                )
                .fill(if self.paused {
                    ACCENT
                } else {
                    Color32::from_rgb(22, 36, 56)
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if self.paused {
                        Color32::from_rgb(255, 232, 170)
                    } else {
                        BORDER
                    },
                ))
                .corner_radius(6.0)
                .min_size(vec2(72.0, 0.0));
                if ui
                    .add(pause_btn)
                    .on_hover_text("Пробел — пуск / пауза")
                    .clicked()
                {
                    self.paused = !self.paused;
                }
                if self.paused {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(58, 44, 17))
                        .stroke(Stroke::new(1.0_f32, ACCENT))
                        .corner_radius(5.0)
                        .inner_margin(egui::Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.label(self.rich_bold("ПАУЗА", 12.0, ACCENT));
                        });
                }
                ui.separator();
            });
        });
    }

    // ---------------------------------------------------------------------
    // Left panel: countries list
    // ---------------------------------------------------------------------
    fn show_left(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(self.rich_bold("ГОСУДАРСТВА", 12.5, ACCENT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let alive = self.game.countries.iter().filter(|c| c.alive).count();
                ui.label(
                    RichText::new(format!("{} / {}", alive, self.game.countries.len()))
                        .size(11.5)
                        .color(TEXT_DIM),
                );
            });
        });
        ui.add_space(2.0);
        let compact = ui.available_width() < 210.0;
        ui.horizontal(|ui| {
            ui.label(self.rich_bold("СЦЕНАРИЙ", 10.5, TEXT_DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for sc in Scenario::ALL {
                    let active = self.game.scenario == sc;
                    let btn = egui::Button::new(
                        RichText::new(sc.label())
                            .size(11.5)
                            .color(if active {
                                Color32::from_rgb(20, 24, 30)
                            } else {
                                TEXT
                            })
                            .family(self.bold_fam.clone()),
                    )
                    .fill(if active {
                        ACCENT
                    } else {
                        Color32::from_rgb(22, 36, 56)
                    })
                    .stroke(Stroke::new(1.0_f32, if active { ACCENT } else { BORDER }))
                    .corner_radius(5.0)
                    .min_size(vec2(44.0, 0.0));
                    if ui
                        .add(btn)
                        .on_hover_text(format!(
                            "{} · {}",
                            sc.title(),
                            if sc == Scenario::Europe1939 {
                                "1 сентября 1939, Европа уже в войне"
                            } else {
                                "современная Европа без войн"
                            }
                        ))
                        .clicked()
                    {
                        self.switch_scenario(sc);
                    }
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let ai_label = if compact {
                "ИИ-войны"
            } else {
                "ИИ: редкие войны"
            };
            ui.checkbox(
                &mut self.game.ai_wars,
                RichText::new(ai_label).size(11.5).color(TEXT_DIM),
            )
            .on_hover_text("Соседние страны изредка начинают войны, которые идут по границам");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Сброс").size(11.0).color(TEXT_DIM))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(5.0),
                    )
                    .on_hover_text("Сбросить карту к исходному состоянию")
                    .clicked()
                {
                    self.game.reset();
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
                    self.rendered_version = 0;
                    self.rendered_front_key = 0;
                    self.rename_for = None;
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        let bold = self.bold_fam.clone();
        let game = &self.game;
        let selected_country = self.selected_country;
        let paint_target = self.paint_target;
        let assign_tool = self.tool == Tool::Assign;

        let mut clicked_country: Option<usize> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let w = ui.available_width();
                let mut ids: Vec<usize> = (0..game.countries.len()).collect();
                ids.sort_by(|&a, &b| {
                    let ca = &game.countries[a];
                    let cb = &game.countries[b];
                    cb.alive
                        .cmp(&ca.alive)
                        .then_with(|| cb.alive.cmp(&ca.alive))
                        .then_with(|| game.owned[b].len().cmp(&game.owned[a].len()))
                        .then_with(|| ca.name.cmp(&cb.name))
                });
                for cid in ids {
                    let c = &game.countries[cid];
                    let n = game.owned[cid].len();
                    let army = c.army.round() as i64;
                    let alive = c.alive;
                    let at_war = alive && game.wars.keys().any(|&(a, b)| a == cid || b == cid);
                    let col = if alive {
                        Color32::from_rgb(c.color[0], c.color[1], c.color[2])
                    } else {
                        Color32::from_rgb(70, 80, 94)
                    };
                    let name = c.name.clone();
                    let sub = if alive {
                        format!("{} · {} обл. · {}", c.ideology.short_label(), n, army)
                    } else {
                        "уничтожено".to_string()
                    };
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, 41.0), Sense::click());
                    let p = ui.painter_at(rect);
                    let selected = selected_country == Some(cid);
                    let is_target = assign_tool && paint_target == Some(cid);
                    let hovered = resp.hovered();
                    if selected || hovered || is_target {
                        let bg = if selected {
                            Color32::from_rgb(31, 53, 82)
                        } else if is_target {
                            Color32::from_rgb(40, 46, 42)
                        } else {
                            Color32::from_rgb(22, 37, 58)
                        };
                        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 6.0, bg);
                    }
                    if is_target {
                        p.rect_stroke(
                            rect.shrink2(vec2(0.0, 1.0)),
                            6.0,
                            Stroke::new(1.6_f32, ACCENT),
                            StrokeKind::Inside,
                        );
                    }
                    p.rect_filled(
                        Rect::from_min_size(rect.min + vec2(8.0, 9.0), vec2(10.0, 22.0)),
                        3.0,
                        col,
                    );
                    p.text(
                        rect.min + vec2(26.0, 4.0),
                        Align2::LEFT_TOP,
                        &name,
                        FontId::new(13.0, bold.clone()),
                        if alive { TEXT } else { TEXT_DIM },
                    );
                    p.text(
                        rect.min + vec2(26.0, 21.0),
                        Align2::LEFT_TOP,
                        &sub,
                        FontId::proportional(10.5),
                        TEXT_DIM,
                    );
                    if at_war {
                        p.circle_filled(pos2(rect.right() - 14.0, rect.center().y), 4.0, RED);
                    }
                    if resp.clicked() {
                        clicked_country = Some(cid);
                    }
                    // text is clipped to rect because painter_at clips to rect
                    ui.add_space(1.0);
                }
            });

        if let Some(cid) = clicked_country {
            self.selected_country = Some(cid);
            self.selected_region = None;
            self.paint_target = Some(cid);
            self.rename_for = None;
        }
    }

    // ---------------------------------------------------------------------
    // Right panel: context
    // ---------------------------------------------------------------------
    fn show_right(&mut self, ui: &mut egui::Ui) {
        if self.rename_for != self.selected_country {
            self.rename_for = self.selected_country;
            self.rename_buf = self
                .selected_country
                .and_then(|cid| self.game.countries.get(cid))
                .map(|c| c.name.clone())
                .unwrap_or_default();
        }
        let selected_region = self.selected_region;
        let selected_country = self.selected_country;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(rid) = selected_region {
                    self.region_panel(ui, rid);
                } else if let Some(cid) = selected_country {
                    if cid < self.game.countries.len() {
                        self.country_panel(ui, cid);
                    } else {
                        self.overview_panel(ui);
                    }
                } else {
                    self.overview_panel(ui);
                }
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(4.0);
                self.chronicle(ui);
            });
    }

    fn section_title(&self, ui: &mut egui::Ui, text: &str) {
        ui.add_space(4.0);
        ui.label(self.rich_bold(text, 11.5, TEXT_DIM));
        ui.add_space(1.0);
    }

    fn region_panel(&mut self, ui: &mut egui::Ui, rid: usize) {
        let region = self.game.data.regions[rid].clone();
        let owner = self.game.owner[rid];
        ui.label(self.rich_bold("ОБЛАСТЬ", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.label(self.rich_bold(region.name.clone(), 20.0, TEXT));
        ui.add_space(4.0);

        if let Some(cid) = owner {
            let (name, color) = {
                let c = &self.game.countries[cid];
                (
                    c.name.clone(),
                    Color32::from_rgb(c.color[0], c.color[1], c.color[2]),
                )
            };
            let owner_ideology = self.game.countries[cid].ideology;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("■").size(15.0).color(color));
                ui.label(RichText::new(name).size(14.0).color(TEXT));
                ui.label(
                    RichText::new(format!("· {}", owner_ideology.short_label()))
                        .size(12.0)
                        .color(ideology_color(owner_ideology)),
                );
            });
            let is_cap = self.game.countries[cid].capital == Some(rid);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Ценность области: {}", region.value))
                        .size(12.0)
                        .color(TEXT_DIM),
                );
                if is_cap {
                    ui.label(RichText::new("· столица").size(12.0).color(ACCENT));
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Соседних областей: {}",
                        self.game.data.adj[rid].len()
                    ))
                    .size(12.0)
                    .color(TEXT_DIM),
                );
            });
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Открыть государство").size(12.5))
                        .fill(ROW_BG)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .corner_radius(6.0),
                )
                .clicked()
            {
                self.selected_region = None;
                self.selected_country = Some(cid);
                self.rename_for = None;
            }
        } else {
            ui.label(RichText::new("Ничья земля").size(14.0).color(TEXT_DIM));
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "БОГ-РЕЖИМ");

        if ui
            .add_sized(
                [ui.available_width(), 30.0],
                egui::Button::new(RichText::new("Сделать независимой").size(13.0).color(TEXT))
                    .fill(Color32::from_rgb(30, 50, 78))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 96, 140)))
                    .corner_radius(6.0),
            )
            .on_hover_text("Провозгласить новое государство из этой области")
            .clicked()
        {
            if let Some(cid) = self.game.new_country_from_region(rid) {
                self.selected_region = None;
                self.selected_country = Some(cid);
                self.paint_target = Some(cid);
                self.rename_for = None;
                self.tool = Tool::Cursor;
            }
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Отдать государству:")
                .size(12.0)
                .color(TEXT_DIM),
        );
        ui.add_space(2.0);
        let mut ids: Vec<usize> = (0..self.game.countries.len())
            .filter(|&c| Some(c) != owner)
            .collect();
        ids.sort_by(|&a, &b| {
            let ca = &self.game.countries[a];
            let cb = &self.game.countries[b];
            cb.alive.cmp(&ca.alive).then_with(|| ca.name.cmp(&cb.name))
        });
        let selected_text = "Выбрать страну…";
        let mut choice: Option<usize> = None;
        egui::ComboBox::from_id_salt("region_assign_combo")
            .selected_text(RichText::new(selected_text).size(13.0))
            .width(ui.available_width())
            .height(280.0)
            .show_ui(ui, |ui| {
                for cid in ids {
                    let c = &self.game.countries[cid];
                    let col = if c.alive {
                        Color32::from_rgb(c.color[0], c.color[1], c.color[2])
                    } else {
                        Color32::from_rgb(90, 98, 110)
                    };
                    let label = if c.alive {
                        c.name.clone()
                    } else {
                        format!("{} (возродить)", c.name)
                    };
                    let text = RichText::new(format!("■ {}", label)).size(12.5).color(col);
                    if ui.selectable_label(false, text).clicked() {
                        choice = Some(cid);
                    }
                }
            });
        if let Some(t) = choice {
            if self.game.assign_region(rid, t) {
                self.selected_country = Some(t);
                self.rename_for = None;
            }
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new("Совет: в режиме «Земли» можно закрашивать области подряд, просто ведя мышью по карте.")
                .size(11.0)
                .color(TEXT_DIM),
        );
    }

    fn country_panel(&mut self, ui: &mut egui::Ui, cid: usize) {
        let c = self.game.countries[cid].clone();
        let col = Color32::from_rgb(c.color[0], c.color[1], c.color[2]);
        let n = self.game.region_count(cid);
        let tv = self.game.total_value(cid);
        let max_army = self.game.max_army(cid);
        let wars: Vec<(usize, usize)> = self
            .game
            .wars
            .keys()
            .copied()
            .filter(|&(a, b)| a == cid || b == cid)
            .collect();

        ui.label(self.rich_bold("ГОСУДАРСТВО", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("■").size(17.0).color(col));
            ui.label(self.rich_bold(c.name.clone(), 19.0, if c.alive { TEXT } else { TEXT_DIM }));
        });
        ui.add_space(4.0);

        if !c.alive {
            ui.label(
                RichText::new(
                    "Государство уничтожено. Дайте ему хотя бы одну область, чтобы возродить.",
                )
                .size(12.0)
                .color(TEXT_DIM),
            );
            ui.add_space(6.0);
            if ui
                .add_sized(
                    [ui.available_width(), 30.0],
                    egui::Button::new(
                        RichText::new("Возродить: выбрать земли")
                            .size(13.0)
                            .color(TEXT),
                    )
                    .fill(Color32::from_rgb(30, 50, 78))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(60, 96, 140)))
                    .corner_radius(6.0),
                )
                .clicked()
            {
                self.paint_target = Some(cid);
                self.tool = Tool::Assign;
                self.selected_region = None;
            }
        }

        egui::Grid::new("country_stats")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Областей").size(12.5).color(TEXT_DIM));
                ui.label(RichText::new(format!("{}", n)).size(12.5).color(TEXT));
                ui.end_row();
                ui.label(RichText::new("Ценность земель").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!("{}", tv.round() as i64))
                        .size(12.5)
                        .color(TEXT),
                );
                ui.end_row();
                ui.label(RichText::new("Армия").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        c.army.round() as i64,
                        max_army.round() as i64
                    ))
                    .size(12.5)
                    .color(TEXT),
                );
                ui.end_row();
                ui.label(RichText::new("Прирост").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!("+{:.1} армии в день", self.game.army_growth(cid)))
                        .size(12.5)
                        .color(GREEN),
                );
                ui.end_row();
                ui.label(RichText::new("Идеология").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(c.ideology.label())
                        .size(12.5)
                        .color(ideology_color(c.ideology)),
                );
                ui.end_row();
                ui.label(RichText::new("Столица").size(12.5).color(TEXT_DIM));
                let cap_name = if !c.capital_name.is_empty() {
                    c.capital_name.clone()
                } else {
                    c.capital
                        .and_then(|r| self.game.data.regions.get(r))
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| "—".to_string())
                };
                ui.label(RichText::new(cap_name).size(12.5).color(TEXT));
                ui.end_row();
            });

        if c.alive {
            let frac = if max_army > 0.0 {
                (c.army / max_army).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            ui.add_space(3.0);
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_height(6.0)
                    .fill(Color32::from_rgb(78, 150, 230)),
            );
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "ИДЕОЛОГИЯ · ВОЛЯ БОГА");
        let current_ideology = c.ideology;
        let ideology_col = ideology_color(current_ideology);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("■").size(14.0).color(ideology_col));
            ui.label(self.rich_bold(current_ideology.label(), 14.0, ideology_col));
        });
        ui.label(
            RichText::new(current_ideology.description())
                .size(11.5)
                .color(TEXT_DIM),
        );
        ui.add_space(3.0);
        let mut ideology_choice: Option<Ideology> = None;
        egui::ComboBox::from_id_salt(("ideology_combo", cid))
            .selected_text(
                RichText::new(format!("Сменить: {}", current_ideology.short_label()))
                    .size(12.5)
                    .color(TEXT),
            )
            .width(ui.available_width())
            .height(250.0)
            .show_ui(ui, |ui| {
                for ideology in Ideology::ALL {
                    let label = RichText::new(format!("■ {}", ideology.label()))
                        .size(12.0)
                        .color(ideology_color(ideology));
                    if ui
                        .selectable_label(ideology == current_ideology, label)
                        .on_hover_text(ideology.description())
                        .clicked()
                    {
                        ideology_choice = Some(ideology);
                    }
                }
            });
        if let Some(ideology) = ideology_choice {
            self.game.set_ideology(cid, ideology);
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "АРМИЯ · ДАР БОГА");
        ui.horizontal_wrapped(|ui| {
            for (label, delta) in [("+50", 50.0), ("+200", 200.0), ("-50", -50.0)] {
                let enabled = c.alive;
                let btn = egui::Button::new(RichText::new(label).size(12.5))
                    .fill(ROW_BG)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(5.0);
                if ui.add_enabled(enabled, btn).clicked() {
                    self.game.grant_army(cid, delta);
                }
            }
            let btn = egui::Button::new(RichText::new("Обнулить").size(12.5))
                .fill(ROW_BG)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(5.0);
            if ui.add_enabled(c.alive, btn).clicked() {
                let cur = self.game.countries[cid].army;
                self.game.grant_army(cid, -cur);
            }
        });

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "ДИПЛОМАТИЯ");
        let mut peace_with: Option<usize> = None;
        if wars.is_empty() {
            ui.label(
                RichText::new("Ни с кем не воюет")
                    .size(12.0)
                    .color(TEXT_DIM),
            );
        } else {
            for (a, b) in &wars {
                let other = if *a == cid { *b } else { *a };
                if other >= self.game.countries.len() {
                    continue;
                }
                let (oname, ocol) = {
                    let oc = &self.game.countries[other];
                    (
                        oc.name.clone(),
                        Color32::from_rgb(oc.color[0], oc.color[1], oc.color[2]),
                    )
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new("■").size(13.0).color(ocol));
                    ui.label(
                        RichText::new(format!("война с {}", oname))
                            .size(12.5)
                            .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Мир").size(11.5).color(GREEN))
                                    .fill(Color32::from_rgb(22, 44, 34))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 104, 78)))
                                    .corner_radius(5.0),
                            )
                            .clicked()
                        {
                            peace_with = Some(other);
                        }
                    });
                });
            }
        }
        if let Some(other) = peace_with {
            self.game.make_peace(cid, other);
        }

        if c.alive {
            ui.add_space(4.0);
            let mut targets: Vec<usize> = (0..self.game.countries.len())
                .filter(|&o| {
                    o != cid
                        && self.game.countries[o].alive
                        && !self.game.is_at_war(cid, o)
                        && self.game.has_contact(cid, o)
                })
                .collect();
            targets.sort_by(|&a, &b| {
                self.game.countries[a]
                    .name
                    .cmp(&self.game.countries[b].name)
            });
            let mut war_target: Option<usize> = None;
            egui::ComboBox::from_id_salt(("war_combo", cid))
                .selected_text(RichText::new("Объявить войну…").size(12.5))
                .width(ui.available_width())
                .height(260.0)
                .show_ui(ui, |ui| {
                    for t in targets {
                        let tc = &self.game.countries[t];
                        let col = Color32::from_rgb(tc.color[0], tc.color[1], tc.color[2]);
                        let text = RichText::new(format!("■ {}", tc.name))
                            .size(12.5)
                            .color(col);
                        if ui.selectable_label(false, text).clicked() {
                            war_target = Some(t);
                        }
                    }
                });
            if let Some(t) = war_target {
                self.game.declare_war(cid, t);
            }
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "УПРАВЛЕНИЕ");
        if c.alive
            && ui
                .add_sized(
                    [ui.available_width(), 30.0],
                    egui::Button::new(
                        RichText::new("Присвоить земли этой стране")
                            .size(13.0)
                            .color(ACCENT),
                    )
                    .fill(Color32::from_rgb(34, 46, 44))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(104, 96, 54)))
                    .corner_radius(6.0),
                )
                .on_hover_text("Включит режим «Земли»: кликайте по областям на карте")
                .clicked()
        {
            self.paint_target = Some(cid);
            self.selected_region = None;
            self.tool = Tool::Assign;
            self.pending_country = None;
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Название:").size(12.0).color(TEXT_DIM));
        ui.add_space(2.0);
        let mut buf = std::mem::take(&mut self.rename_buf);
        let mut apply = false;
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut buf)
                .desired_width((ui.available_width() - 72.0).max(80.0))
                .font(FontId::proportional(13.0))
                .text_color(TEXT)
                .margin(egui::Margin::symmetric(8, 5));
            let resp = ui.add(edit);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                apply = true;
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("ОК").size(12.5))
                        .fill(ROW_BG)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .corner_radius(5.0),
                )
                .clicked()
            {
                apply = true;
            }
        });
        if apply && self.game.rename_country(cid, &buf) {
            self.rename_buf = buf.trim().to_string();
        } else {
            self.rename_buf = buf;
        }
    }

    fn overview_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(self.rich_bold("ВЛАСТЬ БОГА", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.label(self.rich_bold("Европа в ваших руках", 19.0, TEXT));
        ui.add_space(4.0);
        ui.label(
            RichText::new("Выберите область или страну на карте, чтобы творить историю. А можете просто наблюдать, как державы воюют сами.")
                .size(12.5)
                .color(TEXT_DIM),
        );
        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "АКТИВНЫЕ ВОЙНЫ");
        let wars: Vec<(usize, usize)> = self.game.wars.keys().copied().collect();
        if wars.is_empty() {
            ui.label(RichText::new("В Европе мир").size(12.0).color(TEXT_DIM));
        } else {
            let mut peace: Option<(usize, usize)> = None;
            for (a, b) in wars {
                let na = self.game.countries[a].name.clone();
                let nb = self.game.countries[b].name.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{}  —  {}", na, nb))
                            .size(12.0)
                            .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Мир").size(11.0).color(GREEN))
                                    .fill(Color32::from_rgb(22, 44, 34))
                                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(52, 104, 78)))
                                    .corner_radius(5.0),
                            )
                            .clicked()
                        {
                            peace = Some((a, b));
                        }
                    });
                });
            }
            if let Some((a, b)) = peace {
                self.game.make_peace(a, b);
            }
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "КАК ИГРАТЬ");
        for line in [
            "Клик по области — выбрать её и посмотреть владельца.",
            "«Земли» — выберите страну слева и закрашивайте области кликом или перетаскиванием.",
            "«Война» / «Мир» — кликните по области первой страны, затем второй.",
            "Фронты идут по границам, а морские десанты высаживаются с кораблей.",
            "«Новая страна» — провозгласить независимость области.",
            "Идеологию страны можно сменить в её панели справа; сами страны тоже меняют её со временем.",
            "Колесо — масштаб (приблизьте карту до рельефа: станут видны поля, горы, холмы и овраги); перетаскивание, ПКМ или СКМ — сдвиг карты.",
            "Во время войны приблизьте карту к рельефу — на фронтах появятся точки солдат: атакующие бегут в чужую область, пока не перебьют её защитников и не захватят её.",
            "Пробел — пуск / пауза, M — главное меню, Esc — отмена, R — сбросить вид, 1–5 — инструменты.",
        ] {
            ui.label(
                RichText::new(format!("• {}", line))
                    .size(12.0)
                    .color(TEXT_DIM),
            );
        }
    }

    fn chronicle(&mut self, ui: &mut egui::Ui) {
        ui.label(self.rich_bold("ХРОНИКА", 11.5, ACCENT));
        ui.add_space(2.0);
        let events: Vec<(u32, EventKind, String)> = self
            .game
            .events
            .iter()
            .rev()
            .take(10)
            .map(|e| (e.day, e.kind, e.text.clone()))
            .collect();
        if events.is_empty() {
            ui.label(
                RichText::new("Пока ничего не произошло.")
                    .size(12.0)
                    .color(TEXT_DIM),
            );
            return;
        }
        for (day, kind, text) in events {
            let color = match kind {
                EventKind::War => RED,
                EventKind::Peace => GREEN,
                EventKind::Capture => ACCENT2,
                EventKind::NewCountry => ACCENT,
                EventKind::Death => Color32::from_rgb(180, 140, 140),
                EventKind::Ideology => Color32::from_rgb(198, 154, 255),
                EventKind::Info => TEXT_DIM,
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("д.{}", day))
                        .size(10.5)
                        .color(Color32::from_rgb(96, 114, 136)),
                );
                ui.label(RichText::new(text).size(11.5).color(color));
            });
        }
    }

    // ---------------------------------------------------------------------
    // Map
    // ---------------------------------------------------------------------
    fn paint_at(&mut self, pos: Pos2, xf: &Xf) {
        let w = xf.screen_to_world(pos);
        let Some(rid) = region_at(&self.game.data, w[0], w[1]) else {
            return;
        };
        if self.last_painted == Some(rid) {
            return;
        }
        self.last_painted = Some(rid);
        if self.paint_target.is_none() {
            self.paint_target = self.game.owner[rid];
            self.selected_country = self.paint_target;
            self.rename_for = None;
        }
        let Some(target) = self.paint_target else {
            return;
        };
        if self.game.owner[rid] == Some(target) {
            self.selected_region = Some(rid);
            self.selected_country = Some(target);
            return;
        }
        if self.game.assign_region(rid, target) {
            self.selected_region = Some(rid);
            self.selected_country = Some(target);
            self.rename_for = None;
        }
    }

    fn primary_click(&mut self, pos: Pos2, xf: &Xf) {
        let w = xf.screen_to_world(pos);
        let hit = region_at(&self.game.data, w[0], w[1]);
        match self.tool {
            Tool::Cursor => {
                if let Some(rid) = hit {
                    self.selected_region = Some(rid);
                    self.selected_country = self.game.owner[rid];
                    self.rename_for = None;
                } else {
                    self.selected_region = None;
                    self.selected_country = None;
                    self.rename_for = None;
                }
            }
            Tool::Assign => {
                self.last_painted = None;
                self.paint_at(pos, xf);
            }
            Tool::NewCountry => {
                if let Some(rid) = hit {
                    if let Some(cid) = self.game.new_country_from_region(rid) {
                        self.selected_region = None;
                        self.selected_country = Some(cid);
                        self.paint_target = Some(cid);
                        self.rename_for = None;
                        self.tool = Tool::Cursor;
                    }
                }
            }
            Tool::War | Tool::Peace => {
                let Some(rid) = hit else { return };
                let Some(cid) = self.game.owner[rid] else {
                    return;
                };
                if !self.game.alive(cid) {
                    return;
                }
                let Some(first) = self.pending_country else {
                    self.pending_country = Some(cid);
                    self.selected_country = Some(cid);
                    self.rename_for = None;
                    return;
                };
                if first == cid {
                    self.game
                        .log(EventKind::Info, "Нужно выбрать другую страну".to_string());
                    return;
                }
                self.pending_country = None;
                if self.tool == Tool::War {
                    if !self.game.has_contact(first, cid) {
                        self.game.log(
                            EventKind::Info,
                            "У этих стран нет общей границы или морского пути".to_string(),
                        );
                    } else if self.game.declare_war(first, cid) {
                        self.selected_country = Some(cid);
                        self.tool = Tool::Cursor;
                    } else {
                        self.game
                            .log(EventKind::Info, "Эти страны уже воюют".to_string());
                    }
                } else if self.game.make_peace(first, cid) {
                    self.selected_country = Some(cid);
                    self.tool = Tool::Cursor;
                } else {
                    self.game
                        .log(EventKind::Info, "Эти страны не воюют".to_string());
                }
                self.rename_for = None;
            }
        }
    }

    fn hint_text(&self) -> String {
        match self.tool {
            Tool::Cursor => {
                "Клик — выбрать область · Колесо — масштаб (рельеф и поля проявляются при приближении) · Перетаскивание — сдвиг карты · H — только карта"
                    .to_string()
            }
            Tool::Assign => match self.paint_target {
                Some(cid) if cid < self.game.countries.len() => format!(
                    "Земли → {} · кликайте или ведите по областям · ПКМ — отмена",
                    self.game.countries[cid].name
                ),
                _ => {
                    "Земли: выберите страну в списке слева (или кликните по её области)".to_string()
                }
            },
            Tool::NewCountry => {
                "Новая страна: кликните по области, чтобы провозгласить независимость".to_string()
            }
            Tool::War => match self.pending_country {
                Some(a) if a < self.game.countries.len() => format!(
                    "Война: {} → выберите вторую страну (ПКМ — отмена)",
                    self.game.countries[a].name
                ),
                _ => "Война: выберите первую страну (кликните по её области)".to_string(),
            },
            Tool::Peace => match self.pending_country {
                Some(a) if a < self.game.countries.len() => format!(
                    "Мир: {} → выберите вторую страну (ПКМ — отмена)",
                    self.game.countries[a].name
                ),
                _ => "Мир: выберите первую страну (кликните по её области)".to_string(),
            },
        }
    }

    fn owns_world_point(&self, cid: usize, p: [f32; 2]) -> bool {
        region_at(&self.game.data, p[0], p[1])
            .map_or(false, |rid| self.game.owner[rid] == Some(cid))
    }

    /// Pick a label anchor that is always on the country's current territory.
    fn country_label_pos(&self, cid: usize, owned: &[usize]) -> [f32; 2] {
        if cid < self.game.data.countries.len() {
            let lp = self.game.data.countries[cid].label;
            if self.owns_world_point(cid, lp) {
                return lp;
            }
        }
        let cnt = owned.len().max(1) as f32;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        for &rid in owned {
            let l = self.game.data.regions[rid].label;
            x += l[0];
            y += l[1];
        }
        let avg = [x / cnt, y / cnt];
        if self.owns_world_point(cid, avg) {
            return avg;
        }
        owned
            .iter()
            .copied()
            .max_by_key(|&rid| self.game.data.regions[rid].value)
            .map(|rid| self.game.data.regions[rid].label)
            .unwrap_or(avg)
    }

    fn draw_region_outline(
        painter: &egui::Painter,
        xf: &Xf,
        region: &RegionDef,
        color: Color32,
        width: f32,
        clip: Rect,
    ) {
        // Quick off-screen check.
        let b = region.bbox;
        let min = xf.world_to_screen([b[0], b[1]]);
        let max = xf.world_to_screen([b[2], b[3]]);
        if !Rect::from_min_max(min, max).intersects(clip) {
            return;
        }
        let stroke = Stroke::new(width, color);
        for poly in &region.polys {
            if poly.len() < 3 {
                continue;
            }
            let pts: Vec<Pos2> = poly.iter().map(|p| xf.world_to_screen(*p)).collect();
            painter.add(Shape::line(pts, stroke));
        }
    }

    fn show_map(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        self.last_map_rect = rect;
        let painter = ui.painter_at(rect);

        // Background.
        painter.rect_filled(rect, 0.0, Color32::from_rgb(5, 10, 19));

        // Clamp view and compute transform for input handling.
        self.clamp_pan(rect);

        // ---- Input --------------------------------------------------------
        let (
            latest_pos,
            hover_pos,
            scroll_y,
            zoom_delta,
            primary_pressed,
            secondary_pressed,
            middle_pressed,
        ) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.hover_pos(),
                i.smooth_scroll_delta.y,
                i.zoom_delta(),
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_pressed(PointerButton::Secondary),
                i.pointer.button_pressed(PointerButton::Middle),
            )
        });

        // Zoom with the wheel / pinch when hovering the map.
        if let Some(hp) = hover_pos {
            if rect.contains(hp) {
                let mut factor = zoom_delta;
                if scroll_y.abs() > 0.01 {
                    factor *= (scroll_y * 0.0016).exp();
                }
                if (factor - 1.0).abs() > 0.001 {
                    self.zoom_at(rect, hp, factor);
                }
            }
        }

        // Start a drag/click/paint.
        if self.drag.is_none() {
            let pressed = if primary_pressed {
                Some(PointerButton::Primary)
            } else if secondary_pressed {
                Some(PointerButton::Secondary)
            } else if middle_pressed {
                Some(PointerButton::Middle)
            } else {
                None
            };
            if let (Some(btn), Some(pos)) = (pressed, latest_pos) {
                if rect.contains(pos) {
                    let painting = btn == PointerButton::Primary && self.tool == Tool::Assign;
                    self.drag = Some(PointerDrag {
                        button: btn,
                        start: pos,
                        last: pos,
                        moved: false,
                        painting,
                    });
                    self.last_painted = None;
                    if painting {
                        let xf_now = self.compute_xf(rect);
                        self.paint_at(pos, &xf_now);
                    }
                }
            }
        }

        // Continue / finish drag.
        if let Some(mut d) = self.drag.take() {
            let down = ctx.input(|i| i.pointer.button_down(d.button));
            let cur = latest_pos.unwrap_or(d.last);
            if d.painting {
                if cur != d.last && rect.contains(cur) {
                    let xf_now = self.compute_xf(rect);
                    self.paint_at(cur, &xf_now);
                }
                d.last = cur;
            } else {
                let delta = cur - d.last;
                if delta.length_sq() > 0.0 {
                    if (cur - d.start).length() > 4.0 {
                        d.moved = true;
                    }
                    if d.moved {
                        let allow_pan =
                            d.button != PointerButton::Primary || self.tool != Tool::Assign;
                        if allow_pan {
                            self.view_pan += delta;
                            self.clamp_pan(rect);
                        }
                    }
                }
                d.last = cur;
            }
            if down {
                self.drag = Some(d);
            } else {
                let released = ctx.input(|i| i.pointer.button_released(d.button));
                if !d.painting && !d.moved && released {
                    let click_pos = cur;
                    if d.button == PointerButton::Primary {
                        let xf_now = self.compute_xf(rect);
                        if rect.contains(click_pos) {
                            self.primary_click(click_pos, &xf_now);
                        }
                    } else if d.button == PointerButton::Secondary {
                        self.cancel_action();
                    }
                }
                self.drag = None;
                self.last_painted = None;
            }
        }

        // Recompute transform after any pan/zoom so the map itself never lags
        // one frame behind the input and its overlays.
        let xf = self.compute_xf(rect);

        // Draw baked map, zoom-dependent terrain detail, front overlays and
        // the coastline overlay. All share the same world-aligned rectangle.
        let dest = xf.map_rect(self.game.data.aspect);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let Some(tex) = &self.tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        self.terrain
            .paint(&painter, xf.origin, xf.scale, rect, self.view_zoom);
        if let Some(tex) = &self.front_tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        if let Some(tex) = &self.coast_tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        paint_soldiers(
            &painter,
            &xf,
            &self.game.soldiers,
            &self.game.countries,
            rect,
            self.view_zoom,
            self.accum,
        );

        // Hover detection.
        let hovering_drag_pan = self.drag.as_ref().map_or(false, |d| d.moved && !d.painting);
        self.hovered_region = if hovering_drag_pan {
            None
        } else {
            hover_pos.filter(|p| rect.contains(*p)).and_then(|p| {
                let w = xf.screen_to_world(p);
                region_at(&self.game.data, w[0], w[1])
            })
        };

        // Cursor icon.
        if hover_pos.map_or(false, |p| rect.contains(p)) {
            let icon = if self.drag.as_ref().map_or(false, |d| d.moved && !d.painting) {
                CursorIcon::Grabbing
            } else if self.tool == Tool::Cursor {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Crosshair
            };
            ctx.set_cursor_icon(icon);
        }

        // Clean map mode: leave only the rendered map, without labels, markers
        // or other overlays.
        if self.map_only {
            return;
        }

        // ---- Overlays -----------------------------------------------------
        // Pending war/peace country highlight.
        if let Some(pc) = self.pending_country {
            if pc < self.game.countries.len() {
                let col = Color32::from_rgba_unmultiplied(255, 110, 110, 220);
                let owned = &self.game.owned[pc];
                for &rid in owned {
                    Self::draw_region_outline(
                        &painter,
                        &xf,
                        &self.game.data.regions[rid],
                        col,
                        2.0,
                        rect,
                    );
                }
            }
        }
        // Selected country highlight.
        if let Some(sc) = self.selected_country {
            if sc < self.game.countries.len() && self.game.countries[sc].alive {
                let col = Color32::from_rgba_unmultiplied(255, 214, 108, 175);
                let owned = &self.game.owned[sc];
                for &rid in owned {
                    Self::draw_region_outline(
                        &painter,
                        &xf,
                        &self.game.data.regions[rid],
                        col,
                        1.7,
                        rect,
                    );
                }
            }
        }
        // Pending assign target country is outlined when different from selection.
        if self.tool == Tool::Assign {
            if let Some(t) = self.paint_target {
                if Some(t) != self.selected_country && t < self.game.countries.len() {
                    let col = Color32::from_rgba_unmultiplied(255, 214, 108, 120);
                    for &rid in &self.game.owned[t] {
                        Self::draw_region_outline(
                            &painter,
                            &xf,
                            &self.game.data.regions[rid],
                            col,
                            1.4,
                            rect,
                        );
                    }
                }
            }
        }
        // Hovered region subtle outline.
        if let Some(hr) = self.hovered_region {
            if Some(hr) != self.selected_region {
                Self::draw_region_outline(
                    &painter,
                    &xf,
                    &self.game.data.regions[hr],
                    Color32::from_rgba_unmultiplied(255, 255, 255, 110),
                    1.4,
                    rect,
                );
            }
        }
        // Selected region.
        if let Some(sr) = self.selected_region {
            Self::draw_region_outline(
                &painter,
                &xf,
                &self.game.data.regions[sr],
                Color32::from_rgba_unmultiplied(255, 224, 130, 255),
                2.6,
                rect,
            );
        }

        // Capture flashes.
        let now = self.start.elapsed().as_secs_f64();
        for f in &self.flashes {
            let age = (now - f.start) as f32;
            let t = (1.0 - age / 0.9).clamp(0.0, 1.0);
            if t <= 0.0 {
                continue;
            }
            let a = (t * t * 255.0) as u8;
            let col = Color32::from_rgba_unmultiplied(f.color[0], f.color[1], f.color[2], a);
            let glow = Color32::from_rgba_unmultiplied(f.color[0], f.color[1], f.color[2], a / 4);
            let region = &self.game.data.regions[f.region];
            Self::draw_region_outline(&painter, &xf, region, glow, 8.0 * t + 2.0, rect);
            Self::draw_region_outline(&painter, &xf, region, col, 2.2 + 2.0 * t, rect);
        }

        // Battle progress bars.
        let bar_col = |cid: usize| -> Color32 {
            if let Some(c) = self.game.countries.get(cid) {
                Color32::from_rgb(c.color[0], c.color[1], c.color[2])
            } else {
                Color32::WHITE
            }
        };
        for war in self.game.wars.values() {
            if let Some(f) = &war.front {
                if f.progress > 0.01 {
                    Self::draw_front_bar(
                        &painter,
                        &xf,
                        &self.game.data.regions[f.target],
                        f.progress,
                        bar_col(f.attacker),
                    );
                }
            }
        }

        // Ships of naval fronts: small boats crossing the water between the
        // attacker's coast and the invaded region.
        for ship in &self.game.ships {
            let a = xf.world_to_screen(ship.from);
            let b = xf.world_to_screen(ship.to);
            let col = bar_col(ship.owner);
            painter.line_segment(
                [a, b],
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 55),
                ),
            );
            let p = a + (b - a) * ship.t.clamp(0.0, 1.0);
            let mut dir = (b - a).normalized();
            if ship.dir < 0.0 {
                dir = -dir;
            }
            let perp = vec2(-dir.y, dir.x);
            let hull = vec![
                p + dir * 7.0,
                p - dir * 4.0 + perp * 3.6,
                p - dir * 2.2,
                p - dir * 4.0 - perp * 3.6,
            ];
            painter.add(Shape::convex_polygon(
                hull,
                col,
                Stroke::new(1.0_f32, Color32::from_rgb(6, 12, 20)),
            ));
            painter.line_segment(
                [p - dir * 1.0, p + dir * 3.5],
                Stroke::new(1.4_f32, Color32::from_rgb(245, 248, 255)),
            );
        }

        // Country labels.
        let zoom = self.view_zoom;
        let label_size = 12.0 + 0.35 * (zoom - 1.0).min(5.0);
        let cap_r = 3.3 + 0.55 * (zoom - 1.0).min(4.0);
        let cap_font_size = 10.5 + 0.4 * (zoom - 1.0).min(4.0);
        let in_bounds = |r: Rect| {
            r.left() >= rect.left() + 4.0
                && r.right() <= rect.right() - 4.0
                && r.top() >= rect.top() + 4.0
                && r.bottom() <= rect.bottom() - 4.0
        };

        // Reserve screen space for capital markers before placing country names.
        let mut capital_boxes: Vec<Rect> = Vec::new();
        for cid in 0..self.game.countries.len() {
            let c = &self.game.countries[cid];
            if !c.alive || c.capital.is_none() {
                continue;
            }
            let Some(pos) = c.capital_pos else { continue };
            let sp = xf.world_to_screen(pos);
            if !rect.contains(sp) {
                continue;
            }
            let selected = self.selected_country == Some(cid);
            let r = if selected { cap_r + 1.2 } else { cap_r };
            let half = r + 2.4;
            capital_boxes.push(Rect::from_center_size(sp, vec2(half * 2.0, half * 2.0)));
        }

        let mut occupied: Vec<Rect> = Vec::new();
        for cid in 0..self.game.countries.len() {
            let c = &self.game.countries[cid];
            if !c.alive {
                continue;
            }
            let owned = &self.game.owned[cid];
            let n = owned.len();
            if n == 0 {
                continue;
            }
            let selected = self.selected_country == Some(cid);
            let font_size = if n >= 12 {
                label_size + 1.5
            } else {
                label_size
            };
            let galley = self.cached_galley(&painter, 0, &c.name, font_size, None);
            let tw = galley.size().x;
            let th = galley.size().y;

            // Screen-space bounding box of all owned regions.
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for &rid in owned {
                let b = self.game.data.regions[rid].bbox;
                let p0 = xf.world_to_screen([b[0], b[1]]);
                let p1 = xf.world_to_screen([b[2], b[3]]);
                min_x = min_x.min(p0.x);
                min_y = min_y.min(p0.y);
                max_x = max_x.max(p1.x);
                max_y = max_y.max(p1.y);
            }
            let bw = max_x - min_x;
            let bh = max_y - min_y;
            // Hide labels that do not fit their territory unless zoomed or selected.
            if !selected {
                if n < 3 && zoom < 2.2 {
                    continue;
                }
                if bw < tw * 0.82 || bh < th * 1.35 {
                    continue;
                }
            }

            let pos = self.country_label_pos(cid, owned);
            let sp = xf.world_to_screen(pos);
            if !rect.shrink(8.0).contains(sp) {
                continue;
            }
            let size = galley.size();
            // Try the anchor first, then shift away from capital markers and
            // already placed labels so the text stays readable.
            let clear_y = th * 0.5 + cap_r + 9.0;
            let clear_x = tw * 0.5 + cap_r + 7.0;
            let candidates = [
                sp,
                sp + vec2(0.0, -clear_y),
                sp + vec2(0.0, clear_y),
                sp + vec2(-clear_x, 0.0),
                sp + vec2(clear_x, 0.0),
                sp + vec2(0.0, -2.0 * clear_y),
                sp + vec2(0.0, 2.0 * clear_y),
                sp + vec2(-clear_x, -clear_y),
                sp + vec2(clear_x, -clear_y),
                sp + vec2(-clear_x, clear_y),
                sp + vec2(clear_x, clear_y),
            ];
            let mut chosen = None;
            for center in candidates.iter().copied() {
                let rr = Rect::from_min_size(center - size * 0.5, size);
                if !in_bounds(rr) {
                    continue;
                }
                if capital_boxes.iter().any(|cb| cb.intersects(rr)) {
                    continue;
                }
                if occupied.iter().any(|o| o.expand(1.5).intersects(rr)) {
                    continue;
                }
                chosen = Some(rr);
                break;
            }
            if chosen.is_none() {
                // Prefer overlapping another label over covering a capital marker.
                for center in candidates.iter().copied() {
                    let rr = Rect::from_min_size(center - size * 0.5, size);
                    if !in_bounds(rr) {
                        continue;
                    }
                    if capital_boxes.iter().any(|cb| cb.intersects(rr)) {
                        continue;
                    }
                    chosen = Some(rr);
                    break;
                }
            }
            let fallback = Rect::from_min_size(sp - size * 0.5, size);
            let gpos = chosen.unwrap_or(fallback).min;
            painter.galley(
                gpos + vec2(1.2, 1.2),
                galley.clone(),
                Color32::from_rgba_unmultiplied(4, 8, 14, 200),
            );
            let txt_col = if selected {
                Color32::from_rgb(255, 236, 170)
            } else {
                Color32::from_rgba_unmultiplied(248, 250, 253, 235)
            };
            painter.galley(gpos, galley, txt_col);
            occupied.push(Rect::from_min_size(gpos, size).expand(2.5));
        }

        // Capital markers and labels.
        let mut capitals: Vec<usize> = (0..self.game.countries.len())
            .filter(|&cid| {
                self.game.countries[cid].alive && self.game.countries[cid].capital.is_some()
            })
            .collect();
        capitals.sort_by(|&a, &b| {
            let sa = (Some(a) == self.selected_country) as u8;
            let sb = (Some(b) == self.selected_country) as u8;
            sb.cmp(&sa)
                .then_with(|| self.game.owned[b].len().cmp(&self.game.owned[a].len()))
        });

        // Markers first, so every living capital is visible even if its label is hidden.
        for &cid in &capitals {
            let c = &self.game.countries[cid];
            let Some(pos) = c.capital_pos else { continue };
            let sp = xf.world_to_screen(pos);
            if !rect.contains(sp) {
                continue;
            }
            let selected = self.selected_country == Some(cid);
            let r = if selected { cap_r + 1.2 } else { cap_r };
            painter.circle_filled(sp, r + 1.7, Color32::from_rgba_unmultiplied(4, 8, 14, 235));
            painter.circle_filled(
                sp,
                r,
                if selected {
                    ACCENT
                } else {
                    Color32::from_rgb(255, 226, 142)
                },
            );
            painter.circle_filled(sp, (r * 0.38).max(1.0), Color32::from_rgb(32, 25, 12));
        }

        // Capital names with collision avoidance and a compact dark pill for contrast.
        for &cid in &capitals {
            let c = &self.game.countries[cid];
            let Some(pos) = c.capital_pos else { continue };
            let sp = xf.world_to_screen(pos);
            if !rect.contains(sp) {
                continue;
            }
            let name = if !c.capital_name.is_empty() {
                c.capital_name.clone()
            } else {
                c.capital
                    .and_then(|rid| self.game.data.regions.get(rid))
                    .map(|r| r.name.clone())
                    .unwrap_or_default()
            };
            if name.is_empty() {
                continue;
            }
            let selected = self.selected_country == Some(cid);
            let text_col = if selected {
                ACCENT
            } else {
                Color32::from_rgb(255, 242, 212)
            };
            let galley = self.cached_galley(&painter, 1, &name, cap_font_size, None);
            let pad = vec2(5.0, 2.0);
            let size = galley.size() + pad * 2.0;
            let r = if selected { cap_r + 1.9 } else { cap_r + 1.7 };
            let candidates = [
                pos2(sp.x + r + 3.0, sp.y - size.y * 0.5),
                pos2(sp.x - r - 3.0 - size.x, sp.y - size.y * 0.5),
                pos2(sp.x - size.x * 0.5, sp.y + r + 3.0),
                pos2(sp.x - size.x * 0.5, sp.y - r - 3.0 - size.y),
            ];
            let mut chosen = None;
            for tl in candidates {
                let rr = Rect::from_min_size(tl, size);
                if !in_bounds(rr) {
                    continue;
                }
                if occupied.iter().all(|o| !o.expand(1.5).intersects(rr)) {
                    chosen = Some(rr);
                    break;
                }
            }
            if chosen.is_none() && selected {
                let mut tl = candidates[0];
                tl.x = tl.x.clamp(
                    rect.left() + 4.0,
                    (rect.right() - 4.0 - size.x).max(rect.left() + 4.0),
                );
                tl.y = tl.y.clamp(
                    rect.top() + 4.0,
                    (rect.bottom() - 4.0 - size.y).max(rect.top() + 4.0),
                );
                chosen = Some(Rect::from_min_size(tl, size));
            }
            let Some(lr) = chosen else { continue };
            occupied.push(lr.expand(1.5));
            painter.rect_filled(lr, 4.0, Color32::from_rgba_unmultiplied(7, 13, 24, 205));
            painter.rect_stroke(
                lr,
                4.0,
                Stroke::new(
                    0.9_f32,
                    if selected {
                        Color32::from_rgba_unmultiplied(255, 201, 92, 185)
                    } else {
                        Color32::from_rgba_unmultiplied(128, 146, 170, 110)
                    },
                ),
                StrokeKind::Inside,
            );
            painter.galley(lr.min + pad, galley, text_col);
        }

        // Hint pill at the top of the map.
        let hint_bottom = {
            let hint = self.hint_text();
            let wrap = (rect.width() - 44.0).max(80.0);
            let galley = self.cached_galley(&painter, 2, &hint, 13.0, Some(wrap));
            let w = (galley.size().x + 28.0).min(rect.width() - 12.0);
            let h = galley.size().y + 14.0;
            let radius = (h * 0.5).min(18.0);
            let pill = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + 10.0 + h * 0.5),
                vec2(w, h),
            );
            painter.rect_filled(
                pill,
                radius,
                Color32::from_rgba_unmultiplied(8, 15, 26, 220),
            );
            painter.rect_stroke(
                pill,
                radius,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(74, 112, 158, 120)),
                StrokeKind::Inside,
            );
            let gpos = pill.center() - galley.size() * 0.5;
            painter.galley(gpos, galley, TEXT);
            pill.bottom()
        };

        // Prominent pause banner so a frozen simulation never looks like a
        // hung game, especially since every scenario opens paused.
        if self.paused {
            let title = self.cached_galley(&painter, 1, "ПАУЗА", 21.0, None);
            let sub = self.cached_galley(
                &painter,
                2,
                "нажмите Пробел или «Пуск», чтобы продолжить",
                12.0,
                None,
            );
            let pad_x = 24.0;
            let pad_y = 9.0;
            let gap = 1.0;
            let w = title.size().x.max(sub.size().x) + pad_x * 2.0;
            let h = title.size().y + sub.size().y + gap + pad_y * 2.0;
            let top = (hint_bottom + 10.0).min(rect.bottom() - h - 8.0);
            let pill = Rect::from_min_size(
                pos2((rect.center().x - w * 0.5).max(rect.left() + 6.0), top),
                vec2(w, h),
            );
            painter.rect_filled(
                pill.translate(vec2(0.0, 3.0)).expand(1.0),
                12.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 130),
            );
            painter.rect_filled(pill, 12.0, Color32::from_rgba_unmultiplied(48, 36, 12, 242));
            painter.rect_stroke(pill, 12.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
            let tx = pill.center().x - title.size().x * 0.5;
            let ty = pill.top() + pad_y;
            painter.galley(pos2(tx, ty), title.clone(), ACCENT);
            let sx = pill.center().x - sub.size().x * 0.5;
            painter.galley(pos2(sx, ty + title.size().y + gap), sub.clone(), TEXT);
        }

        // Hover tooltip.
        if let (Some(hr), Some(hp)) = (self.hovered_region, hover_pos) {
            if self.drag.as_ref().map_or(true, |d| !d.moved) {
                let r = &self.game.data.regions[hr];
                let owner = self.game.owner[hr];
                let cost = self.game.capture_cost(hr, false).round() as i64;
                let defense = self.game.region_defense(hr).round() as i64;
                let line2 = match owner {
                    Some(cid) => format!(
                        "{}  ·  ценность {}  ·  захват {}  ·  оборона {}",
                        self.game.countries[cid].name, r.value, cost, defense
                    ),
                    None => format!(
                        "Ничья земля  ·  ценность {}  ·  захват {}  ·  оборона {}",
                        r.value, cost, defense
                    ),
                };
                let g1 = self.cached_galley(&painter, 0, &r.name, 13.5, None);
                let g2 = self.cached_galley(&painter, 2, &line2, 11.5, None);
                let w = g1.size().x.max(g2.size().x) + 22.0;
                let h = g1.size().y + g2.size().y + 16.0;
                let mut tl = hp + vec2(16.0, 18.0);
                if tl.x + w > rect.right() - 6.0 {
                    tl.x = hp.x - w - 10.0;
                }
                if tl.y + h > rect.bottom() - 6.0 {
                    tl.y = hp.y - h - 10.0;
                }
                if tl.x < rect.left() + 6.0 {
                    tl.x = rect.left() + 6.0;
                }
                if tl.y < rect.top() + 6.0 {
                    tl.y = rect.top() + 6.0;
                }
                let rr = Rect::from_min_size(tl, vec2(w, h));
                painter.rect_filled(rr, 7.0, Color32::from_rgba_unmultiplied(12, 21, 35, 246));
                painter.rect_stroke(
                    rr,
                    7.0,
                    Stroke::new(1.0_f32, Color32::from_rgb(54, 80, 114)),
                    StrokeKind::Inside,
                );
                let accent = owner
                    .and_then(|cid| self.game.countries.get(cid))
                    .map(|c| Color32::from_rgb(c.color[0], c.color[1], c.color[2]))
                    .unwrap_or(Color32::from_rgb(110, 120, 134));
                painter.rect_filled(
                    Rect::from_min_size(rr.min + vec2(4.0, 6.0), vec2(3.0, h - 12.0)),
                    2.0,
                    accent,
                );
                let y2 = rr.min.y + 7.0 + g1.size().y + 1.0;
                painter.galley(rr.min + vec2(12.0, 7.0), g1, TEXT);
                painter.galley(pos2(rr.min.x + 12.0, y2), g2, TEXT_DIM);
            }
        }
    }

    fn draw_front_bar(
        painter: &egui::Painter,
        xf: &Xf,
        region: &RegionDef,
        progress: f32,
        color: Color32,
    ) {
        let p = xf.world_to_screen(region.label);
        let w = 34.0;
        let h = 6.0;
        let rect = Rect::from_center_size(p, vec2(w, h));
        painter.rect_filled(rect, 3.0, Color32::from_rgba_unmultiplied(6, 10, 18, 230));
        let fw = (w - 2.0) * progress.clamp(0.0, 1.0);
        if fw > 0.5 {
            let fill = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(fw, h - 2.0));
            painter.rect_filled(fill, 2.0, color);
        }
        painter.rect_stroke(
            rect,
            3.0,
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110)),
            StrokeKind::Inside,
        );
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

/// Unused trait import guard (keeps MapData referenced in signatures).
#[allow(dead_code)]
fn _map_data_type_guard(_d: &MapData) {}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, LayerId, RawInput};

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
    fn soldiers_render_only_at_terrain_zoom_and_are_viewport_culled() {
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
            "soldiers must stay hidden until the terrain relief zoom"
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
}
