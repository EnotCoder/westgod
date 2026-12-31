use eframe::egui::ColorImage;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::data::MapData;

/// Minimal country view needed by the map renderer, implemented by `game::Country`
/// so `engine` does not depend on the simulation crate.
pub trait CountryColor {
    fn color(&self) -> [u8; 3];
}

/// Read-only front data used by the map renderer to paint partial captures.
#[derive(Clone, Copy)]
pub struct FrontView {
    pub target: usize,
    pub from: usize,
    pub progress: f32,
    pub color: [u8; 3],
    pub naval: bool,
}

const SCALE: f32 = 1600.0;
/// The map is rasterized once at this width, which keeps moderate zoom sharp
/// while incremental updates remain cheap.
pub const BASE_WIDTH: u32 = 1600;

pub struct MapRenderer {
    pub width: u32,
    pub height: u32,
    base_sx: f32,
    base_sy: f32,
    pixmap: Pixmap,
    /// Static ocean + coastline glow. Copied into `pixmap` on a full rebuild.
    background: Pixmap,
    /// Static transparent overlay with the dark coastline, drawn on top of the
    /// ownership layer so incremental region updates never damage it.
    coast_overlay: Pixmap,
    /// Transparent layer with pixel-art country borders.
    border_overlay: Pixmap,
    /// Transparent layer with the in-progress front overlays. Kept separate so
    /// advancing fronts never force a repaint of region fills and borders.
    front_overlay: Pixmap,
    region_paths: Vec<Path>,
    /// (region A, region B, path, world-space bounding box)
    border_paths: Vec<(usize, usize, Path, [f32; 4])>,
    /// Border-path indices touching each region.
    region_borders: Vec<Vec<usize>>,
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

fn region_color<C: CountryColor>(owner: Option<usize>, rid: usize, countries: &[C]) -> Color {
    let Some(cid) = owner else {
        // Unknown (unowned) lands are white on the map; a barely perceptible
        // paper tint keeps neighbouring polygons from merging into one blob.
        let shade = ((rid as u32).wrapping_mul(2_654_435_761) >> 30) & 0x3;
        let w = [244, 248, 250, 246][shade as usize];
        return Color::from_rgba8(w, w, w, 255);
    };
    let c = countries[cid].color();
    let (r, g, b) = (c[0] as f32, c[1] as f32, c[2] as f32);
    // Keep each region on a small, deterministic shade palette.
    let shade = ((rid as u32).wrapping_mul(2_654_435_761) >> 30) & 0x3;
    let v = [0.88, 0.94, 1.0, 1.06][shade as usize];
    Color::from_rgba8(
        posterized_channel(r, v),
        posterized_channel(g, v),
        posterized_channel(b, v),
        255,
    )
}

fn posterized_channel(channel: f32, brightness: f32) -> u8 {
    ((channel * brightness / 8.0).round() * 8.0).clamp(0.0, 248.0) as u8
}

fn fill_region<C: CountryColor>(
    pixmap: &mut Pixmap,
    region: &crate::data::RegionDef,
    path: &Path,
    rid: usize,
    owner: Option<usize>,
    countries: &[C],
    paint: &mut Paint<'_>,
    sx: f32,
    sy: f32,
) {
    paint.set_color(region_color(owner, rid, countries));
    pixmap.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);

    let bbox = region.bbox;
    if (bbox[2] - bbox[0]) * sx < 1.0 || (bbox[3] - bbox[1]) * sy < 1.0 {
        let x = (region.label[0] * sx).floor();
        let y = (region.label[1] * sy).floor();
        if let Some(pixel) = Rect::from_xywh(x, y, 1.0, 1.0) {
            pixmap.fill_rect(pixel, paint, Transform::identity(), None);
        }
    }
}

