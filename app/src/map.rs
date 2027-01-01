//! Map viewport: coordinate transform, input, pixel-art map and labels.

use eframe::egui::{
    self, Color32, CursorIcon, PointerButton, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2,
};

use super::{ACCENT, App, ArmyBrushScope, GREEN, RED, TEXT, TEXT_DIM, Tool};
use engine::data::{RegionDef, region_at};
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

/// Connected components of unowned (`owner == None`) regions using map adjacency.
/// Used to place one "Неизвестные земли" label per contiguous white area.
fn unknown_components(owner: &[Option<usize>], adj: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; owner.len()];
    let mut out = Vec::new();
    for start in 0..owner.len() {
        if owner[start].is_some() || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut comp = Vec::new();
        while let Some(rid) = stack.pop() {
            comp.push(rid);
            if let Some(nbs) = adj.get(rid) {
                for &nb in nbs {
                    if nb < owner.len() && owner[nb].is_none() && !seen[nb] {
                        seen[nb] = true;
                        stack.push(nb);
                    }
                }
            }
        }
        comp.sort_unstable();
        out.push(comp);
    }
    out
}

pub(super) struct PointerDrag {
    pub(super) button: PointerButton,
    pub(super) start: Pos2,
    pub(super) last: Pos2,
    pub(super) moved: bool,
    pub(super) painting: bool,
}

pub(super) const SOLDIER_REVEAL_END: f32 = 2.45;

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
            let outer = (base_r + 1.15) * 2.0;
            let inner = base_r * 2.0;
            painter.rect_filled(
                Rect::from_center_size(sp + vec2(0.9, 1.3), vec2(outer + 1.0, outer + 1.0)),
                0.0,
                shadow,
            );
            painter.rect_filled(Rect::from_center_size(sp, vec2(outer, outer)), 0.0, outline);
            painter.rect_filled(Rect::from_center_size(sp, vec2(inner, inner)), 0.0, fill);
            let hi = (base_r * 0.72).max(1.0);
            painter.rect_filled(
                Rect::from_center_size(sp + vec2(-base_r * 0.28, -base_r * 0.28), vec2(hi, hi)),
                0.0,
                highlight,
            );
        }
    }
}

impl App {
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
            // On unknown (unowned) land fall back to the already selected
            // country so clicking with the «Земли» tool claims it at once.
            self.paint_target = self.game.owner[rid].or(self.selected_country);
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

