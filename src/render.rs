use eframe::egui::ColorImage;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path,
    PathBuilder, Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::data::MapData;
use crate::game::{Country, FrontView};

const SCALE: f32 = 1600.0;
pub const BASE_WIDTH: u32 = 1600;

// Screen-space stroke widths (in points, multiplied by DPR) for zoomed views.
// They match the base map's appearance at the zoom threshold and stay clearly
// visible instead of becoming hairline-thin when zooming in.
const VIEW_THIN_PX: f32 = 1.0;
const VIEW_BORDER_PX: f32 = 2.8;
// Region fills are stroked with their own color underneath the outlines to
// seal anti-aliasing seams and tiny polygon gaps between neighbours.
const VIEW_SEAL_PX: f32 = 2.8;
const VIEW_COAST_PX: f32 = 2.4;
const VIEW_COAST_GLOW_PX: f32 = 8.0;
const VIEW_FRONT_LINE_PX: f32 = 2.0;

/// A zoomed-in view rendered directly at screen resolution, so the map stays
/// sharp instead of being stretched from the base texture.
#[derive(Clone, Copy, Debug)]
pub struct ViewParams {
    pub width: u32,
    pub height: u32,
    pub kx: f32,
    pub ky: f32,
    pub tx: f32,
    pub ty: f32,
    /// Visible world rectangle `[x0, y0, x1, y1]`.
    pub world: [f32; 4],
    pub dpr: f32,
}

impl ViewParams {
    pub fn approx_eq(&self, other: &ViewParams) -> bool {
        self.width == other.width
            && self.height == other.height
            && (self.kx - other.kx).abs() < 1e-5
            && (self.ky - other.ky).abs() < 1e-5
            && (self.tx - other.tx).abs() < 1e-3
            && (self.ty - other.ty).abs() < 1e-3
    }

    fn scale(&self) -> f32 {
        ((self.kx + self.ky) * 0.5).max(1e-6)
    }

    fn transform(&self) -> Transform {
        Transform::from_row(self.kx, 0.0, 0.0, self.ky, self.tx, self.ty)
    }
}

struct ViewCache {
    params: ViewParams,
    pixmap: Pixmap,
    coast_overlay: Pixmap,
    mask: Mask,
    last_front_targets: Vec<usize>,
}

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
    /// World-space bounding boxes of the individual coastline lines, used to
    /// cull coastline strokes when rendering a zoomed-in viewport.
    coast_line_bboxes: Vec<[f32; 4]>,
    region_paths: Vec<Path>,
    border_paths: Vec<(usize, usize, Path)>,
    /// Border-path indices touching each region.
    region_borders: Vec<Vec<usize>>,
    /// Reused coverage mask for in-progress front overlays.
    mask: Mask,
    /// Targets painted with a front overlay on the previous update, so their
    /// overlay can be erased when the front moves or ends.
    last_front_targets: Vec<usize>,
    view: Option<ViewCache>,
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

fn thin_stroke_base(width: f32) -> (Paint<'static>, Stroke) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(8, 12, 20, 70));
    paint.anti_alias = true;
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
    paint.set_color(Color::from_rgba8(6, 10, 18, 235));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_join: LineJoin::Round,
        line_cap: LineCap::Round,
        ..Default::default()
    };
    (paint, stroke)
}