fn thin_stroke_base(width: f32) -> (Paint<'static>, Stroke) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(8, 12, 20, 70));
    paint.anti_alias = false;
    let stroke = Stroke {
        width,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    (paint, stroke)
}

fn thin_stroke(width: u32) -> (Paint<'static>, Stroke) {
    thin_stroke_base(1.0 * (width as f32 / SCALE))
}

fn border_stroke_base(width: f32) -> (Paint<'static>, Stroke) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(6, 10, 18, 245));
    paint.anti_alias = false;
    let stroke = Stroke {
        width,
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    (paint, stroke)
}

fn border_paint_and_stroke(width: u32) -> (Paint<'static>, Stroke) {
    border_stroke_base(3.8 * (width as f32 / SCALE))
}

fn ocean_background(width: u32, height: u32) -> Pixmap {
    let mut background = Pixmap::new(width, height).expect("failed to allocate map texture");
    background.fill(Color::from_rgba8(9, 22, 36, 255));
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
    // A restrained 4x4 ordered-dither pattern gives the sea a hand-pixeled
    // texture without introducing per-frame work or visible tile seams.
    const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    for (index, pixel) in background.data_mut().chunks_exact_mut(4).enumerate() {
        let x = index % width as usize;
        let y = index / width as usize;
        let threshold = BAYER[(y % 4) * 4 + x % 4];
        if threshold < 5 {
            pixel[0] = pixel[0].saturating_add(1);
            pixel[1] = pixel[1].saturating_add(2);
            pixel[2] = pixel[2].saturating_add(4);
        }
    }
    background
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

/// Clip a polygon ring to the half-plane `dot(p, dir) <= threshold`.
fn clip_halfplane(ring: &[[f32; 2]], dir: [f32; 2], threshold: f32) -> Vec<[f32; 2]> {
    if ring.len() < 3 {
        return Vec::new();
    }
    let side = |p: [f32; 2]| p[0] * dir[0] + p[1] * dir[1] - threshold;
    let mut out = Vec::with_capacity(ring.len() + 2);
    let mut prev = *ring.last().unwrap();
    let mut prev_v = side(prev);
    for &cur in ring {
        let cur_v = side(cur);
        let prev_in = prev_v <= 0.0;
        let cur_in = cur_v <= 0.0;
        if prev_in != cur_in {
            let t = prev_v / (prev_v - cur_v);
            out.push([
                prev[0] + (cur[0] - prev[0]) * t,
                prev[1] + (cur[1] - prev[1]) * t,
            ]);
        }
        if cur_in {
            out.push(cur);
        }
        prev = cur;
        prev_v = cur_v;
    }
    out
}

/// Clip a polygon ring to the band `low <= dot(p, dir) <= high`.
fn clip_band(ring: &[[f32; 2]], dir: [f32; 2], low: f32, high: f32) -> Vec<[f32; 2]> {
    let above = clip_halfplane(ring, [-dir[0], -dir[1]], -low);
    clip_halfplane(&above, dir, high)
}

fn clipped_region_path(
    region: &crate::data::RegionDef,
    dir: [f32; 2],
    low: f32,
    high: f32,
    sx: f32,
    sy: f32,
) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut any = false;
    for ring in &region.polys {
        let clipped = clip_band(ring, dir, low, high);
        if clipped.len() < 3 {
            continue;
        }
        pb.move_to(clipped[0][0] * sx, clipped[0][1] * sy);
        for p in &clipped[1..] {
            pb.line_to(p[0] * sx, p[1] * sy);
        }
        pb.close();
        any = true;
    }
    if any { pb.finish() } else { None }
}

fn paint_front_overlay_on(
    pixmap: &mut Pixmap,
    data: &MapData,
    front: &FrontView,
    sx: f32,
    sy: f32,
) {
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
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-5 {
        return;
    }
    let dir = [dx / len, dy / len];
    let (min, max) = projection_extent(region, dir);
    let threshold = min + (max - min) * p;
    let transform = Transform::identity();

    let [r, g, b] = front.color;
    let alpha = if front.naval { 188 } else { 208 };
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(r, g, b, alpha));
    paint.anti_alias = false;
    if let Some(path) = clipped_region_path(region, dir, f32::NEG_INFINITY, threshold, sx, sy) {
        pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }

    // A soft bright line where the two armies currently stand.
    let half = 2.0 / ((sx + sy) * 0.5).max(1.0);
    if let Some(line) = clipped_region_path(region, dir, threshold - half, threshold + half, sx, sy)
    {
        let mut edge = Paint::default();
        edge.set_color(Color::from_rgba8(255, 244, 214, 190));
        edge.anti_alias = false;
        pixmap.fill_path(&line, &edge, FillRule::Winding, transform, None);
    }
}

impl MapRenderer {
    pub fn new(data: &MapData) -> Self {
        let width: u32 = BASE_WIDTH;
        let height = ((width as f32 / data.aspect).round() as u32).max(2);
        let sx = width as f32 / data.aspect;
        let sy = height as f32;

        let region_paths: Vec<Path> = data
            .regions
            .iter()
            .map(|r| build_polygons(&r.polys, sx, sy).unwrap_or_else(empty_path))
            .collect();

        let border_paths: Vec<(usize, usize, Path, [f32; 4])> = data
            .borders
            .iter()
            .filter_map(|b| build_lines(&b.lines, sx, sy).map(|p| (b.a, b.b, p, b.bbox)))
            .collect();

        let mut region_borders = vec![Vec::new(); data.regions.len()];
        for (idx, (a, b, _, _)) in border_paths.iter().enumerate() {
            if *a < region_borders.len() {
                region_borders[*a].push(idx);
            }
            if *b < region_borders.len() {
                region_borders[*b].push(idx);
            }
        }

        let coast_path = build_lines(&data.coast, sx, sy);
        let mut background = ocean_background(width, height);

        // Soft glow along the coastline, baked into the background.
        if let Some(coast) = &coast_path {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(80, 160, 255, 26));
            paint.anti_alias = false;
            let stroke = Stroke {
                width: 10.5 * (width as f32 / SCALE),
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
            paint.anti_alias = false;
            let stroke = Stroke {
                width: 2.9 * (width as f32 / SCALE),
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Default::default()
            };
            coast_overlay.stroke_path(coast, &paint, &stroke, Transform::identity(), None);
        }

        let border_overlay = Pixmap::new(width, height).expect("failed to allocate border layer");
        let front_overlay = Pixmap::new(width, height).expect("failed to allocate front layer");
        let pixmap = background.clone();
        MapRenderer {
            width,
            height,
            base_sx: sx,
            base_sy: sy,
            pixmap,
            background,
            coast_overlay,
            border_overlay,
            front_overlay,
            region_paths,
            border_paths,
            region_borders,
            last_front_targets: Vec::new(),
        }
    }

    /// Full repaint. Only used on startup and reset.
    pub fn rebuild_full<C: CountryColor>(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[C],
    ) {
        self.pixmap
            .data_mut()
            .copy_from_slice(self.background.data());
        self.border_overlay.data_mut().fill(0);
        self.last_front_targets.clear();
        self.front_overlay.data_mut().fill(0);

        let (thin_paint, border_thin) = thin_stroke(self.width);
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = false;

        for rid in 0..data.regions.len() {
            let region = &data.regions[rid];
            let path = &self.region_paths[rid];
            fill_region(
                &mut self.pixmap,
                region,
                path,
                rid,
                owner[rid],
                countries,
                &mut fill_paint,
                self.base_sx,
                self.base_sy,
            );
            self.pixmap
                .stroke_path(path, &thin_paint, &border_thin, Transform::identity(), None);
        }

        let (border_paint, border_stroke) = border_paint_and_stroke(self.width);
        for (a, b, path, _) in &self.border_paths {
            if owner[*a] != owner[*b] {
                self.border_overlay.stroke_path(
                    path,
                    &border_paint,
                    &border_stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    fn padded_region_rect(&self, data: &MapData, rid: usize) -> ([usize; 2], [usize; 2]) {
        let b = data.regions[rid].bbox;
        let pad = 6.0;
        let x0 = (b[0] * self.base_sx - pad).floor().max(0.0) as usize;
        let y0 = (b[1] * self.base_sy - pad).floor().max(0.0) as usize;
        let x1 = ((b[2] * self.base_sx + pad).ceil() as usize + 1).min(self.width as usize);
        let y1 = ((b[3] * self.base_sy + pad).ceil() as usize + 1).min(self.height as usize);
        ([x0, y0], [x1.max(x0), y1.max(y0)])
    }

    /// Repaint changed regions and the borders touching them. Returns small
    /// dirty rectangles for partial texture uploads.
    pub fn update<C: CountryColor>(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[C],
        dirty: &[usize],
    ) -> Vec<([usize; 2], [usize; 2])> {
        let n = data.regions.len();
        let mut marked = vec![false; n];
        let mut ids = Vec::new();
        for &rid in dirty {
            if rid < n && !marked[rid] {
                marked[rid] = true;
                ids.push(rid);
            }
        }
        if ids.is_empty() {
            return Vec::new();
        }

        let has_small_region = ids.iter().any(|&rid| {
            let bbox = data.regions[rid].bbox;
            (bbox[2] - bbox[0]) * self.base_sx < 2.0 || (bbox[3] - bbox[1]) * self.base_sy < 2.0
        });
        if has_small_region {
            // Tiny polygons can share the same raster pixels; redraw them in
            // canonical map order instead of patching only the captured path.
            let front_overlay = self.front_overlay.clone();
            let front_targets = self.last_front_targets.clone();
            self.rebuild_full(data, owner, countries);
            self.front_overlay = front_overlay;
            self.last_front_targets = front_targets;
            return vec![([0, 0], [self.width as usize, self.height as usize])];
        }

        let (thin_paint, border_thin) = thin_stroke(self.width);
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = false;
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

        let region_rects: Vec<([usize; 2], [usize; 2])> = ids
            .iter()
            .map(|&rid| self.padded_region_rect(data, rid))
            .filter(|(min, max)| max[0] > min[0] && max[1] > min[1])
            .collect();

        // Rebuild the dark border overlay in every rect touched by this
        // update. Clearing everything first avoids erasing neighbouring
        // borders that are not part of the affected regions.
        let mut rects = region_rects;

        let mut seen_border = vec![false; self.border_paths.len()];
        let mut borders_to_draw = Vec::new();
        for &rid in &ids {
            for &bi in &self.region_borders[rid] {
                if !seen_border[bi] {
                    seen_border[bi] = true;
                    borders_to_draw.push(bi);
                    rects.push(self.padded_bbox_rect(self.border_paths[bi].3));
                }
            }
        }
        // Also redraw any border that passes through a rect we'll clear,
        // so clearing doesn't erase unrelated borders. New rects may expose
        // further borders, so keep scanning until stable.
        let mut i = 0;
        while i < rects.len() {
            let (rmin, rmax) = rects[i];
            i += 1;
            for (bi, (_, _, _, bbox)) in self.border_paths.iter().enumerate() {
                if seen_border[bi] {
                    continue;
                }
                let b = self.padded_bbox_rect(*bbox);
                if rects_overlap(rmin, rmax, b.0, b.1) {
                    seen_border[bi] = true;
                    borders_to_draw.push(bi);
                    rects.push(b);
                }
            }
        }
        for &(min, max) in &rects {
            clear_pixmap_rect(&mut self.border_overlay, min, max);
        }

        let (border_paint, border_stroke) = border_paint_and_stroke(self.width);
        for bi in borders_to_draw {
            let (a, b, path, _) = &self.border_paths[bi];
            if owner[*a] != owner[*b] {
                self.border_overlay.stroke_path(
                    path,
                    &border_paint,
                    &border_stroke,
                    Transform::identity(),
                    None,
                );
            }
        }
        rects
    }

    fn padded_bbox_rect(&self, b: [f32; 4]) -> ([usize; 2], [usize; 2]) {
        let pad = 8.0;
        let x0 = (b[0] * self.base_sx - pad).floor().max(0.0) as usize;
        let y0 = (b[1] * self.base_sy - pad).floor().max(0.0) as usize;
        let x1 = ((b[2] * self.base_sx + pad).ceil() as usize + 1).min(self.width as usize);
        let y1 = ((b[3] * self.base_sy + pad).ceil() as usize + 1).min(self.height as usize);
        ([x0, y0], [x1.max(x0), y1.max(y0)])
    }

    /// Redraw the transparent front layer for the current set of active
    /// fronts. Returns dirty rectangles for partial texture uploads.
    pub fn update_fronts(
        &mut self,
        data: &MapData,
        fronts: &[FrontView],
    ) -> Vec<([usize; 2], [usize; 2])> {
        let mut affected: Vec<usize> = self.last_front_targets.clone();
        for f in fronts {
            if f.target < data.regions.len() && !affected.contains(&f.target) {
                affected.push(f.target);
            }
        }
        self.last_front_targets = fronts.iter().map(|f| f.target).collect();
        if affected.is_empty() {
            return Vec::new();
        }

        let mut rects = Vec::new();
        for &rid in &affected {
            let (min, max) = self.padded_region_rect(data, rid);
            if max[0] <= min[0] || max[1] <= min[1] {
                continue;
            }
            clear_pixmap_rect(&mut self.front_overlay, min, max);
            rects.push((min, max));
        }

        let sx = self.base_sx;
        let sy = self.base_sy;
        for front in fronts {
            if front.target >= data.regions.len() {
                continue;
            }
            paint_front_overlay_on(&mut self.front_overlay, data, front, sx, sy);
        }
        rects
    }

    pub fn image(&self) -> ColorImage {
        image_from_pixmap(&self.pixmap, self.width, self.height)
    }

    pub fn coast_image(&self) -> ColorImage {
        image_from_pixmap(&self.coast_overlay, self.width, self.height)
    }

    pub fn border_image(&self) -> ColorImage {
        image_from_pixmap(&self.border_overlay, self.width, self.height)
    }

    pub fn front_overlay_image(&self) -> ColorImage {
        image_from_pixmap(&self.front_overlay, self.width, self.height)
    }

    /// Extract the sub-rectangle `[min, max)` for a partial texture upload.
    pub fn sub_image(&self, min: [usize; 2], max: [usize; 2]) -> ColorImage {
        sub_image_from_pixmap(&self.pixmap, self.width, min, max)
    }

    pub fn border_sub_image(&self, min: [usize; 2], max: [usize; 2]) -> ColorImage {
        sub_image_from_pixmap(&self.border_overlay, self.width, min, max)
    }

    pub fn front_sub_image(&self, min: [usize; 2], max: [usize; 2]) -> ColorImage {
        sub_image_from_pixmap(&self.front_overlay, self.width, min, max)
    }
}

fn rects_overlap(
    a_min: [usize; 2],
    a_max: [usize; 2],
    b_min: [usize; 2],
    b_max: [usize; 2],
) -> bool {
    a_min[0] < b_max[0] && b_min[0] < a_max[0] && a_min[1] < b_max[1] && b_min[1] < a_max[1]
}

fn clear_pixmap_rect(pixmap: &mut Pixmap, min: [usize; 2], max: [usize; 2]) {
    let w = pixmap.width() as usize;
    let h = pixmap.height() as usize;
    let stride = w * 4;
    let data = pixmap.data_mut();
    let x0 = min[0].min(w);
    let x1 = max[0].min(w);
    for y in min[1].min(h)..max[1].min(h) {
        let row = y * stride;
        data[row + x0 * 4..row + x1 * 4].fill(0);
    }
}

fn image_from_pixmap(pixmap: &Pixmap, width: u32, height: u32) -> ColorImage {
    ColorImage::from_rgba_premultiplied([width as usize, height as usize], pixmap.data())
}

fn sub_image_from_pixmap(
    pixmap: &Pixmap,
    width: u32,
    min: [usize; 2],
    max: [usize; 2],
) -> ColorImage {
    let (x0, y0) = (min[0], min[1]);
    let (x1, y1) = (max[0], max[1]);
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    let stride = width as usize * 4;
    let mut data = Vec::with_capacity(w * h * 4);
    let src = pixmap.data();
    for row in y0..y1 {
        let start = row * stride + x0 * 4;
        data.extend_from_slice(&src[start..start + w * 4]);
    }
    ColorImage::from_rgba_premultiplied([w, h], &data)
}

fn empty_path() -> Path {
    PathBuilder::new().finish().unwrap()
}

/// Helper used by the UI to turn a hex color into egui colors.
#[allow(dead_code)]
pub fn hex_color(s: &str) -> eframe::egui::Color32 {
    let [r, g, b] = crate::data::parse_hex(s);
    eframe::egui::Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::{CountryColor, posterized_channel, region_color};

    struct TestCountry([u8; 3]);

    impl CountryColor for TestCountry {
        fn color(&self) -> [u8; 3] {
            self.0
        }
    }

    #[test]
    fn pixel_art_palette_uses_eight_step_channels() {
        for value in (0..=255).step_by(7) {
            for brightness in [0.88, 0.94, 1.0, 1.06] {
                assert_eq!(posterized_channel(value as f32, brightness) % 8, 0);
            }
        }
    }

    #[test]
    fn unknown_unowned_regions_are_white() {
        let countries = [TestCountry([180, 40, 40]), TestCountry([40, 120, 200])];
        for rid in 0..64 {
            let c = region_color(None, rid, &countries);
            assert!(c.red() >= 0.95 && c.green() >= 0.95 && c.blue() >= 0.95);
            assert_eq!(c.alpha(), 1.0);
        }
        let owned = region_color(Some(0), 0, &countries);
        assert!(owned.red() < 0.95);
    }
}