    /// «Армия» brush stroke over one region: raises or ruins its fortifications
    /// and/or military base. Never changes selection or ownership, and touches
    /// each region at most once per stroke via `last_painted`.
    pub(super) fn paint_army_at(&mut self, pos: Pos2, xf: &Xf, shift: bool) {
        let w = xf.screen_to_world(pos);
        let Some(rid) = region_at(&self.game.data, w[0], w[1]) else {
            return;
        };
        if self.last_painted == Some(rid) {
            return;
        }
        self.last_painted = Some(rid);
        let ruin = self.army_brush_ruin ^ shift;
        let d = if ruin {
            -self.army_brush_step
        } else {
            self.army_brush_step
        };
        match self.army_brush_scope {
            ArmyBrushScope::Both => self.game.adjust_region_mil(rid, d, d),
            ArmyBrushScope::Fort => self.game.adjust_region_mil(rid, d, 0.0),
            ArmyBrushScope::Recruit => self.game.adjust_region_mil(rid, 0.0, d),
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
            // Army brush paints on press/drag; a release without painting is a no-op.
            Tool::Army => {}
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
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut weight = 0.0f32;
        for &rid in owned {
            let r = &self.game.data.regions[rid];
            let w = r.area.max(1e-7);
            x += r.label[0] * w;
            y += r.label[1] * w;
            weight += w;
        }
        let avg = if weight > 0.0 {
            [x / weight, y / weight]
        } else {
            [0.5, 0.5]
        };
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
        let city_hint = if self.show_major_cities {
            "C — скрыть города"
        } else {
            "C — показать города"
        };
        match self.tool {
            Tool::Cursor => {
                format!(
                    "Клик — выбрать · Колесо — масштаб · Перетаскивание — сдвиг · H — чистая карта · 6 — кисть армии · {}",
                    city_hint
                )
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
            Tool::Army => format!(
                "Кисть армии: {} · {} · шаг {} · ЛКМ — красить · Shift/X — наоборот · ПКМ — сдвиг",
                if self.army_brush_ruin { "разорять" } else { "улучшать" },
                self.army_brush_scope.full_label(),
                self.army_brush_step as i32,
            ),
        }
    }

    /// Smooth vector outline for region hover/selection and capture flashes.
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
                    let painting = !self.map_only
                        && btn == PointerButton::Primary
                        && matches!(self.tool, Tool::Assign | Tool::Army);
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
                        if self.tool == Tool::Army {
                            let shift = ctx.input(|i| i.modifiers.shift);
                            self.paint_army_at(pos, &xf_now, shift);
                        } else {
                            self.paint_at(pos, &xf_now);
                        }
                    }
                }
            }
        }

        // Continue / finish drag.
        if let Some(mut d) = self.drag.take() {
            let down = ctx.input(|i| i.pointer.button_down(d.button));
            let cur = latest_pos.unwrap_or(d.last);
            if d.painting {
                if cur != d.last && rect.contains(cur) && !self.map_only {
                    let xf_now = self.compute_xf(rect);
                    if self.tool == Tool::Army {
                        let shift = ctx.input(|i| i.modifiers.shift);
                        self.paint_army_at(cur, &xf_now, shift);
                    } else {
                        self.paint_at(cur, &xf_now);
                    }
                }
                d.last = cur;
            } else {
                let delta = cur - d.last;
                if delta.length_sq() > 0.0 {
                    if (cur - d.start).length() > 4.0 {
                        d.moved = true;
                    }
                    if d.moved {
                        let allow_pan = d.button != PointerButton::Primary
                            || !matches!(self.tool, Tool::Assign | Tool::Army);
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
                    if !self.map_only {
                        if d.button == PointerButton::Primary {
                            let xf_now = self.compute_xf(rect);
                            if rect.contains(click_pos) {
                                self.primary_click(click_pos, &xf_now);
                            }
                        } else if d.button == PointerButton::Secondary && self.tool != Tool::Army {
                            self.cancel_action();
                        }
                    }
                }
                self.drag = None;
                self.last_painted = None;
            }
        }

        // Recompute transform after any pan/zoom so the map itself never lags
        // one frame behind the input and its overlays.
        let xf = self.compute_xf(rect);

        // Nearest-neighbor raster layers intentionally scale as crisp pixels.
        let dest = xf.map_rect(self.game.data.aspect);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        if let Some(tex) = &self.tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        if let Some(tex) = &self.front_tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        if let Some(tex) = &self.border_tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        if let Some(tex) = &self.coast_tex {
            painter.image(tex.id(), dest, uv, Color32::WHITE);
        }
        if !self.map_only {
            paint_soldiers(
                &painter,
                &xf,
                &self.game.soldiers,
                &self.game.countries,
                rect,
                self.view_zoom,
                self.accum,
            );
        }

        // Hover detection.
        let hovering_drag_pan = self.drag.as_ref().map_or(false, |d| d.moved && !d.painting);
        self.hovered_region = if hovering_drag_pan || self.map_only {
            None
        } else {
            hover_pos.filter(|p| rect.contains(*p)).and_then(|p| {
                let w = xf.screen_to_world(p);
                region_at(&self.game.data, w[0], w[1])
            })
        };

        // Cursor icon.
        if hover_pos.map_or(false, |p| rect.contains(p)) {
            let panning = self.drag.as_ref().map_or(false, |d| d.moved && !d.painting);
            let icon = if panning {
                CursorIcon::Grabbing
            } else if self.map_only {
                CursorIcon::Default
            } else if self.tool == Tool::Cursor {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Crosshair
            };
            ctx.set_cursor_icon(icon);
        }

        // Clean map mode (H) skips gameplay overlays below but keeps country
        // names, capital markers/names and unknown-land labels further down.
        if !self.map_only {
            self.draw_gameplay_overlays(&painter, &xf, rect);
        }

        self.draw_map_labels(&painter, &xf, rect, hover_pos);
    }

    fn draw_gameplay_overlays(&self, painter: &egui::Painter, xf: &Xf, rect: Rect) {
        // Pending war/peace country highlight (vector, unlike pixel country borders).
        if let Some(pc) = self.pending_country {
            if pc < self.game.countries.len() {
                let col = Color32::from_rgba_unmultiplied(255, 110, 110, 220);
                for &rid in &self.game.owned[pc] {
                    Self::draw_region_outline(
                        painter,
                        xf,
                        &self.game.data.regions[rid],
                        col,
                        2.4,
                        rect,
                    );
                }
            }
        }
        // Selected country highlight (vector, unlike pixel country borders).
        if let Some(sc) = self.selected_country {
            if sc < self.game.countries.len() && self.game.countries[sc].alive {
                let col = Color32::from_rgba_unmultiplied(255, 214, 108, 175);
                for &rid in &self.game.owned[sc] {
                    Self::draw_region_outline(
                        painter,
                        xf,
                        &self.game.data.regions[rid],
                        col,
                        2.2,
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
                            painter,
                            xf,
                            &self.game.data.regions[rid],
                            col,
                            1.8,
                            rect,
                        );
                    }
                }
            }
        }
        // Hovered region subtle outline (vector, unlike pixel country borders).
        if let Some(hr) = self.hovered_region {
            if Some(hr) != self.selected_region {
                Self::draw_region_outline(
                    painter,
                    xf,
                    &self.game.data.regions[hr],
                    Color32::from_rgba_unmultiplied(255, 255, 255, 130),
                    1.5,
                    rect,
                );
            }
        }
        // Army brush hover preview: green for improve, red for ruin.
        if self.tool == Tool::Army {
            if let Some(hr) = self.hovered_region {
                let shift = painter.ctx().input(|i| i.modifiers.shift);
                let col = if self.army_brush_ruin ^ shift {
                    Color32::from_rgba_unmultiplied(255, 96, 96, 235)
                } else {
                    Color32::from_rgba_unmultiplied(110, 240, 150, 235)
                };
                Self::draw_region_outline(
                    painter,
                    xf,
                    &self.game.data.regions[hr],
                    col,
                    2.4,
                    rect,
                );
            }
        }
        // Selected region (vector, unlike pixel country borders).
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
            Self::draw_region_outline(painter, xf, region, glow, 8.0 * t + 2.0, rect);
            Self::draw_region_outline(painter, xf, region, col, 2.2 + 2.0 * t, rect);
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
                        painter,
                        xf,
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

    }

    fn draw_map_labels(
        &self,
        painter: &egui::Painter,
        xf: &Xf,
        rect: Rect,
        hover_pos: Option<Pos2>,
    ) {
        let zoom = self.view_zoom;
        // Country labels.
        let label_size = 12.0 + 0.35 * (zoom - 1.0).min(5.0);
        let cap_r = 3.3 + 0.55 * (zoom - 1.0).min(4.0);
        let cap_font_size = 10.5 + 0.4 * (zoom - 1.0).min(4.0);
        let in_bounds = |r: Rect| {
            r.left() >= rect.left() + 4.0
                && r.right() <= rect.right() - 4.0
                && r.top() >= rect.top() + 4.0
                && r.bottom() <= rect.bottom() - 4.0
        };

        // Major (non-capital) cities: visible at moderate zoom, less prominent than capitals.
        let mut major_cities: Vec<(usize, [f32; 2], String)> = Vec::new();
        if self.show_major_cities {
            for (rid, reg) in self.game.data.regions.iter().enumerate() {
                let Some(owner) = self.game.owner[rid] else { continue; };
                if Some(rid) == self.game.countries.get(owner).and_then(|c| c.capital) {
                    continue;
                }
                // "Big cities" heuristic: high-value regions are the major population/economic centers.
                if reg.value < 5 {
                    continue;
                }
                if reg.name.is_empty() {
                    continue;
                }
                major_cities.push((owner, reg.label, reg.name.clone()));
            }
            major_cities.sort_by(|a, b| b.2.len().cmp(&a.2.len()).then_with(|| a.2.cmp(&b.2)));
        }
        let show_city_labels = self.show_major_cities && zoom >= 1.35;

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
            let selected = !self.map_only && self.selected_country == Some(cid);
            let r = if selected { cap_r + 1.2 } else { cap_r };
            let half = r + 2.4;
            capital_boxes.push(Rect::from_center_size(sp, vec2(half * 2.0, half * 2.0)));
        }
        // Reserve major city marker boxes too (smaller).
        for &(_, pos, _) in &major_cities {
            let sp = xf.world_to_screen(pos);
            if !rect.contains(sp) {
                continue;
            }
            capital_boxes.push(Rect::from_center_size(sp, vec2(7.0, 7.0)));
        }

        let mut occupied: Vec<Rect> = Vec::new();
        for cid in 0..self.game.countries.len() {
            let c = &self.game.countries[cid];
            if !c.alive {
                continue;
            }
            let owned = &self.game.owned[cid];
            if owned.is_empty() {
                continue;
            }
            let territory = self.game.territory_units(cid);
            let selected = !self.map_only && self.selected_country == Some(cid);
            let font_size = if territory >= 12.0 {
                label_size + 1.5
            } else {
                label_size
            };
            let galley = self.cached_galley(painter, 0, &c.name, font_size, None);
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
                if territory < 3.0 && zoom < 2.2 {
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
                gpos + vec2(1.8, 1.8),
                galley.clone(),
                Color32::from_rgba_unmultiplied(4, 8, 14, 215),
            );
            let txt_col = if selected {
                Color32::from_rgb(255, 236, 170)
            } else {
                Color32::from_rgba_unmultiplied(248, 250, 253, 235)
            };
            painter.galley(gpos, galley, txt_col);
            occupied.push(Rect::from_min_size(gpos, size).expand(2.5));
        }

        // Labels for unowned "unknown lands": one label per connected white
        // cluster so a region of small polygons is not covered by overlapping text.
        for comp in unknown_components(&self.game.owner, &self.game.data.adj) {
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut cx = 0.0f32;
            let mut cy = 0.0f32;
            let mut wsum = 0.0f32;
            for &rid in &comp {
                let r = &self.game.data.regions[rid];
                let b = r.bbox;
                let p0 = xf.world_to_screen([b[0], b[1]]);
                let p1 = xf.world_to_screen([b[2], b[3]]);
                min_x = min_x.min(p0.x);
                min_y = min_y.min(p0.y);
                max_x = max_x.max(p1.x);
                max_y = max_y.max(p1.y);
                let w = r.area.max(1e-7);
                cx += r.label[0] * w;
                cy += r.label[1] * w;
                wsum += w;
            }
            let centroid = if wsum > 0.0 {
                [cx / wsum, cy / wsum]
            } else {
                self.game.data.regions[comp[0]].label
            };
            // Anchor on the unknown region label closest to the cluster center.
            let anchor = comp
                .iter()
                .map(|&rid| self.game.data.regions[rid].label)
                .min_by(|a, b| {
                    let da = (a[0] - centroid[0]).powi(2) + (a[1] - centroid[1]).powi(2);
                    let db = (b[0] - centroid[0]).powi(2) + (b[1] - centroid[1]).powi(2);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .unwrap_or(centroid);
            let sp = xf.world_to_screen(anchor);
            if !rect.shrink(8.0).contains(sp) {
                continue;
            }
            let bw = max_x - min_x;
            let bh = max_y - min_y;
            let font_size = (label_size - 1.0).max(10.5);
            let full = self.cached_galley(painter, 2, "Неизвестные земли", font_size, None);
            let (galley, size) = if bw >= full.size().x * 0.82 && bh >= full.size().y * 1.05 {
                let size = full.size();
                (full, size)
            } else {
                let short = self.cached_galley(
                    &painter,
                    2,
                    "Неизвестно",
                    (font_size - 0.5).max(10.0),
                    None,
                );
                let size = short.size();
                if (bw >= size.x * 0.78 && bh >= size.y * 0.95)
                    || (zoom >= 2.2 && bh >= size.y * 0.8)
                {
                    (short, size)
                } else {
                    continue;
                }
            };
            let clear_y = size.y * 0.5 + 4.0;
            let clear_x = size.x * 0.5 + 6.0;
            let candidates = [
                sp,
                sp + vec2(0.0, -clear_y),
                sp + vec2(0.0, clear_y),
                sp + vec2(-clear_x, 0.0),
                sp + vec2(clear_x, 0.0),
                sp + vec2(0.0, -2.0 * clear_y),
                sp + vec2(0.0, 2.0 * clear_y),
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
            let Some(lr) = chosen else { continue };
            // Dark slate text with a soft light halo reads well on white land.
            let halo = Color32::from_rgba_unmultiplied(252, 252, 250, 225);
            for d in [
                vec2(-1.1, 0.0),
                vec2(1.1, 0.0),
                vec2(0.0, -1.1),
                vec2(0.0, 1.1),
            ] {
                painter.galley(lr.min + d, galley.clone(), halo);
            }
            painter.galley(
                lr.min,
                galley,
                Color32::from_rgba_unmultiplied(62, 72, 90, 245),
            );
            occupied.push(lr.expand(2.0));
        }

        // Major cities (non-capital). Less emphasized than capitals and toggleable (C).
        if self.show_major_cities {
            let city_r = (2.0 + 0.25 * (zoom - 1.0).min(3.0)).max(1.8);
            let city_font = (cap_font_size - 1.8).max(9.0);
            // Markers
            for &(_owner, pos, _) in &major_cities {
                let sp = xf.world_to_screen(pos);
                if !rect.contains(sp) {
                    continue;
                }
                let side = city_r * 2.0;
                painter.rect_filled(
                    Rect::from_center_size(sp, vec2(side + 1.8, side + 1.8)),
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 12, 18, 180),
                );
                painter.rect_filled(
                    Rect::from_center_size(sp, vec2(side, side)),
                    0.0,
                    Color32::from_rgba_unmultiplied(210, 214, 220, 210),
                );
            }
            // Labels (only when zoomed in enough)
            if show_city_labels {
                for &(_owner, pos, ref name) in &major_cities {
                    let sp = xf.world_to_screen(pos);
                    if !rect.shrink(6.0).contains(sp) {
                        continue;
                    }
                    let galley = self.cached_galley(painter, 2, name, city_font, None);
                    let pad = vec2(3.0, 1.5);
                    let size = galley.size() + pad * 2.0;
                    let r = city_r + 1.5;
                    let candidates = [
                        pos2(sp.x + r + 2.0, sp.y - size.y * 0.5),
                        pos2(sp.x - r - 2.0 - size.x, sp.y - size.y * 0.5),
                        pos2(sp.x - size.x * 0.5, sp.y + r + 2.0),
                        pos2(sp.x - size.x * 0.5, sp.y - r - 2.0 - size.y),
                    ];
                    let mut chosen = None;
                    for tl in candidates {
                        let rr = Rect::from_min_size(tl, size);
                        if !in_bounds(rr) {
                            continue;
                        }
                        // Avoid capitals/city reserved boxes and existing labels.
                        if capital_boxes.iter().any(|b| b.intersects(rr)) {
                            continue;
                        }
                        if occupied.iter().any(|o| o.expand(1.0).intersects(rr)) {
                            continue;
                        }
                        chosen = Some(rr);
                        break;
                    }
                    let Some(lr) = chosen else { continue };
                    occupied.push(lr.expand(1.0));
                    painter.rect_filled(
                        lr,
                        0.0,
                        Color32::from_rgba_unmultiplied(10, 16, 26, 170),
                    );
                    painter.rect_stroke(
                        lr,
                        0.0,
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(95, 110, 130, 110)),
                        StrokeKind::Inside,
                    );
                    painter.galley(
                        lr.min + pad,
                        galley,
                        Color32::from_rgba_unmultiplied(220, 228, 236, 220),
                    );
                }
            }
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
            sb.cmp(&sa).then_with(|| {
                self.game
                    .country_area(b)
                    .total_cmp(&self.game.country_area(a))
            })
        });

        // Markers first, so every living capital is visible even if its label is hidden.
        for &cid in &capitals {
            let c = &self.game.countries[cid];
            let Some(pos) = c.capital_pos else { continue };
            let sp = xf.world_to_screen(pos);
            if !rect.contains(sp) {
                continue;
            }
            let selected = !self.map_only && self.selected_country == Some(cid);
            let r = if selected { cap_r + 1.2 } else { cap_r };
            let side = r * 2.0;
            painter.rect_filled(
                Rect::from_center_size(sp, vec2(side + 3.4, side + 3.4)),
                0.0,
                Color32::from_rgba_unmultiplied(4, 8, 14, 235),
            );
            painter.rect_filled(
                Rect::from_center_size(sp, vec2(side, side)),
                0.0,
                if selected {
                    ACCENT
                } else {
                    Color32::from_rgb(255, 226, 142)
                },
            );
            let core = (r * 0.76).max(2.0);
            painter.rect_filled(
                Rect::from_center_size(sp, vec2(core, core)),
                0.0,
                Color32::from_rgb(32, 25, 12),
            );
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
            let selected = !self.map_only && self.selected_country == Some(cid);
            let text_col = if selected {
                ACCENT
            } else {
                Color32::from_rgb(255, 242, 212)
            };
            let galley = self.cached_galley(painter, 1, &name, cap_font_size, None);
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
            painter.rect_filled(
                lr.translate(vec2(2.0, 2.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 110),
            );
            painter.rect_filled(lr, 0.0, Color32::from_rgba_unmultiplied(7, 13, 24, 220));
            painter.rect_stroke(
                lr,
                0.0,
                Stroke::new(
                    1.2_f32,
                    if selected {
                        Color32::from_rgba_unmultiplied(255, 201, 92, 200)
                    } else {
                        Color32::from_rgba_unmultiplied(128, 146, 170, 130)
                    },
                ),
                StrokeKind::Inside,
            );
            painter.galley(lr.min + pad, galley, text_col);
        }

        // Clean map mode stops after labels and capitals: no hint pill, pause
        // banner or hover tooltip.
        if self.map_only {
            return;
        }

        // Regional military badges: compact "fort / recruit" pills while the
        // Army brush is active, and a subtle fort badge on heavily fortified
        // regions when zoomed in. Collision-checked against labels/capitals.
        {
            let army_tool = self.tool == Tool::Army;
            if army_tool || zoom >= 1.5 {
                let font_size = if army_tool { 10.5 } else { 9.5 };
                let mut candidates: Vec<(f32, usize)> = Vec::new();
                for rid in 0..self.game.data.regions.len() {
                    let m = self.game.region_mil(rid);
                    if !army_tool && m.fort < 6.0 {
                        continue;
                    }
                    let r = &self.game.data.regions[rid];
                    let b = r.bbox;
                    let sw = (b[2] - b[0]).max(0.0) * xf.scale;
                    let sh = (b[3] - b[1]).max(0.0) * xf.scale;
                    if army_tool
                        && sw * sh < 380.0
                        && Some(rid) != self.hovered_region
                        && Some(rid) != self.selected_region
                    {
                        continue;
                    }
                    let sp = xf.world_to_screen(r.label);
                    if !rect.contains(sp) {
                        continue;
                    }
                    candidates.push((sw * sh, rid));
                }
                candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

                let fort_col = Color32::from_rgb(248, 198, 104);
                let rec_col = Color32::from_rgb(122, 232, 152);
                for &(_, rid) in &candidates {
                    let r = &self.game.data.regions[rid];
                    let m = self.game.region_mil(rid);
                    let sp = xf.world_to_screen(r.label);
                    let fg = self.cached_galley(painter, 1, &format!("{}", m.fort.round() as i32), font_size, None);
                    if !army_tool {
                        // Small fortified-region badge: amber square + fort level.
                        let pad = vec2(4.0, 1.5);
                        let size = fg.size() + pad * 2.0 + vec2(4.0, 0.0);
                        let offs = [
                            vec2(0.0, -12.0),
                            vec2(0.0, 12.0),
                            vec2(-14.0, 0.0),
                            vec2(14.0, 0.0),
                            vec2(0.0, 0.0),
                        ];
                        for o in offs {
                            let rr = Rect::from_center_size(sp + o, size);
                            if !in_bounds(rr)
                                || capital_boxes.iter().any(|cb| cb.intersects(rr))
                                || occupied.iter().any(|oc| oc.expand(1.0).intersects(rr))
                            {
                                continue;
                            }
                            occupied.push(rr.expand(1.0));
                            painter.rect_filled(
                                rr,
                                0.0,
                                Color32::from_rgba_unmultiplied(12, 20, 32, 215),
                            );
                            painter.rect_stroke(
                                rr,
                                0.0,
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(240, 188, 92, 170)),
                                StrokeKind::Inside,
                            );
                            painter.galley(
                                rr.min + pad + vec2(2.0, 0.0),
                                fg,
                                fort_col,
                            );
                            painter.rect_filled(
                                Rect::from_min_size(rr.min + vec2(3.0, rr.height() * 0.5 - 2.0), vec2(3.0, 4.0)),
                                0.0,
                                fort_col,
                            );
                            break;
                        }
                    } else {
                        let rg = self.cached_galley(
                            painter,
                            1,
                            &format!("{}", m.recruit.round() as i32),
                            font_size,
                            None,
                        );
                        let pad = vec2(4.5, 2.0);
                        let size = vec2(fg.size().x + rg.size().x + 9.0, fg.size().y.max(rg.size().y)) + pad * 2.0;
                        let clear = size.y * 0.5 + 11.0 + 2.0 * (zoom - 1.0).clamp(0.0, 4.0);
                        let offs = [
                            vec2(0.0, clear),
                            vec2(0.0, -clear),
                            vec2(-size.x * 0.5 - 6.0, 0.0),
                            vec2(size.x * 0.5 + 6.0, 0.0),
                            vec2(0.0, clear * 2.0),
                            vec2(0.0, -clear * 2.0),
                        ];
                        for o in offs {
                            let rr = Rect::from_center_size(sp + o, size);
                            if !in_bounds(rr)
                                || capital_boxes.iter().any(|cb| cb.intersects(rr))
                                || occupied.iter().any(|oc| oc.expand(1.5).intersects(rr))
                            {
                                continue;
                            }
                            occupied.push(rr.expand(1.5));
                            painter.rect_filled(
                                rr.translate(vec2(1.5, 1.5)),
                                0.0,
                                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                            );
                            painter.rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(9, 16, 28, 238));
                            painter.rect_stroke(
                                rr,
                                0.0,
                                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(80, 110, 146, 180)),
                                StrokeKind::Inside,
                            );
                            let y_mid = rr.center().y - fg.size().y * 0.5;
                            painter.galley(pos2(rr.left() + pad.x, y_mid), fg.clone(), fort_col);
                            let sep_x = rr.left() + pad.x + fg.size().x + 3.0;
                            painter.line_segment(
                                [pos2(sep_x, rr.top() + 4.0), pos2(sep_x, rr.bottom() - 4.0)],
                                Stroke::new(1.0_f32, Color32::from_rgb(70, 92, 120)),
                            );
                            painter.galley(
                                pos2(sep_x + 4.0, rr.center().y - rg.size().y * 0.5),
                                rg,
                                rec_col,
                            );
                            break;
                        }
                    }
                }
            }
        }

        // Hint pill at the top of the map.
        let hint_bottom = {
            let hint = self.hint_text();
            let wrap = (rect.width() - 44.0).max(80.0);
            let galley = self.cached_galley(painter, 2, &hint, 13.0, Some(wrap));
            let w = (galley.size().x + 28.0).min(rect.width() - 12.0);
            let h = galley.size().y + 14.0;
            let pill = Rect::from_center_size(
                pos2(rect.center().x, rect.top() + 10.0 + h * 0.5),
                vec2(w, h),
            );
            painter.rect_filled(
                pill.translate(vec2(3.0, 3.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            painter.rect_filled(pill, 0.0, Color32::from_rgba_unmultiplied(8, 15, 26, 230));
            painter.rect_stroke(
                pill,
                0.0,
                Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(74, 112, 158, 150)),
                StrokeKind::Inside,
            );
            let gpos = pill.center() - galley.size() * 0.5;
            painter.galley(gpos, galley, TEXT);
            pill.bottom()
        };

        // Prominent pause banner so a frozen simulation never looks like a
        // hung game, especially since every scenario opens paused.
        if self.paused {
            let title = self.cached_galley(painter, 1, "ПАУЗА", 21.0, None);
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
                pill.translate(vec2(4.0, 4.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
            painter.rect_filled(pill, 0.0, Color32::from_rgba_unmultiplied(48, 36, 12, 242));
            painter.rect_stroke(pill, 0.0, Stroke::new(2.0_f32, ACCENT), StrokeKind::Inside);
            let tx = pill.center().x - title.size().x * 0.5;
            let ty = pill.top() + pad_y;
            painter.galley(pos2(tx, ty), title.clone(), ACCENT);
            let sx = pill.center().x - sub.size().x * 0.5;
            painter.galley(pos2(sx, ty + title.size().y + gap), sub.clone(), TEXT);
        }

        // Non-interactive army brush legend in the bottom-left corner.
        if self.tool == Tool::Army {
            let title_text = if self.army_brush_ruin {
                "КИСТЬ: РАЗОРЕНИЕ"
            } else {
                "КИСТЬ: УКРЕПЛЕНИЕ"
            };
            let title_col = if self.army_brush_ruin { RED } else { GREEN };
            let sub_text = format!(
                "{} · шаг {} · плашка: укрепл. | база",
                self.army_brush_scope.full_label(),
                self.army_brush_step as i32
            );
            let gt = self.cached_galley(painter, 1, title_text, 12.5, None);
            let gs = self.cached_galley(painter, 2, &sub_text, 11.0, None);
            let pad = 10.0;
            let w = gt.size().x.max(gs.size().x) + pad * 2.0;
            let h = gt.size().y + gs.size().y + 18.0;
            let box_rect = Rect::from_min_size(
                pos2(rect.left() + 12.0, rect.bottom() - 12.0 - h),
                vec2(w, h),
            );
            painter.rect_filled(
                box_rect.translate(vec2(2.0, 2.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            painter.rect_filled(box_rect, 0.0, Color32::from_rgba_unmultiplied(9, 16, 28, 236));
            painter.rect_stroke(
                box_rect,
                0.0,
                Stroke::new(1.5_f32, title_col),
                StrokeKind::Inside,
            );
            let sub_y = box_rect.top() + 8.0 + gt.size().y;
            painter.galley(box_rect.min + vec2(pad, 5.0), gt, title_col);
            painter.galley(pos2(box_rect.left() + pad, sub_y), gs, TEXT_DIM);
        }

        // Hover tooltip.
        if let (Some(hr), Some(hp)) = (self.hovered_region, hover_pos) {
            if self.drag.as_ref().map_or(true, |d| !d.moved) {
                let r = &self.game.data.regions[hr];
                let owner = self.game.owner[hr];
                let line2 = match owner {
                    Some(cid) => {
                        let cost = self.game.capture_cost(hr, false).round() as i64;
                        let defense = self.game.region_defense(hr).round() as i64;
                        format!(
                            "{}  ·  ценность {}  ·  захват {}  ·  оборона {}",
                            self.game.countries[cid].name, r.value, cost, defense
                        )
                    }
                    None => format!(
                        "Неизвестные земли  ·  ценность {}  ·  захват без сопротивления",
                        r.value
                    ),
                };
                let m = self.game.region_mil(hr);
                let cut_off = owner.is_some() && !self.game.region_supplied(hr);
                let line3 = format!(
                    "Укрепл. {:.1} · База {:.1}{}",
                    m.fort,
                    m.recruit,
                    if cut_off { " · ОТРЕЗАНА" } else { "" }
                );
                let g1 = self.cached_galley(painter, 0, &r.name, 13.5, None);
                let g2 = self.cached_galley(painter, 2, &line2, 11.5, None);
                let g3 = self.cached_galley(painter, 2, &line3, 11.0, None);
                let w = g1.size().x.max(g2.size().x).max(g3.size().x) + 22.0;
                let h = g1.size().y + g2.size().y + g3.size().y + 19.0;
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
                painter.rect_filled(
                    rr.translate(vec2(3.0, 3.0)),
                    0.0,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 130),
                );
                painter.rect_filled(rr, 0.0, Color32::from_rgba_unmultiplied(12, 21, 35, 248));
                painter.rect_stroke(
                    rr,
                    0.0,
                    Stroke::new(1.5_f32, Color32::from_rgb(54, 80, 114)),
                    StrokeKind::Inside,
                );
                let accent = owner
                    .and_then(|cid| self.game.countries.get(cid))
                    .map(|c| Color32::from_rgb(c.color[0], c.color[1], c.color[2]))
                    .unwrap_or(Color32::from_rgb(248, 248, 248));
                painter.rect_filled(
                    Rect::from_min_size(rr.min + vec2(4.0, 6.0), vec2(4.0, h - 12.0)),
                    0.0,
                    accent,
                );
                let y2 = rr.min.y + 7.0 + g1.size().y + 1.0;
                let y3 = y2 + g2.size().y + 1.0;
                painter.galley(rr.min + vec2(12.0, 7.0), g1, TEXT);
                painter.galley(pos2(rr.min.x + 12.0, y2), g2, TEXT_DIM);
                painter.galley(
                    pos2(rr.min.x + 12.0, y3),
                    g3,
                    if cut_off { RED } else { TEXT_DIM },
                );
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
        let h = 7.0;
        let rect = Rect::from_center_size(p, vec2(w, h));
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(6, 10, 18, 235));
        let fw = (w - 3.0) * progress.clamp(0.0, 1.0);
        if fw > 0.5 {
            let fill = Rect::from_min_size(rect.min + vec2(1.5, 1.5), vec2(fw, h - 3.0));
            painter.rect_filled(fill, 0.0, color);
        }
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 130)),
            StrokeKind::Inside,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::unknown_components;

    #[test]
    fn unknown_components_groups_only_adjacent_unowned_regions() {
        let owner = vec![Some(0), None, None, Some(0), None];
        let adj = vec![vec![1], vec![0, 2], vec![1, 3], vec![2, 4], vec![3]];
        assert_eq!(unknown_components(&owner, &adj), vec![vec![1, 2], vec![4]]);
        assert!(unknown_components(&[Some(0), Some(1)], &[vec![1], vec![0]]).is_empty());
        assert_eq!(
            unknown_components(&[None, None], &[vec![1], vec![0]]),
            vec![vec![0, 1]]
        );
    }
}
