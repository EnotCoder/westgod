use eframe::egui::ColorImage;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::data::{MapData, parse_hex};
use crate::game::{Country, FrontView};

pub struct MapRenderer {
    pub width: u32,
    pub height: u32,
    pixmap: Pixmap,
    region_paths: Vec<Path>,
    border_paths: Vec<(usize, usize, Path)>,
    coast_path: Option<Path>,
    /// Reused coverage mask for painting the growing part of a captured region.
    mask: Option<Mask>,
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
fn half_plane_path(dir: [f32; 2], threshold: f32, scale: f32, w: f32, h: f32) -> Option<Path> {
    let c = [dir[0] * threshold * scale, dir[1] * threshold * scale];
    let n = [-dir[1], dir[0]];
    let l = w.max(h) * 2.0;
    let back = 2.0 * l;
    let p1 = [c[0] + n[0] * l - dir[0] * back, c[1] + n[1] * l - dir[1] * back];
    let p2 = [c[0] - n[0] * l - dir[0] * back, c[1] - n[1] * l - dir[1] * back];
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
fn front_line_path(dir: [f32; 2], threshold: f32, scale: f32, w: f32, h: f32) -> Option<Path> {
    let c = [dir[0] * threshold * scale, dir[1] * threshold * scale];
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
            .filter_map(|b| {
                build_lines(&b.lines, sx, sy).map(|p| (b.a, b.b, p))
            })
            .collect();

        let coast_path = build_lines(&data.coast, sx, sy);

        let pixmap = Pixmap::new(width, height).expect("failed to allocate map texture");
        let mask = Mask::new(width, height);
        MapRenderer {
            width,
            height,
            pixmap,
            region_paths,
            border_paths,
            coast_path,
            mask,
        }
    }

    pub fn rebuild(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[Country],
        fronts: &[FrontView],
    ) {
        let w = self.width as f32;
        let h = self.height as f32;

        // Ocean background with a subtle vertical gradient.
        self.pixmap.fill(Color::from_rgba8(9, 22, 36, 255));
        {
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
                    self.pixmap.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
        }

        const SCALE: f32 = 1600.0;

        // Soft glow along the coastline.
        if let Some(coast) = &self.coast_path {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(80, 160, 255, 26));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 9.0 * (self.width as f32 / SCALE),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            self.pixmap
                .stroke_path(coast, &paint, &stroke, Transform::identity(), None);
        }

        // Region fills.
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = true;
        let border_thin = Stroke {
            width: 1.0 * (self.width as f32 / SCALE),
            line_join: LineJoin::Round,
            ..Default::default()
        };
        let mut thin_paint = Paint::default();
        thin_paint.set_color(Color::from_rgba8(8, 12, 20, 70));
        thin_paint.anti_alias = true;

        for (rid, _region) in data.regions.iter().enumerate() {
            let (r, g, b) = match owner[rid] {
                Some(cid) => {
                    let c = countries[cid].color;
                    (c[0] as f32, c[1] as f32, c[2] as f32)
                }
                None => (92.0, 100.0, 112.0),
            };
            // Slight deterministic brightness variation per region.
            let hval = ((rid as u32).wrapping_mul(2_654_435_761) >> 24) & 0xff;
            let v = 0.93 + (hval as f32 / 255.0) * 0.10;
            let col = Color::from_rgba8(
                (r * v).clamp(0.0, 255.0) as u8,
                (g * v).clamp(0.0, 255.0) as u8,
                (b * v).clamp(0.0, 255.0) as u8,
                255,
            );
            fill_paint.set_color(col);
            let path = &self.region_paths[rid];
            self.pixmap
                .fill_path(path, &fill_paint, FillRule::Winding, Transform::identity(), None);
            self.pixmap.stroke_path(
                path,
                &thin_paint,
                &border_thin,
                Transform::identity(),
                None,
            );
        }

        // In-progress captures: the attacker's colour slowly sweeps across the
        // contested region from the side facing the front.
        if !fronts.is_empty() {
            let mut mask = self.mask.take().unwrap_or_else(|| {
                Mask::new(self.width, self.height).expect("failed to allocate mask")
            });
            for front in fronts {
                if front.target >= data.regions.len() || front.from >= data.regions.len() {
                    continue;
                }
                let p = front.progress.clamp(0.0, 1.0);
                if p <= 0.001 {
                    continue;
                }
                let region = &data.regions[front.target];
                let from = data.regions[front.from].label;
                let to = region.label;
                let dx = to[0] - from[0];
                let dy = to[1] - from[1];
                let len = (dx * dx + dy * dy).sqrt();
                if len < 1e-5 {
                    continue;
                }
                let dir = [dx / len, dy / len];
                let (min, max) = projection_extent(region, dir);
                let threshold = min + (max - min) * p;
                let scale = h;

                let Some(clip) = half_plane_path(dir, threshold, scale, w, h) else {
                    continue;
                };
                mask.clear();
                mask.fill_path(&clip, FillRule::Winding, true, Transform::identity());

                let [r, g, b] = front.color;
                let alpha = if front.naval { 188 } else { 208 };
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(r, g, b, alpha));
                paint.anti_alias = true;
                let path = &self.region_paths[front.target];
                self.pixmap.fill_path(
                    path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    Some(&mask),
                );

                // A soft bright line where the two armies currently stand.
                if let Some(line) = front_line_path(dir, threshold, scale, w, h) {
                    mask.clear();
                    mask.fill_path(&line, FillRule::Winding, true, Transform::identity());
                    let mut edge = Paint::default();
                    edge.set_color(Color::from_rgba8(255, 244, 214, 190));
                    edge.anti_alias = true;
                    self.pixmap.fill_path(
                        path,
                        &edge,
                        FillRule::Winding,
                        Transform::identity(),
                        Some(&mask),
                    );
                }
            }
            self.mask = Some(mask);
        }

