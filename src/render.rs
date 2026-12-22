use eframe::egui::ColorImage;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::data::{MapData, parse_hex};
use crate::game::{Country, FrontView};

const SCALE: f32 = 1600.0;

pub struct MapRenderer {
    pub width: u32,
    pub height: u32,
    pixmap: Pixmap,
    /// Static ocean + coastline glow. Copied into `pixmap` on a full rebuild.
    background: Pixmap,
    /// Static transparent overlay with the dark coastline, drawn on top of the
    /// ownership layer so incremental region updates never damage it.
    coast_overlay: Pixmap,
    region_paths: Vec<Path>,
    border_paths: Vec<(usize, usize, Path)>,
    /// Border-path indices touching each region.
    region_borders: Vec<Vec<usize>>,
    /// Reused coverage mask for in-progress front overlays.
    mask: Mask,
    /// Targets painted with a front overlay on the previous update, so their
    /// overlay can be erased when the front moves or ends.
    last_front_targets: Vec<usize>,
}

fn build_polygons(polys: &[Vec<[f32; 2]>], sx: f32, sy: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut any = false;
    for ring in polys {
        if ring.len() < 3 {
            continue;
        }
        pb.move_to(ring[0][0] * sx, ring[0][1] * sy);
        for p in &ring[1..] {
            pb.line_to(p[0] * sx, p[1] * sy);
        }
        pb.close();
        any = true;
    }
    if any { pb.finish() } else { None }
}

fn build_lines(lines: &[Vec<[f32; 2]>], sx: f32, sy: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut any = false;
    for line in lines {
        if line.len() < 2 {
            continue;
        }
        pb.move_to(line[0][0] * sx, line[0][1] * sy);
        for p in &line[1..] {
            pb.line_to(p[0] * sx, p[1] * sy);
        }
        any = true;
    }
    if any { pb.finish() } else { None }
}

fn region_color(owner: Option<usize>, rid: usize, countries: &[Country]) -> Color {
    let (r, g, b) = match owner {
        Some(cid) => {
            let c = countries[cid].color;
            (c[0] as f32, c[1] as f32, c[2] as f32)
        }
        None => (92.0, 100.0, 112.0),
    };
    // Slight deterministic brightness variation per region.
    let hval = ((rid as u32).wrapping_mul(2_654_435_761) >> 24) & 0xff;
    let v = 0.93 + (hval as f32 / 255.0) * 0.10;
    Color::from_rgba8(
        (r * v).clamp(0.0, 255.0) as u8,
        (g * v).clamp(0.0, 255.0) as u8,
        (b * v).clamp(0.0, 255.0) as u8,
        255,
    )
}

fn thin_stroke(width: u32) -> (Paint<'static>, Stroke) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(8, 12, 20, 70));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 1.0 * (width as f32 / SCALE),
        line_join: LineJoin::Round,
        ..Default::default()
    };
    (paint, stroke)
}

fn border_paint_and_stroke(width: u32) -> (Paint<'static>, Stroke) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(6, 10, 18, 235));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: 2.8 * (width as f32 / SCALE),
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    (paint, stroke)
}

/// Extent of a region along `dir`, in world (0..1) coordinates.
fn projection_extent(region: &crate::data::RegionDef, dir: [f32; 2]) -> (f32, f32) {
    let b = region.bbox;
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for (x, y) in [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])] {
        let p = x * dir[0] + y * dir[1];
        min = min.min(p);
        max = max.max(p);
    }
    (min, max)
}

/// A huge rectangle covering the half-plane `dot(p, dir) <= threshold`.
fn half_plane_path(
    dir: [f32; 2],
    threshold: f32,
    scale_x: f32,
    scale_y: f32,
    w: f32,
    h: f32,
) -> Option<Path> {
    let c = [dir[0] * threshold * scale_x, dir[1] * threshold * scale_y];
    let n = [-dir[1], dir[0]];
    let l = w.max(h) * 2.0;
    let back = 2.0 * l;
    let p1 = [
        c[0] + n[0] * l - dir[0] * back,
        c[1] + n[1] * l - dir[1] * back,
    ];
    let p2 = [
        c[0] - n[0] * l - dir[0] * back,
        c[1] - n[1] * l - dir[1] * back,
    ];
    let p3 = [c[0] - n[0] * l, c[1] - n[1] * l];
    let p4 = [c[0] + n[0] * l, c[1] + n[1] * l];
    let mut pb = PathBuilder::new();
    pb.move_to(p1[0], p1[1]);
    pb.line_to(p2[0], p2[1]);
    pb.line_to(p3[0], p3[1]);
    pb.line_to(p4[0], p4[1]);
    pb.close();
    pb.finish()
}

