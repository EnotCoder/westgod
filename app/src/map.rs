//! Map viewport: coordinate transform, input, raster tiles and labels.

use eframe::egui::{
    self, Color32, CursorIcon, PointerButton, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

use super::{ACCENT, App, MapTileKey, TEXT, TEXT_DIM, Tool};
use engine::data::{MapData, RegionDef, region_at};
use engine::render::{RASTER_TILE_PADDING, RASTER_TILE_PIXELS, render_tile};
use game::{Country, EventKind, Soldier, SoldierSide};

#[derive(Clone, Copy)]
pub(super) struct Xf {
    pub(super) origin: Pos2,
    pub(super) scale: f32,
}

impl Xf {
    pub(super) fn world_to_screen(&self, p: [f32; 2]) -> Pos2 {
        self.origin + vec2(p[0] * self.scale, p[1] * self.scale)
    }
    pub(super) fn screen_to_world(&self, p: Pos2) -> [f32; 2] {
        [
            (p.x - self.origin.x) / self.scale,
            (p.y - self.origin.y) / self.scale,
        ]
    }
    pub(super) fn map_rect(&self, aspect: f32) -> Rect {
        Rect::from_min_max(
            self.origin,
            self.origin + vec2(aspect * self.scale, self.scale),
        )
    }
}

pub(super) struct PointerDrag {
    pub(super) button: PointerButton,
    pub(super) start: Pos2,
    pub(super) last: Pos2,
    pub(super) moved: bool,
    pub(super) painting: bool,
}

pub(super) const SOLDIER_REVEAL_END: f32 = 2.45;
/// Switch to zoom-adaptive tiles before the base texture becomes visibly soft.
pub(super) const RASTER_TILE_ZOOM: f32 = 1.9;

/// Soldier dots stay hidden on the wide political map and fade in only once
/// the player zooms into the region.
pub(super) fn soldier_reveal(zoom: f32) -> f32 {
    if zoom < game::SOLDIER_MIN_ZOOM {
        return 0.0;
    }
    let t = ((zoom - game::SOLDIER_MIN_ZOOM) / (SOLDIER_REVEAL_END - game::SOLDIER_MIN_ZOOM))
        .clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Interpolated world position between the previous and current simulation
/// day. This keeps the dots running smoothly at 60 FPS on a fixed day step.
pub(super) fn soldier_position(s: &Soldier, day_fraction: f32) -> [f32; 2] {
    let t = day_fraction.clamp(0.0, 1.0);
    [
        s.prev_pos[0] + (s.pos[0] - s.prev_pos[0]) * t,
        s.prev_pos[1] + (s.pos[1] - s.prev_pos[1]) * t,
    ]
}

/// Paint the animated soldier dots in world space. `day_fraction` is the
/// progress toward the next simulation day, used to interpolate between the
/// previous and current positions at full frame rate.
pub(super) fn paint_soldiers(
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
    let base_r = 2.35 + 0.30 * (zoom - game::SOLDIER_MIN_ZOOM).clamp(0.0, 6.0);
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

impl App {
    fn paint_raster_tiles(
        &mut self,
        painter: &egui::Painter,
        ctx: &egui::Context,
        xf: &Xf,
        clip: Rect,
    ) {
        const BASE_TILE_WORLD_SIZE: f32 = 0.25;
        const MAX_CACHED_TILES: usize = 128;

        let tile_clip = clip.intersect(xf.map_rect(self.game.data.aspect));
        if tile_clip.width() <= 0.0 || tile_clip.height() <= 0.0 {
            return;
        }

        let pixels_per_world = xf.scale * ctx.pixels_per_point();
        let base_pixels_per_world = RASTER_TILE_PIXELS as f32 / BASE_TILE_WORLD_SIZE;
        let level = (pixels_per_world / base_pixels_per_world)
            .log2()
            .ceil()
            .clamp(0.0, 8.0) as u8;
        let world_size = BASE_TILE_WORLD_SIZE / 2.0_f32.powi(level as i32);
        let world_min = xf.screen_to_world(tile_clip.min);
        let world_max = xf.screen_to_world(tile_clip.max);
        let max_tile_x = (self.game.data.aspect / world_size).ceil() as i32 - 1;
        let max_tile_y = (1.0 / world_size).ceil() as i32 - 1;
        let x0 = ((world_min[0] / world_size).floor() as i32).max(0);
        let y0 = ((world_min[1] / world_size).floor() as i32).max(0);
        let x1 = ((world_max[0] / world_size).floor() as i32).min(max_tile_x);
        let y1 = ((world_max[1] / world_size).floor() as i32).min(max_tile_y);
        if x0 > x1 || y0 > y1 {
            return;
        }

        let mut visible = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                visible.push(MapTileKey { level, x, y });
            }
        }

        self.map_tile_clock = self.map_tile_clock.wrapping_add(1);
        let frame = self.map_tile_clock;
        let tile_painter = painter.with_clip_rect(tile_clip);
        for key in visible.iter().copied() {
            if let Some(tile) = self.map_tiles.get_mut(&key) {
                tile.last_used = frame;
                continue;
            }

            if self.map_tiles.len() >= MAX_CACHED_TILES {
                let oldest = self
                    .map_tiles
                    .iter()
                    .filter(|(candidate, _)| !visible.contains(candidate))
                    .min_by_key(|(_, tile)| tile.last_used)
                    .map(|(key, _)| *key);
                if let Some(oldest) = oldest {
                    self.map_tiles.remove(&oldest);
                }
            }

            let origin = [key.x as f32 * world_size, key.y as f32 * world_size];
            let image = render_tile(
                &self.game.data,
                &self.game.owner,
                &self.game.countries,
                origin,
                world_size,
                xf.scale,
            );
            let texture = ctx.load_texture(
                format!("map-tile-{}-{}-{}", key.level, key.x, key.y),
                image,
                egui::TextureOptions::LINEAR,
            );
            self.map_tiles.insert(
                key,
                super::CachedMapTile {
                    texture,
                    last_used: frame,
                },
            );
        }

        let padding_uv =
            RASTER_TILE_PADDING as f32 / (RASTER_TILE_PIXELS + 2 * RASTER_TILE_PADDING) as f32;
        let uv = Rect::from_min_max(
            pos2(padding_uv, padding_uv),
            pos2(1.0 - padding_uv, 1.0 - padding_uv),
        );
        for key in visible {
            if let Some(tile) = self.map_tiles.get(&key) {
                let origin = [key.x as f32 * world_size, key.y as f32 * world_size];
                let dest = Rect::from_min_max(
                    xf.world_to_screen(origin),
                    xf.world_to_screen([origin[0] + world_size, origin[1] + world_size]),
                );
                tile_painter.image(tile.texture.id(), dest, uv, Color32::WHITE);
            }
        }
    }

    pub(super) fn paint_at(&mut self, pos: Pos2, xf: &Xf) {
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

    pub(super) fn primary_click(&mut self, pos: Pos2, xf: &Xf) {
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

    fn owns_world_point(&self, cid: usize, p: [f32; 2]) -> bool {
        region_at(&self.game.data, p[0], p[1])
            .map_or(false, |rid| self.game.owner[rid] == Some(cid))
    }

    /// Pick a label anchor that is always on the country's current territory.
    pub(super) fn country_label_pos(&self, cid: usize, owned: &[usize]) -> [f32; 2] {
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

    pub(super) fn hint_text(&self) -> String {
        match self.tool {
            Tool::Cursor => {
                "Клик — выбрать область · Колесо — масштаб (резкие регионы и границы) · Перетаскивание — сдвиг карты · H — только карта"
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

    pub(super) fn paint_vector_lines(
        painter: &egui::Painter,
        lines: &[Vec<[f32; 2]>],
        xf: &Xf,
        clip: Rect,
        stroke: Stroke,
    ) {
        let min = xf.screen_to_world(clip.min);
        let max = xf.screen_to_world(clip.max);
        let margin = stroke.width / xf.scale + 0.003;
        let (wx0, wy0) = (min[0] - margin, min[1] - margin);
        let (wx1, wy1) = (max[0] + margin, max[1] + margin);
        Self::paint_vector_lines_in_bounds(painter, lines, xf, [wx0, wy0, wx1, wy1], stroke);
    }

    /// Draw viewport-culled polylines in screen space, given the visible world
    /// bounds `[x0, y0, x1, y1]` (including a stroke-width margin).
    fn paint_vector_lines_in_bounds(
        painter: &egui::Painter,
        lines: &[Vec<[f32; 2]>],
        xf: &Xf,
        [wx0, wy0, wx1, wy1]: [f32; 4],
        stroke: Stroke,
    ) {
        let mut chunk: Vec<Pos2> = Vec::new();
        for line in lines {
            for pair in line.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let visible = a[0].max(b[0]) >= wx0
                    && a[0].min(b[0]) <= wx1
                    && a[1].max(b[1]) >= wy0
                    && a[1].min(b[1]) <= wy1;
                if visible {
                    if chunk.is_empty() {
                        chunk.push(xf.world_to_screen(a));
                    }
                    chunk.push(xf.world_to_screen(b));
                } else if !chunk.is_empty() {
                    painter.add(Shape::line(std::mem::take(&mut chunk), stroke));
                }
            }
            if !chunk.is_empty() {
                painter.add(Shape::line(std::mem::take(&mut chunk), stroke));
            }
        }
    }

    pub(super) fn paint_vector_borders(
        painter: &egui::Painter,
        xf: &Xf,
        data: &MapData,
        owner: &[Option<usize>],
        clip: Rect,
    ) {
        let stroke = Stroke::new(2.4_f32, Color32::from_rgba_unmultiplied(6, 10, 18, 235));
        let min = xf.screen_to_world(clip.min);
        let max = xf.screen_to_world(clip.max);
        let margin = stroke.width / xf.scale + 0.003;
        let bounds = [
            min[0] - margin,
            min[1] - margin,
            max[0] + margin,
            max[1] + margin,
        ];
        for border in &data.borders {
            let b = border.bbox;
            if b[2] < bounds[0] || b[0] > bounds[2] || b[3] < bounds[1] || b[1] > bounds[3] {
                continue;
            }
            if owner[border.a] != owner[border.b] {
                Self::paint_vector_lines_in_bounds(painter, &border.lines, xf, bounds, stroke);
            }
        }
    }

    pub(super) fn draw_region_outline(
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
            let mut pts: Vec<Pos2> = poly.iter().map(|p| xf.world_to_screen(*p)).collect();
            pts.push(pts[0]);
            painter.add(Shape::line(pts, stroke));
        }
    }

    pub(super) fn show_map(&mut self, ui: &mut egui::Ui) {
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

        // Use the baked map at overview zoom and zoom-adaptive tiles up close.
        let dest = xf.map_rect(self.game.data.aspect);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if self.view_zoom >= RASTER_TILE_ZOOM {
            self.paint_raster_tiles(&painter, &ctx, &xf, rect);
            if let Some(tex) = &self.front_tex {
                painter.image(tex.id(), dest, uv, Color32::WHITE);
            }
        } else {
            if let Some(tex) = &self.tex {
                painter.image(tex.id(), dest, uv, Color32::WHITE);
            }
            if let Some(tex) = &self.front_tex {
                painter.image(tex.id(), dest, uv, Color32::WHITE);
            }
            Self::paint_vector_borders(&painter, &xf, &self.game.data, &self.game.owner, rect);
            Self::paint_vector_lines(
                &painter,
                &self.game.data.coast,
                &xf,
                rect,
                Stroke::new(2.3_f32, Color32::from_rgba_unmultiplied(5, 10, 18, 245)),
            );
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
            for f in &war.fronts {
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

    pub(super) fn draw_front_bar(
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