        // International borders between regions with different owners.
        let mut border_paint = Paint::default();
        border_paint.set_color(Color::from_rgba8(6, 10, 18, 235));
        border_paint.anti_alias = true;
        let border_stroke = Stroke {
            width: 2.8 * (self.width as f32 / SCALE),
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Default::default()
        };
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

        // Coastline on top.
        if let Some(coast) = &self.coast_path {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(5, 10, 18, 245));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: 2.1 * (self.width as f32 / SCALE),
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Default::default()
            };
            self.pixmap
                .stroke_path(coast, &paint, &stroke, Transform::identity(), None);
        }

        // Fill rule is only relevant for paths with holes; explicit for clarity.
        let _ = FillRule::Winding;
    }

    pub fn image(&self) -> ColorImage {
        ColorImage::from_rgba_premultiplied(
            [self.width as usize, self.height as usize],
            self.pixmap.data(),
        )
    }
}

fn empty_path() -> Path {
    PathBuilder::new().finish().unwrap()
}

/// Helper used by the UI to turn a hex color into egui colors.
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
        r.rebuild(&g.data, &g.owner, &g.countries, &[]);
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
        r.rebuild(&g.data, &g.owner, &g.countries, &[]);
        let w = r.width as usize; let h = r.height as usize;
        let d = r.pixmap.data();
        for &(fx, fy, name) in &[(0.62f32, 0.68f32, "France"), (0.98, 0.60, "Ukraine"), (0.2, 0.2, "ocean")] {
            let x = (fx * w as f32) as usize; let y = (fy * h as f32) as usize;
            let i = (y * w + x) * 4;
            println!("{} at ({},{}) -> {:?}", name, x, y, &d[i..i+4]);
        }
        println!("country 15 color {:?}", g.countries[15].color);
        println!(
            "region path bounds? first region polys {}",
            g.data.regions[0].polys.len()
        );
        // test filling first region's path separately
        let path = &r.region_paths[15];
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(255, 0, 0, 255));
        paint.anti_alias = true;
        r.pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
        let d = r.pixmap.data();
        let x = (0.62f32 * w as f32) as usize; let y = (0.68f32 * h as f32) as usize;
        let i = (y * w + x) * 4;
        println!("after manual fill -> {:?}", &d[i..i+4]);
        let _ = h;
    }
}