fn border_paint_and_stroke(width: u32) -> (Paint<'static>, Stroke) {
    border_stroke_base(2.8 * (width as f32 / SCALE))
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
    half_thickness: f32,
) -> Option<Path> {
    let c = [dir[0] * threshold * scale_x, dir[1] * threshold * scale_y];
    let n = [-dir[1], dir[0]];
    let l = w.max(h) * 2.0;
    let t = half_thickness;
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

fn paint_front_overlay_on(
    pixmap: &mut Pixmap,
    mask: &mut Mask,
    region_paths: &[Path],
    data: &MapData,
    front: &FrontView,
    sx: f32,
    sy: f32,
    base_w: f32,
    base_h: f32,
    transform: Transform,
    half_thickness: f32,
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
    let path = &region_paths[front.target];

    let Some(clip) = half_plane_path(dir, threshold, sx, sy, base_w, base_h) else {
        return;
    };
    mask.clear();
    mask.fill_path(&clip, FillRule::Winding, true, transform);

    let [r, g, b] = front.color;
    let alpha = if front.naval { 188 } else { 208 };
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(r, g, b, alpha));
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, Some(mask));

    // A soft bright line where the two armies currently stand.
    if let Some(line) = front_line_path(dir, threshold, sx, sy, base_w, base_h, half_thickness) {
        mask.clear();
        mask.fill_path(&line, FillRule::Winding, true, transform);
        let mut edge = Paint::default();
        edge.set_color(Color::from_rgba8(255, 244, 214, 190));
        edge.anti_alias = true;
        pixmap.fill_path(path, &edge, FillRule::Winding, transform, Some(mask));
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
        let coast_line_bboxes: Vec<[f32; 4]> = data
            .coast
            .iter()
            .map(|line| {
                let mut b = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
                for p in line {
                    b[0] = b[0].min(p[0]);
                    b[1] = b[1].min(p[1]);
                    b[2] = b[2].max(p[0]);
                    b[3] = b[3].max(p[1]);
                }
                b
            })
            .collect();

        // Ocean background with a subtle vertical gradient.
        let mut background = ocean_background(width, height);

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
            base_sx: sx,
            base_sy: sy,
            pixmap,
            background,
            coast_overlay,
            coast_line_bboxes,
            region_paths,
            border_paths,
            region_borders,
            mask,
            last_front_targets: Vec::new(),
            view: None,
        }
    }

    /// Compute the screen-aligned viewport transform for the currently visible
    /// part of the map.
    pub fn make_view_params(
        &self,
        rect_min: [f32; 2],
        rect_size: [f32; 2],
        ppp: f32,
        map_origin: [f32; 2],
        map_scale: f32,
    ) -> ViewParams {
        let wx0 = (rect_min[0] - map_origin[0]) / map_scale;
        let wy0 = (rect_min[1] - map_origin[1]) / map_scale;
        let vis_w = (rect_size[0] / map_scale).max(1e-4);
        let vis_h = (rect_size[1] / map_scale).max(1e-4);
        let out_w = (rect_size[0] * ppp).round().max(1.0) as u32;
        let out_h = (rect_size[1] * ppp).round().max(1.0) as u32;
        let px_per_wx = out_w as f32 / vis_w;
        let px_per_wy = out_h as f32 / vis_h;
        ViewParams {
            width: out_w,
            height: out_h,
            kx: px_per_wx / self.base_sx,
            ky: px_per_wy / self.base_sy,
            tx: -wx0 * px_per_wx,
            ty: -wy0 * px_per_wy,
            world: [wx0, wy0, wx0 + vis_w, wy0 + vis_h],
            dpr: ppp,
        }
    }

    fn world_bbox_visible(bbox: [f32; 4], world: [f32; 4]) -> bool {
        bbox[2] >= world[0] && bbox[0] <= world[2] && bbox[3] >= world[1] && bbox[1] <= world[3]
    }

    fn build_view_coast(&self, data: &MapData, world: [f32; 4]) -> Option<Path> {
        let mut pb = PathBuilder::new();
        let mut any = false;
        for (i, line) in data.coast.iter().enumerate() {
            let Some(&b) = self.coast_line_bboxes.get(i) else {
                continue;
            };
            if !Self::world_bbox_visible(b, world) || line.len() < 2 {
                continue;
            }
            pb.move_to(line[0][0] * self.base_sx, line[0][1] * self.base_sy);
            for p in &line[1..] {
                pb.line_to(p[0] * self.base_sx, p[1] * self.base_sy);
            }
            any = true;
        }
        if any { pb.finish() } else { None }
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
                paint_front_overlay_on(
                    &mut self.pixmap,
                    &mut self.mask,
                    &self.region_paths,
                    data,
                    front,
                    sx,
                    sy,
                    self.width as f32,
                    self.height as f32,
                    Transform::identity(),
                    2.0,
                );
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

    /// Render the visible part of the map at screen resolution.
    pub fn rebuild_view(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[Country],
        fronts: &[FrontView],
        params: ViewParams,
    ) {
        let w = params.width;
        let h = params.height;
        let transform = params.transform();
        let k = params.scale();
        let dpr = params.dpr.max(0.1);

        // Ocean background with the coastline glow, visible only in this view.
        let mut background = ocean_background(w, h);
        let coast = self.build_view_coast(data, params.world);
        if let Some(coast) = &coast {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(80, 160, 255, 26));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: VIEW_COAST_GLOW_PX * dpr / k,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            background.stroke_path(coast, &paint, &stroke, transform, None);
        }

        // Dark coastline stays on a separate layer so incremental updates can
        // repaint ownership without touching it.
        let mut coast_overlay = Pixmap::new(w, h).expect("failed to allocate coast layer");
        if let Some(coast) = &coast {
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(5, 10, 18, 245));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: VIEW_COAST_PX * dpr / k,
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Default::default()
            };
            coast_overlay.stroke_path(coast, &paint, &stroke, transform, None);
        }

        let mut pixmap = background.clone();
        let mut mask = Mask::new(w, h).expect("failed to allocate mask");

        let (thin_paint, thin_stroke) = thin_stroke_base(VIEW_THIN_PX * dpr / k);
        let (border_paint, border_stroke) = border_stroke_base(VIEW_BORDER_PX * dpr / k);
        let seal_stroke = Stroke {
            width: VIEW_SEAL_PX * dpr / k,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = true;

        let visible: Vec<bool> = data
            .regions
            .iter()
            .map(|r| Self::world_bbox_visible(r.bbox, params.world))
            .collect();

        // Fills first, with a same-color stroke that closes seams between
        // adjacent region polygons.
        for rid in 0..data.regions.len() {
            if !visible[rid] {
                continue;
            }
            fill_paint.set_color(region_color(owner[rid], rid, countries));
            let path = &self.region_paths[rid];
            pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
            pixmap.stroke_path(path, &fill_paint, &seal_stroke, transform, None);
        }
        // Subtle internal region outlines go on top of all fills.
        for rid in 0..data.regions.len() {
            if !visible[rid] {
                continue;
            }
            pixmap.stroke_path(
                &self.region_paths[rid],
                &thin_paint,
                &thin_stroke,
                transform,
                None,
            );
        }

        let line_half = VIEW_FRONT_LINE_PX * dpr / k;
        for front in fronts {
            if visible.get(front.target).copied().unwrap_or(false) {
                paint_front_overlay_on(
                    &mut pixmap,
                    &mut mask,
                    &self.region_paths,
                    data,
                    front,
                    self.base_sx,
                    self.base_sy,
                    self.width as f32,
                    self.height as f32,
                    transform,
                    line_half,
                );
            }
        }

        for (a, b, path) in &self.border_paths {
            if owner[*a] == owner[*b] {
                continue;
            }
            let vis_a = visible.get(*a).copied().unwrap_or(false);
            let vis_b = visible.get(*b).copied().unwrap_or(false);
            if !vis_a && !vis_b {
                continue;
            }
            pixmap.stroke_path(path, &border_paint, &border_stroke, transform, None);
        }

        let last_front_targets = fronts.iter().map(|f| f.target).collect();
        self.view = Some(ViewCache {
            params,
            pixmap,
            coast_overlay,
            mask,
            last_front_targets,
        });
    }

    /// Incrementally update the active zoomed view. Works like `update`, but
    /// in screen-resolution viewport coordinates.
    pub fn update_view(
        &mut self,
        data: &MapData,
        owner: &[Option<usize>],
        countries: &[Country],
        dirty: &[usize],
        fronts: &[FrontView],
    ) -> Option<([usize; 2], [usize; 2])> {
        let params = self.view.as_ref()?.params;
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
        for &rid in &self.view.as_ref().unwrap().last_front_targets {
            mark(rid, &mut marked, &mut ids);
        }
        for front in fronts {
            mark(front.target, &mut marked, &mut ids);
        }
        self.view.as_mut().unwrap().last_front_targets =
            fronts.iter().map(|f| f.target).collect();
        if ids.is_empty() {
            return None;
        }

        let mut active_flag = vec![false; n];
        let mut active = Vec::new();
        for &rid in &ids {
            if let Some(r) = data.regions.get(rid) {
                if Self::world_bbox_visible(r.bbox, params.world) {
                    active_flag[rid] = true;
                    active.push(rid);
                }
            }
        }
        if active.is_empty() {
            return None;
        }

        let transform = params.transform();
        let k = params.scale();
        let dpr = params.dpr.max(0.1);
        let (base_sx, base_sy) = (self.base_sx, self.base_sy);
        let (base_w, base_h) = (self.width as f32, self.height as f32);

        let (thin_paint, thin_stroke) = thin_stroke_base(VIEW_THIN_PX * dpr / k);
        let (border_paint, border_stroke) = border_stroke_base(VIEW_BORDER_PX * dpr / k);
        let seal_stroke = Stroke {
            width: VIEW_SEAL_PX * dpr / k,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Default::default()
        };
        let mut erase_stroke = border_stroke.clone();
        erase_stroke.width *= 1.15;

        let region_paths = &self.region_paths;
        let border_paths = &self.border_paths;
        let region_borders = &self.region_borders;
        let view = self.view.as_mut().unwrap();
        let pixmap = &mut view.pixmap;
        let mask = &mut view.mask;

        let mut fill_paint = Paint::default();
        fill_paint.anti_alias = true;

        // 1. Opaque base fill for every affected region, plus a same-color
        //    stroke that seals seams along its boundary.
        for &rid in &active {
            fill_paint.set_color(region_color(owner[rid], rid, countries));
            let path = &region_paths[rid];
            pixmap.fill_path(path, &fill_paint, FillRule::Winding, transform, None);
            pixmap.stroke_path(path, &fill_paint, &seal_stroke, transform, None);
        }
        // 1b. Subtle internal region outlines on top of all fills.
        for &rid in &active {
            pixmap.stroke_path(
                &region_paths[rid],
                &thin_paint,
                &thin_stroke,
                transform,
                None,
            );
        }

        // 2. In-progress captures drawn over the base fill of their target.
        let line_half = VIEW_FRONT_LINE_PX * dpr / k;
        for front in fronts {
            if active_flag.get(front.target).copied().unwrap_or(false) {
                paint_front_overlay_on(
                    pixmap,
                    mask,
                    region_paths,
                    data,
                    front,
                    base_sx,
                    base_sy,
                    base_w,
                    base_h,
                    transform,
                    line_half,
                );
            }
        }

        // 3. Borders touching any affected region.
        let mut seen_border = vec![false; border_paths.len()];
        for &rid in &active {
            for &bi in &region_borders[rid] {
                if seen_border[bi] {
                    continue;
                }
                seen_border[bi] = true;
                let (a, b, path) = &border_paths[bi];
                if owner[*a] != owner[*b] {
                    pixmap.stroke_path(path, &border_paint, &border_stroke, transform, None);
                } else {
                    fill_paint.set_color(region_color(owner[*a], *a, countries));
                    pixmap.stroke_path(path, &fill_paint, &erase_stroke, transform, None);
                    pixmap.stroke_path(path, &thin_paint, &thin_stroke, transform, None);
                }
            }
        }

        // Bounding box in view pixels, clipped to the viewport.
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let eff_sx = base_sx * params.kx;
        let eff_sy = base_sy * params.ky;
        for &rid in &active {
            let b = data.regions[rid].bbox;
            min_x = min_x.min(b[0] * eff_sx + params.tx);
            min_y = min_y.min(b[1] * eff_sy + params.ty);
            max_x = max_x.max(b[2] * eff_sx + params.tx);
            max_y = max_y.max(b[3] * eff_sy + params.ty);
        }
        let pad = 4.0 * dpr.max(1.0);
        let x0 = (min_x - pad).floor().max(0.0) as usize;
        let y0 = (min_y - pad).floor().max(0.0) as usize;
        let x1 = ((max_x + pad).ceil() as usize + 1).min(params.width as usize);
        let y1 = ((max_y + pad).ceil() as usize + 1).min(params.height as usize);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some(([x0, y0], [x1, y1]))
    }

    pub fn view_image(&self) -> ColorImage {
        let view = self.view.as_ref().expect("view not built");
        ColorImage::from_rgba_premultiplied(
            [view.params.width as usize, view.params.height as usize],
            view.pixmap.data(),
        )
    }

    pub fn view_coast_image(&self) -> ColorImage {
        let view = self.view.as_ref().expect("view not built");
        ColorImage::from_rgba_premultiplied(
            [view.params.width as usize, view.params.height as usize],
            view.coast_overlay.data(),
        )
    }

    pub fn view_sub_image(&self, min: [usize; 2], max: [usize; 2]) -> ColorImage {
        let view = self.view.as_ref().expect("view not built");
        let (x0, y0) = (min[0], min[1]);
        let (x1, y1) = (max[0], max[1]);
        let w = x1.saturating_sub(x0);
        let h = y1.saturating_sub(y0);
        let stride = view.params.width as usize * 4;
        let mut data = Vec::with_capacity(w * h * 4);
        let src = view.pixmap.data();
        for row in y0..y1 {
            let start = row * stride + x0 * 4;
            data.extend_from_slice(&src[start..start + w * 4]);
        }
        ColorImage::from_rgba_premultiplied([w, h], &data)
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

#[cfg(test)]
mod view_tests {
    use super::*;
    use crate::game::Game;

    #[test]
    fn view_rebuild_and_update() {
        let mut g = Game::new(42);
        let mut r = MapRenderer::new(&g.data);
        let rect_min = [0.0f32, 0.0f32];
        let rect_size = [1200.0f32, 800.0f32];
        let aspect = g.data.aspect;
        let fit = 700.0f32;
        for zoom in [1.65f32, 4.0f32] {
            let scale = fit * zoom;
            let origin = [
                rect_min[0] + rect_size[0] * 0.5 - aspect * 0.5 * scale,
                rect_min[1] + rect_size[1] * 0.5 - 0.5 * scale,
            ];
            let params = r.make_view_params(rect_min, rect_size, 1.0, origin, scale);
            r.rebuild_view(&g.data, &g.owner, &g.countries, &[], params);
            assert_eq!(r.view_image().size, [1200, 800]);
            assert_eq!(r.view_coast_image().size, [1200, 800]);
        }

        let de = g.data.countries.iter().position(|c| c.code == "DE").unwrap();
        let fr = g.data.countries.iter().position(|c| c.code == "FR").unwrap();
        g.declare_war(de, fr);
        g.tick_day();
        let fronts = g.front_views();
        let dirty = std::mem::take(&mut g.dirty_regions);
        let rect = r.update_view(&g.data, &g.owner, &g.countries, &dirty, &fronts);
        if let Some((min, max)) = rect {
            let img = r.view_sub_image(min, max);
            assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
        }
    }
}

