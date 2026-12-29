use serde::Deserialize;

#[derive(Deserialize, Clone)]
pub struct RegionDef {
    pub name: String,
    pub value: u32,
    pub label: [f32; 2],
    pub bbox: [f32; 4],
    pub polys: Vec<Vec<[f32; 2]>>,
    pub country: usize,
    /// Approximate geographic area in map units (sum of ring areas), filled at load time.
    #[serde(skip)]
    pub area: f32,
}

#[derive(Deserialize, Clone)]
pub struct CountryDef {
    #[allow(dead_code)]
    pub code: String,
    pub name: String,
    #[allow(dead_code)]
    pub name_en: String,
    pub color: String,
    pub label: [f32; 2],
    #[serde(default)]
    pub capital_name: String,
    #[serde(default)]
    pub capital_label: Option<[f32; 2]>,
}

#[derive(Deserialize, Clone)]
pub struct BorderDef {
    pub a: usize,
    pub b: usize,
    pub lines: Vec<Vec<[f32; 2]>>,
    /// World-space bounding box of `lines`, filled at load time.
    #[serde(skip)]
    pub bbox: [f32; 4],
}

impl BorderDef {
    fn compute_bbox(&mut self) {
        let mut bbox = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for line in &self.lines {
            for &p in line {
                bbox[0] = bbox[0].min(p[0]);
                bbox[1] = bbox[1].min(p[1]);
                bbox[2] = bbox[2].max(p[0]);
                bbox[3] = bbox[3].max(p[1]);
            }
        }
        if !bbox[0].is_finite() {
            bbox = [0.0; 4];
        }
        self.bbox = bbox;
    }
}

#[derive(Deserialize, Clone)]
pub struct MapData {
    pub aspect: f32,
    pub regions: Vec<RegionDef>,
    pub countries: Vec<CountryDef>,
    pub adj: Vec<Vec<usize>>,
    pub coast: Vec<Vec<[f32; 2]>>,
    pub borders: Vec<BorderDef>,
    /// Land neighbours only. Filled from `borders` plus very close polygons.
    #[serde(skip)]
    pub land_adj: Vec<Vec<usize>>,
    /// Neighbours reachable over open sea. Filled at load time.
    #[serde(skip)]
    pub sea_adj: Vec<Vec<usize>>,
    /// Uniform spatial grid over region bounding boxes, built at load time so
    /// per-frame hover tests and label anchoring do not scan all regions.
    #[serde(skip)]
    pub grid: Vec<Vec<usize>>,
}

pub const GRID_COLS: usize = 64;
pub const GRID_ROWS: usize = 64;

fn build_grid(data: &MapData) -> Vec<Vec<usize>> {
    let mut grid = vec![Vec::new(); GRID_COLS * GRID_ROWS];
    let cw = (data.aspect / GRID_COLS as f32).max(f32::EPSILON);
    let ch = 1.0 / GRID_ROWS as f32;
    for (rid, r) in data.regions.iter().enumerate() {
        let b = r.bbox;
        let x0 = ((b[0] / cw).floor().max(0.0) as usize).min(GRID_COLS - 1);
        let x1 = ((b[2] / cw).floor().max(0.0) as usize).min(GRID_COLS - 1);
        let y0 = ((b[1] / ch).floor().max(0.0) as usize).min(GRID_ROWS - 1);
        let y1 = ((b[3] / ch).floor().max(0.0) as usize).min(GRID_ROWS - 1);
        for gy in y0..=y1 {
            for gx in x0..=x1 {
                grid[gy * GRID_COLS + gx].push(rid);
            }
        }
    }
    grid
}

pub fn load_map() -> MapData {
    let mut data: MapData = serde_json::from_str(include_str!("../../assets/europe.json"))
        .expect("assets/europe.json is missing or malformed");
    for border in &mut data.borders {
        border.compute_bbox();
    }
    for region in &mut data.regions {
        region.area = region.polys.iter().map(|ring| ring_area(ring)).sum::<f32>();
    }
    let (land_adj, sea_adj) = compute_links(&data);
    data.land_adj = land_adj;
    data.sea_adj = sea_adj;
    data.grid = build_grid(&data);
    data
}

/// Absolute area of a polygon ring using the shoelace formula.
fn ring_area(ring: &[[f32; 2]]) -> f32 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut twice = 0.0_f64;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        twice += a[0] as f64 * b[1] as f64 - b[0] as f64 * a[1] as f64;
    }
    (twice * 0.5).abs() as f32
}

/// Distance between two points.
fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

/// Closest point on segment `ab` to `p`.
fn closest_on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len2 = dx * dx + dy * dy;
    if len2 <= f32::EPSILON {
        return a;
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0);
    [a[0] + dx * t, a[1] + dy * t]
}

fn segments_cross(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> bool {
    let cross = |o: [f32; 2], p: [f32; 2], q: [f32; 2]| {
        (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0])
    };
    let d1 = cross(a, b, c);
    let d2 = cross(a, b, d);
    let d3 = cross(c, d, a);
    let d4 = cross(c, d, b);
    ((d1 > 0.0) != (d2 > 0.0)) && ((d3 > 0.0) != (d4 > 0.0))
}