/// A thin band marking the current front line.
fn front_line_path(
    dir: [f32; 2],
    threshold: f32,
    scale_x: f32,
    scale_y: f32,
    w: f32,
    h: f32,
) -> Option<Path> {
    let c = [dir[0] * threshold * scale_x, dir[1] * threshold * scale_y];
    let n = [-dir[1], dir[0]];
    let l = w.max(h) * 2.0;
    let t = 2.0;
    let p1 = [c[0] + n[0] * l + dir[0] * t, c[1] + n[1] * l + dir[1] * t];
    let p2 = [c[0] - n[0] * l + dir[0] * t, c[1] - n[1] * l + dir[1] * t];
    let p3 = [c[0] - n[0] * l - dir[0] * t, c[1] - n[1] * l - dir[1] * t];
    let p4 = [c[0] + n[0] * l - dir[0] * t, c[1] + n[1] * l - dir[1] * t];
    let mut pb = PathBuilder::new();
    pb.move_to(p1[0], p1[1]);
    pb.line_to(p2[0], p2[1]);
    pb.line_to(p3[0], p3[1]);
    pb.line_to(p4[0], p4[1]);
    pb.close();
    pb.finish()
}

impl MapRenderer {
    pub fn new(data: &MapData) -> Self {
        let width: u32 = 1600;
        let height = ((width as f32 / data.aspect).round() as u32).max(2);
        let sx = width as f32 / data.aspect;
        let sy = height as f32;

        let region_paths: Vec<Path> = data
            .regions
            .iter()
            .map(|r| build_polygons(&r.polys, sx, sy).unwrap_or_else(empty_path))
            .collect();

        let border_paths: Vec<(usize, usize, Path)> = data
            .borders
            .iter()
            .filter_map(|b| build_lines(&b.lines, sx, sy).map(|p| (b.a, b.b, p)))
            .collect();

        let mut region_borders = vec![Vec::new(); data.regions.len()];
        for (idx, (a, b, _)) in border_paths.iter().enumerate() {
            if *a < region_borders.len() {
                region_borders[*a].push(idx);
            }
            if *b < region_borders.len() {
                region_borders[*b].push(idx);
            }
        }

        let coast_path = build_lines(&data.coast, sx, sy);

        // Ocean background with a subtle vertical gradient.
        let mut background = Pixmap::new(width, height).expect("failed to allocate map texture");
        background.fill(Color::from_rgba8(9, 22, 36, 255));
        {
            let w = width as f32;
            let h = height as f32;
            let mut paint = Paint::default();
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(w * 0.5, 0.0),
                Point::from_xy(w * 0.5, h),
                vec![
                    GradientStop::new(0.0, Color::from_rgba8(12, 30, 50, 255)),
                    GradientStop::new(0.55, Color::from_rgba8(9, 24, 42, 255)),
                    GradientStop::new(1.0, Color::from_rgba8(6, 16, 30, 255)),
                ],
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = shader;
                if let Some(rect) = Rect::from_xywh(0.0, 0.0, w, h) {
                    background.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
        }

        // Soft glow along the coastline, baked into the background.
        if let Some(coast) = &coast_path {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(80, 160, 255, 26));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 9.0 * (width as f32 / SCALE),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            background.stroke_path(coast, &paint, &stroke, Transform::identity(), None);
        }

        // Dark coastline on its own transparent layer, composited by egui.
        let mut coast_overlay = Pixmap::new(width, height).expect("failed to allocate coast layer");
        if let Some(coast) = &coast_path {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(5, 10, 18, 245));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.1 * (width as f32 / SCALE),
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Default::default()
            };
            coast_overlay.stroke_path(coast, &paint, &stroke, Transform::identity(), None);
        }

        let pixmap = background.clone();
        let mask = Mask::new(width, height).expect("failed to allocate mask");
        MapRenderer {
            width,
            height,
            pixmap,
            background,
            coast_overlay,
            region_paths,
            border_paths,
            region_borders,
            mask,
            last_front_targets: Vec::new(),
        }
    }

    /// Full repaint. Only used on startup and reset.
    pub fn rebuild_full(&mut self, data: &MapData, owner: &[Option<usize>], countries: &[Country]) {
        self.pixmap
            .data_mut()
            .copy_from_slice(self.background.data());

        let (thin_paint, border_thin) = thin_stroke(self.width);
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = true;

        for rid in 0..data.regions.len() {
            fill_paint.set_color(region_color(owner[rid], rid, countries));
            let path = &self.region_paths[rid];
            self.pixmap.fill_path(
                path,
                &fill_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            self.pixmap
                .stroke_path(path, &thin_paint, &border_thin, Transform::identity(), None);
        }

        let (border_paint, border_stroke) = border_paint_and_stroke(self.width);
        for (a, b, path) in &self.border_paths {
            if owner[*a] != owner[*b] {
                self.pixmap.stroke_path(
                    path,
                    &border_paint,
                    &border_stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    fn paint_front_overlay(&mut self, data: &MapData, front: &FrontView, sx: f32, sy: f32) {
        if front.target >= data.regions.len() || front.from >= data.regions.len() {
            return;
        }
        let p = front.progress.clamp(0.0, 1.0);
        if p <= 0.001 {
            return;
        }
        let region = &data.regions[front.target];
        let from = data.regions[front.from].label;
        let to = region.label;
        // Distance in pixel space so the sweep matches the visible geometry.
        let dx = (to[0] - from[0]) * sx;
        let dy = (to[1] - from[1]) * sy;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-5 {
            return;
        }
        let dir = [dx / len, dy / len];
        let (min, max) = projection_extent(region, dir);
        let threshold = min + (max - min) * p;
        let w = self.width as f32;
        let h = self.height as f32;
        let path = &self.region_paths[front.target];

        let Some(clip) = half_plane_path(dir, threshold, sx, sy, w, h) else {
            return;
        };
        self.mask.clear();
        self.mask
            .fill_path(&clip, FillRule::Winding, true, Transform::identity());

        let [r, g, b] = front.color;
        let alpha = if front.naval { 188 } else { 208 };
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(r, g, b, alpha));
        paint.anti_alias = true;
        self.pixmap.fill_path(
            path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            Some(&self.mask),
        );

        // A soft bright line where the two armies currently stand.
        if let Some(line) = front_line_path(dir, threshold, sx, sy, w, h) {
            self.mask.clear();
            self.mask
                .fill_path(&line, FillRule::Winding, true, Transform::identity());
            let mut edge = Paint::default();
            edge.set_color(Color::from_rgba8(255, 244, 214, 190));
            edge.anti_alias = true;
            self.pixmap.fill_path(
                path,
                &edge,
                FillRule::Winding,
                Transform::identity(),
                Some(&self.mask),
            );
        }
    }

    /// Repaint changed regions, active front overlays and the borders touching
    /// them. Returns the dirty pixel rectangle `(min, max_exclusive)` for a
    /// partial texture upload.
    pub fn update(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[Country],
        dirty: &[usize],
        fronts: &[FrontView],
    ) -> Option<([usize; 2], [usize; 2])> {
        let n = data.regions.len();
        let mut marked = vec![false; n];
        let mut ids = Vec::new();
        let mark = |rid: usize, marked: &mut Vec<bool>, ids: &mut Vec<usize>| {
            if rid < n && !marked[rid] {
                marked[rid] = true;
                ids.push(rid);
            }
        };
        for &rid in dirty {
            mark(rid, &mut marked, &mut ids);
        }
        for &rid in &self.last_front_targets {
            mark(rid, &mut marked, &mut ids);
        }
        for front in fronts {
            mark(front.target, &mut marked, &mut ids);
        }
        self.last_front_targets = fronts.iter().map(|f| f.target).collect();
        if ids.is_empty() {
            return None;
        }

        let (thin_paint, border_thin) = thin_stroke(self.width);
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = true;

        // 1. Opaque base fill for every affected region.
        for &rid in &ids {
            fill_paint.set_color(region_color(owner[rid], rid, countries));
            let path = &self.region_paths[rid];
            self.pixmap.fill_path(
                path,
                &fill_paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
            self.pixmap
                .stroke_path(path, &thin_paint, &border_thin, Transform::identity(), None);
        }

        // 2. In-progress captures, drawn over the base fill of their target.
        let sx = self.width as f32 / data.aspect;
        let sy = self.height as f32;
        for front in fronts {
            if marked.get(front.target).copied().unwrap_or(false) {
                self.paint_front_overlay(data, front, sx, sy);
            }
        }

        // 3. Borders touching any affected region.
        let mut seen_border = vec![false; self.border_paths.len()];
        let (border_paint, border_stroke) = border_paint_and_stroke(self.width);
        let mut erase_stroke = border_stroke.clone();
        erase_stroke.width *= 1.15;
        for &rid in &ids {
            for &bi in &self.region_borders[rid] {
                if seen_border[bi] {
                    continue;
                }
                seen_border[bi] = true;
                let (a, b, path) = &self.border_paths[bi];
                if owner[*a] != owner[*b] {
                    self.pixmap.stroke_path(
                        path,
                        &border_paint,
                        &border_stroke,
                        Transform::identity(),
                        None,
                    );
                } else {
                    fill_paint.set_color(region_color(owner[*a], *a, countries));
                    self.pixmap.stroke_path(
                        path,
                        &fill_paint,
                        &erase_stroke,
                        Transform::identity(),
                        None,
                    );
                    self.pixmap.stroke_path(
                        path,
                        &thin_paint,
                        &border_thin,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }

        // Bounding box of all repainted regions, expanded for strokes.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for &rid in &ids {
            let b = data.regions[rid].bbox;
            min_x = min_x.min(b[0] * sx);
            min_y = min_y.min(b[1] * sy);
            max_x = max_x.max(b[2] * sx);
            max_y = max_y.max(b[3] * sy);
        }
        let pad = 6.0;
        let x0 = (min_x - pad).floor().max(0.0) as usize;
        let y0 = (min_y - pad).floor().max(0.0) as usize;
        let x1 = ((max_x + pad).ceil() as usize + 1).min(self.width as usize);
        let y1 = ((max_y + pad).ceil() as usize + 1).min(self.height as usize);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(([x0, y0], [x1, y1]))
    }

    pub fn image(&self) -> ColorImage {
        ColorImage::from_rgba_premultiplied(
            [self.width as usize, self.height as usize],
            self.pixmap.data(),
        )
    }

    pub fn coast_image(&self) -> ColorImage {
        ColorImage::from_rgba_premultiplied(
            [self.width as usize, self.height as usize],
            self.coast_overlay.data(),
        )
    }

    /// Extract the sub-rectangle `[min, max)` for a partial texture upload.
    pub fn sub_image(&self, min: [usize; 2], max: [usize; 2]) -> ColorImage {
        let (x0, y0) = (min[0], min[1]);
        let (x1, y1) = (max[0], max[1]);
        let w = x1.saturating_sub(x0);
        let h = y1.saturating_sub(y0);
        let stride = self.width as usize * 4;
        let mut data = Vec::with_capacity(w * h * 4);
        let src = self.pixmap.data();
        for row in y0..y1 {
            let start = row * stride + x0 * 4;
            data.extend_from_slice(&src[start..start + w * 4]);
        }
        ColorImage::from_rgba_premultiplied([w, h], &data)
    }
}

fn empty_path() -> Path {
    PathBuilder::new().finish().unwrap()
}

/// Helper used by the UI to turn a hex color into egui colors.
#[allow(dead_code)]
pub fn hex_color(s: &str) -> eframe::egui::Color32 {
    let [r, g, b] = parse_hex(s);
    eframe::egui::Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Game;

    #[test]
    fn dump_preview() {
        let g = Game::new(42);
        let mut r = MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        let mut out = format!("P6\n{} {}\n255\n", r.width, r.height).into_bytes();
        let data = r.pixmap.data();
        for px in data.chunks_exact(4) {
            out.extend_from_slice(&px[0..3]);
        }
        std::fs::write("/tmp/opencode/map_preview.ppm", out).unwrap();
    }
}

#[cfg(test)]
mod tests2 {
    use super::*;
    use crate::game::Game;
    #[test]
    fn inspect_pixels() {
        let g = Game::new(42);
        let mut r = MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        let w = r.width as usize;
        let h = r.height as usize;
        let d = r.pixmap.data();
        for &(fx, fy, name) in &[
            (0.62f32, 0.68f32, "France"),
            (0.98, 0.60, "Ukraine"),
            (0.2, 0.2, "ocean"),
        ] {
            let x = (fx * w as f32) as usize;
            let y = (fy * h as f32) as usize;
            let i = (y * w + x) * 4;
            println!("{} at ({},{}) -> {:?}", name, x, y, &d[i..i + 4]);
        }
        println!("country 15 color {:?}", g.countries[15].color);
        println!(
            "region path bounds? first region polys {}",
            g.data.regions[0].polys.len()
        );
        let _ = h;
    }
}

#[cfg(test)]
mod incremental_tests {
    use super::*;
    use crate::game::Game;

    #[test]
    fn incremental_update_only_returns_small_dirty_rect() {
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
        let mut r = MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        g.declare_war(de, fr);
        let mut saw_front = false;
        for _ in 0..200 {
            g.tick_day();
            let dirty = std::mem::take(&mut g.dirty_regions);
            let fronts = g.front_views();
            saw_front |= !fronts.is_empty();
            let rect = r.update(&g.data, &g.owner, &g.countries, &dirty, &fronts);
            if let Some((min, max)) = rect {
                assert!(max[0] <= r.width as usize && max[1] <= r.height as usize);
                let img = r.sub_image(min, max);
                assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
                // Incremental repaints must stay local, never the whole map.
                assert!((max[0] - min[0]) * (max[1] - min[1]) < (r.width * r.height / 2) as usize);
            }
        }
        assert!(saw_front, "war should have produced a front");
    }
}