/// Approximate the closest pair of points between two region boundaries.
fn closest_points(a: &RegionDef, b: &RegionDef) -> (f32, [f32; 2], [f32; 2]) {
    let mut best = (f32::INFINITY, [0.0; 2], [0.0; 2]);
    for ra in &a.polys {
        if ra.len() < 2 {
            continue;
        }
        for rb in &b.polys {
            if rb.len() < 2 {
                continue;
            }
            for (i, &pa) in ra.iter().enumerate() {
                let pa2 = ra[(i + 1) % ra.len()];
                for (j, &pb) in rb.iter().enumerate() {
                    let pb2 = rb[(j + 1) % rb.len()];
                    if segments_cross(pa, pa2, pb, pb2) {
                        return (0.0, pa, pb);
                    }
                    let candidates = [
                        (pa, closest_on_segment(pa, pb, pb2)),
                        (pa2, closest_on_segment(pa2, pb, pb2)),
                        (closest_on_segment(pb, pa, pa2), pb),
                        (closest_on_segment(pb2, pa, pa2), pb2),
                    ];
                    for (p, q) in candidates {
                        let d = dist2(p, q);
                        if d < best.0 {
                            best = (d, p, q);
                        }
                    }
                }
            }
        }
    }
    (best.0.sqrt(), best.1, best.2)
}

fn point_in_region(region: &RegionDef, p: [f32; 2]) -> bool {
    region
        .polys
        .iter()
        .any(|poly| point_in_poly(poly, p[0], p[1]))
}

/// True when a straight line between the closest shores crosses no third
/// country. This keeps naval links to real sea routes instead of any pair of
/// regions that happens to be less than 110 km apart.
fn sea_route_open(data: &MapData, a: usize, b: usize, from: [f32; 2], to: [f32; 2]) -> bool {
    const SAMPLES: usize = 9;
    for k in 1..=SAMPLES {
        let t = k as f32 / (SAMPLES + 1) as f32;
        let p = [
            from[0] + (to[0] - from[0]) * t,
            from[1] + (to[1] - from[1]) * t,
        ];
        for (rid, region) in data.regions.iter().enumerate() {
            if rid == a || rid == b {
                continue;
            }
            let bb = region.bbox;
            if p[0] < bb[0] || p[0] > bb[2] || p[1] < bb[1] || p[1] > bb[3] {
                continue;
            }
            if point_in_region(region, p) {
                return false;
            }
        }
    }
    true
}

fn compute_links(data: &MapData) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let n = data.regions.len();
    let mut land = vec![vec![false; n]; n];
    for border in &data.borders {
        land[border.a][border.b] = true;
        land[border.b][border.a] = true;
    }

    let mut land_adj = vec![Vec::new(); n];
    let mut sea_adj = vec![Vec::new(); n];
    for i in 0..n {
        for &j in &data.adj[i] {
            if j <= i {
                continue;
            }
            // Every region pair matters, including regions of the same
            // initial country: after conquest a border can appear anywhere.
            if land[i][j] {
                land_adj[i].push(j);
                land_adj[j].push(i);
                continue;
            }
            let (distance, pa, pb) = closest_points(&data.regions[i], &data.regions[j]);
            // A tiny gap is a simplification artefact of a real land border.
            if distance < 0.004 {
                land_adj[i].push(j);
                land_adj[j].push(i);
            } else if sea_route_open(data, i, j, pa, pb) {
                sea_adj[i].push(j);
                sea_adj[j].push(i);
            }
        }
    }
    (land_adj, sea_adj)
}

pub fn parse_hex(s: &str) -> [u8; 3] {
    let s = s.trim_start_matches('#');
    let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(128);
    let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(128);
    let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(128);
    [r, g, b]
}

/// Palette used for countries created by the player.
pub const NEW_COLORS: &[&str] = &[
    "#ff6b6b", "#ffd93d", "#6bcb77", "#4d96ff", "#c77dff", "#ff9f1c", "#2ec4b6", "#e71d36",
    "#8ac926", "#1982c4", "#ff595e", "#6a4c93", "#f72585", "#4cc9f0", "#b5179e", "#80ed99",
    "#f4a261", "#4361ee", "#e9c46a", "#2a9d8f", "#fb8500", "#a8dadc", "#7b2cbf", "#06d6a0",
];

/// Point-in-polygon test (ray casting).
fn point_in_poly(poly: &[[f32; 2]], x: f32, y: f32) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (poly[i][0], poly[i][1]);
        let (xj, yj) = (poly[j][0], poly[j][1]);
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Find the region under a world-space point. If several overlap (enclaves),
/// the smallest one wins.
pub fn region_at(data: &MapData, x: f32, y: f32) -> Option<usize> {
    if x < 0.0 || y < 0.0 || x > data.aspect || y > 1.0 {
        return None;
    }
    let test = |i: usize, best: &mut Option<(usize, f32)>| {
        let r = &data.regions[i];
        let b = r.bbox;
        if x < b[0] || x > b[2] || y < b[1] || y > b[3] {
            return;
        }
        if r.polys.iter().any(|poly| point_in_poly(poly, x, y)) {
            let area = (b[2] - b[0]) * (b[3] - b[1]);
            if best.map_or(true, |(_, a)| area < a) {
                *best = Some((i, area));
            }
        }
    };
    let mut best: Option<(usize, f32)> = None;
    if data.grid.is_empty() {
        for i in 0..data.regions.len() {
            test(i, &mut best);
        }
        return best.map(|(i, _)| i);
    }
    let gx = ((x / data.aspect) * GRID_COLS as f32)
        .floor()
        .clamp(0.0, (GRID_COLS - 1) as f32) as usize;
    let gy = (y * GRID_ROWS as f32)
        .floor()
        .clamp(0.0, (GRID_ROWS - 1) as f32) as usize;
    for &i in &data.grid[gy * GRID_COLS + gx] {
        test(i, &mut best);
    }
    best.map(|(i, _)| i)
}
