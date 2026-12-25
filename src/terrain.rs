//! Procedural terrain detail that is revealed as the political map is zoomed in.
//!
//! Every feature is generated once at startup and stored in world coordinates.
//! At runtime only the features intersecting the current viewport are converted
//! to screen-space triangles, which keeps zooming and panning at full frame rate
//! while still allowing arbitrary zoom levels.

use std::f32::consts::{PI, TAU};

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::data::{MapData, RegionDef};

#[derive(Default)]
pub struct Terrain {
    fields: Vec<Field>,
    groves: Vec<Grove>,
    hills: Vec<Hill>,
    mountains: Vec<Mountain>,
    ravines: Vec<Ravine>,
    pits: Vec<Pit>,
}

struct Field {
    corners: [[f32; 2]; 4],
    bbox: [f32; 4],
    color: [u8; 3],
    stripe: u8,
    seed: u32,
}

struct Grove {
    center: [f32; 2],
    radius: f32,
    bbox: [f32; 4],
    count: u8,
    canopy: [u8; 3],
    seed: u32,
}

struct Hill {
    center: [f32; 2],
    rx: f32,
    ry: f32,
    angle: f32,
    bbox: [f32; 4],
    tint: [u8; 3],
}

struct Mountain {
    apex: [f32; 2],
    left: [f32; 2],
    right: [f32; 2],
    ridge: [f32; 2],
    snow: bool,
    snow_left: [f32; 2],
    snow_right: [f32; 2],
    snow_ridge: [f32; 2],
    bbox: [f32; 4],
    lit: [u8; 3],
    seed: u32,
}

struct Ravine {
    lines: Vec<Vec<[f32; 2]>>,
    bbox: [f32; 4],
    depth: f32,
}

struct Pit {
    center: [f32; 2],
    rx: f32,
    ry: f32,
    angle: f32,
    bbox: [f32; 4],
    quarry: bool,
}

// ---------------------------------------------------------------------------
// Deterministic noise and small utilities
// ---------------------------------------------------------------------------

fn rnd(seed: u32, salt: u32) -> f32 {
    let mut z = seed
        .wrapping_add(salt.wrapping_mul(0x9E37_79B9))
        .wrapping_add(0x7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB);
    z ^= z >> 31;
    (z >> 8) as f32 * (1.0 / 16_777_216.0)
}

fn hash_i32(ix: i32, iy: i32, seed: u32) -> f32 {
    let mut h = seed.wrapping_mul(0x9E37_79B1)
        ^ (ix as u32).wrapping_mul(0x85EB_CA6B)
        ^ (iy as u32).wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^= h >> 16;
    h as f32 / u32::MAX as f32
}

fn cell_seed(rid: usize, gx: i32, gy: i32, layer: u32) -> u32 {
    let mut h = (rid as u32).wrapping_mul(0x9E37_79B1)
        ^ (gx as u32).wrapping_mul(0x85EB_CA6B)
        ^ (gy as u32).wrapping_mul(0xC2B2_AE35)
        ^ layer.wrapping_mul(0x27D4_EB2F);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7FEB_352D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846C_A68B);
    h ^ (h >> 16)
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let xi = x.floor();
    let yi = y.floor();
    let tx = x - xi;
    let ty = y - yi;
    let sx = tx * tx * (3.0 - 2.0 * tx);
    let sy = ty * ty * (3.0 - 2.0 * ty);
    let ix = xi as i32;
    let iy = yi as i32;
    let a = hash_i32(ix, iy, seed);
    let b = hash_i32(ix + 1, iy, seed);
    let c = hash_i32(ix, iy + 1, seed);
    let d = hash_i32(ix + 1, iy + 1, seed);
    let top = a + (b - a) * sx;
    let bot = c + (d - c) * sx;
    top + (bot - top) * sy
}

fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    let mut total = 0.0;
    let mut amp = 0.55;
    let mut norm = 0.0;
    let mut f = 1.0;
    for oct in 0..3 {
        total += value_noise(x * f, y * f, seed.wrapping_add(oct * 1013)) * amp;
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    total / norm
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if (b - a).abs() < 1e-6 {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t)]
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        lerp(a[0] as f32, b[0] as f32, t) as u8,
        lerp(a[1] as f32, b[1] as f32, t) as u8,
        lerp(a[2] as f32, b[2] as f32, t) as u8,
    ]
}

fn shade_rgb(c: [u8; 3], f: f32) -> [u8; 3] {
    [
        (c[0] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[1] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[2] as f32 * f).clamp(0.0, 255.0) as u8,
    ]
}

fn rgba(c: [u8; 3], a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], a.clamp(0.0, 255.0).round() as u8)
}

// ---------------------------------------------------------------------------
// Elevation model
// ---------------------------------------------------------------------------

/// Major European mountain systems expressed as soft ridges in map coordinates.
/// Each entry is (polyline, half-width, strength).
const RANGES: &[(&[(f32, f32)], f32, f32)] = &[
    // Alps
    (
        &[
            (0.306, 0.761),
            (0.351, 0.739),
            (0.397, 0.725),
            (0.442, 0.721),
            (0.478, 0.730),
        ],
        0.041,
        1.00,
    ),
    // Pyrenees
    (
        &[(0.153, 0.788), (0.198, 0.806), (0.243, 0.815)],
        0.023,
        0.88,
    ),
    // Cantabrian mountains
    (
        &[(0.063, 0.770), (0.108, 0.767), (0.153, 0.779)],
        0.018,
        0.58,
    ),
    // Iberian ranges
    (
        &[(0.081, 0.860), (0.126, 0.851), (0.171, 0.847)],
        0.020,
        0.56,
    ),
    (
        &[(0.081, 0.923), (0.126, 0.910), (0.162, 0.896)],
        0.020,
        0.58,
    ),
    // Apennines
    (
        &[
            (0.360, 0.770),
            (0.397, 0.797),
            (0.433, 0.820),
            (0.460, 0.847),
            (0.496, 0.892),
            (0.505, 0.914),
        ],
        0.020,
        0.78,
    ),
    // Dinaric Alps and Hellenides
    (
        &[
            (0.451, 0.748),
            (0.487, 0.775),
            (0.523, 0.802),
            (0.550, 0.829),
            (0.577, 0.856),
            (0.604, 0.883),
        ],
        0.027,
        0.82,
    ),
    (&[(0.586, 0.874), (0.604, 0.905)], 0.020, 0.62),
    // Carpathians
    (
        &[
            (0.523, 0.671),
            (0.559, 0.653),
            (0.595, 0.662),
            (0.622, 0.685),
            (0.644, 0.707),
            (0.649, 0.730),
            (0.622, 0.743),
            (0.595, 0.734),
        ],
        0.025,
        0.78,
    ),
    // Sudetes
    (
        &[(0.451, 0.626), (0.478, 0.626), (0.505, 0.640)],
        0.016,
        0.50,
    ),
    // Rhodope
    (
        &[(0.622, 0.820), (0.658, 0.829), (0.685, 0.820)],
        0.020,
        0.62,
    ),
    // Scandinavian mountains
    (
        &[
            (0.523, 0.153),
            (0.496, 0.180),
            (0.460, 0.225),
            (0.433, 0.270),
            (0.415, 0.315),
            (0.379, 0.342),
            (0.351, 0.369),
            (0.342, 0.405),
            (0.370, 0.432),
        ],
        0.034,
        0.88,
    ),
    (
        &[(0.496, 0.225), (0.478, 0.297), (0.460, 0.351)],
        0.023,
        0.38,
    ),
    // Iceland
    (
        &[(0.081, 0.198), (0.117, 0.216), (0.090, 0.225)],
        0.027,
        0.66,
    ),
    // Scotland, Wales
    (
        &[(0.171, 0.486), (0.198, 0.459), (0.225, 0.459)],
        0.022,
        0.58,
    ),
    (&[(0.180, 0.558), (0.198, 0.567)], 0.018, 0.42),
    // Massif Central and Vosges
    (&[(0.261, 0.761), (0.288, 0.757)], 0.027, 0.50),
    (&[(0.315, 0.698), (0.360, 0.680)], 0.016, 0.42),
    // Anatolia
    (
        &[
            (0.721, 0.829),
            (0.775, 0.820),
            (0.829, 0.811),
            (0.883, 0.811),
        ],
        0.020,
        0.56,
    ),
    (
        &[
            (0.739, 0.892),
            (0.793, 0.892),
            (0.856, 0.883),
            (0.919, 0.874),
        ],
        0.027,
        0.68,
    ),
    // Eastern Anatolia and the Armenian highlands
    (
        &[(0.919, 0.820), (0.973, 0.793), (1.018, 0.793)],
        0.041,
        0.80,
    ),
    // Greater Caucasus
    (
        &[
            (0.854, 0.694),
            (0.897, 0.698),
            (0.942, 0.692),
            (0.991, 0.690),
            (1.042, 0.689),
            (1.077, 0.687),
        ],
        0.024,
        1.00,
    ),
    // Lesser Caucasus
    (
        &[
            (0.930, 0.754),
            (0.968, 0.748),
            (1.005, 0.739),
            (1.044, 0.733),
        ],
        0.018,
        0.46,
    ),
    // Zagros
    (
        &[
            (1.067, 0.819),
            (1.120, 0.834),
            (1.169, 0.836),
            (1.212, 0.825),
        ],
        0.034,
        0.62,
    ),
    // Elburz
    (
        &[
            (1.114, 0.771),
            (1.151, 0.764),
            (1.190, 0.761),
            (1.222, 0.725),
        ],
        0.024,
        0.66,
    ),
    // Kopet Dag
    (
        &[
            (1.234, 0.665),
            (1.271, 0.656),
            (1.318, 0.651),
            (1.363, 0.643),
        ],
        0.022,
        0.44,
    ),
    // Kazakh Uplands
    (
        &[
            (1.139, 0.391),
            (1.177, 0.374),
            (1.203, 0.367),
            (1.227, 0.394),
        ],
        0.052,
        0.26,
    ),
    // Mugodzhar Hills (southern continuation of the Urals)
    (
        &[
            (1.070, 0.399),
            (1.092, 0.413),
            (1.120, 0.423),
            (1.143, 0.435),
        ],
        0.024,
        0.30,
    ),
    // Afghan highlands
    (
        &[
            (1.369, 0.682),
            (1.393, 0.655),
            (1.409, 0.623),
            (1.417, 0.595),
        ],
        0.026,
        0.52,
    ),
    // Urals
    (
        &[
            (1.050, 0.370),
            (1.036, 0.335),
            (1.011, 0.292),
            (0.982, 0.254),
            (0.956, 0.212),
            (0.931, 0.170),
            (0.904, 0.112),
            (0.888, 0.061),
            (0.878, 0.036),
        ],
        0.022,
        0.68,
    ),
];

fn seg_dist(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((x - a.0) * dx + (y - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let px = a.0 + dx * t;
    let py = a.1 + dy * t;
    ((x - px) * (x - px) + (y - py) * (y - py)).sqrt()
}

/// Approximate elevation in arbitrary units, roughly 0.05 (low plains) .. 1.15 (high peaks).
fn elevation(x: f32, y: f32) -> f32 {
    let mut e = 0.08 + 0.12 * fbm(x * 5.0 + 1.3, y * 5.0 + 4.7, 11);
    let wobble = 0.85 + 0.30 * fbm(x * 38.0, y * 38.0, 9);
    for &(pts, width, peak) in RANGES {
        let mut dist = f32::INFINITY;
        for pair in pts.windows(2) {
            dist = dist.min(seg_dist(x, y, pair[0], pair[1]));
        }
        let d = dist / width;
        e += peak * (-d * d).exp() * 0.68 * wobble;
    }
    e.min(1.25)
}

fn farm_probability(e: f32, x: f32, y: f32) -> f32 {
    let low = 1.0 - smoothstep(0.20, 0.46, e);
    let fertile = 0.45 + 0.55 * smoothstep(0.28, 0.68, fbm(x * 8.0 + 3.1, y * 8.0 + 6.7, 21));
    let north = 0.58 + 0.42 * smoothstep(0.20, 0.34, y);
    (low * (0.34 + 0.62 * fertile) * north).clamp(0.0, 0.9)
}

fn hill_probability(e: f32, x: f32, y: f32) -> f32 {
    let h = smoothstep(0.24, 0.44, e) * (1.0 - 0.55 * smoothstep(0.72, 0.95, e));
    let roll = 0.5 + 0.5 * fbm(x * 11.0 + 8.1, y * 11.0 + 2.4, 27);
    ((0.015 + 0.88 * h) * (0.50 + 0.50 * roll)).clamp(0.0, 0.94)
}

fn mountain_probability(e: f32, x: f32, y: f32) -> f32 {
    let high = smoothstep(0.50, 0.74, e);
    let rough = 0.45 + 0.55 * fbm(x * 23.0 + 3.1, y * 23.0 + 8.7, 31);
    (high * (0.24 + 0.55 * rough)).clamp(0.0, 0.88)
}

fn grove_probability(e: f32, x: f32, y: f32) -> f32 {
    let forest = smoothstep(0.40, 0.68, fbm(x * 7.0 + 5.7, y * 7.0 + 1.9, 61));
    let mid = 1.0 - smoothstep(0.62, 0.85, e);
    let south = 1.0 - 0.35 * smoothstep(0.83, 0.93, y);
    ((0.04 + 0.52 * forest) * mid * south).clamp(0.0, 0.7)
}

fn ravine_probability(e: f32, x: f32, y: f32) -> f32 {
    let eroded = smoothstep(0.18, 0.38, e) * (1.0 - 0.70 * smoothstep(0.74, 0.95, e));
    let patch = 0.45 + 0.55 * fbm(x * 21.0 + 2.2, y * 21.0 + 7.4, 41);
    ((0.08 + 0.52 * eroded) * patch).clamp(0.0, 0.72)
}

fn pit_probability(e: f32, x: f32, y: f32) -> f32 {
    let cluster = smoothstep(0.50, 0.72, fbm(x * 11.0 + 4.3, y * 11.0 + 9.2, 51));
    let low_hill = 1.0 - smoothstep(0.55, 0.82, e);
    let local = 0.5 + 0.5 * fbm(x * 37.0 + 1.4, y * 37.0 + 5.6, 53);
    ((0.060 + 0.58 * cluster * low_hill) * local).clamp(0.0, 0.62)
}

// ---------------------------------------------------------------------------
// Point-in-region checks and world-space shape helpers
// ---------------------------------------------------------------------------

fn point_in_ring(ring: &[[f32; 2]], x: f32, y: f32) -> bool {
    if ring.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        let (xi, yi) = (ring[i][0], ring[i][1]);
        let (xj, yj) = (ring[j][0], ring[j][1]);
        if ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / (yj - yi) + xi) {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn region_contains(region: &RegionDef, x: f32, y: f32) -> bool {
    let b = region.bbox;
    if x < b[0] || x > b[2] || y < b[1] || y > b[3] {
        return false;
    }
    region.polys.iter().any(|ring| point_in_ring(ring, x, y))
}

/// Look up the region containing a world point through the spatial grid.
fn land_region_at(data: &MapData, x: f32, y: f32) -> Option<usize> {
    if x < 0.0 || y < 0.0 || x >= data.aspect || y >= 1.0 {
        return None;
    }
    let cw = data.aspect / crate::data::GRID_COLS as f32;
    let ch = 1.0 / crate::data::GRID_ROWS as f32;
    let gx = ((x / cw).floor() as usize).min(crate::data::GRID_COLS - 1);
    let gy = ((y / ch).floor() as usize).min(crate::data::GRID_ROWS - 1);
    for &rid in &data.grid[gy * crate::data::GRID_COLS + gx] {
        if region_contains(&data.regions[rid], x, y) {
            return Some(rid);
        }
    }
    None
}

fn is_land(data: &MapData, x: f32, y: f32) -> bool {
    land_region_at(data, x, y).is_some()
}

fn is_land_disc(data: &MapData, x: f32, y: f32, r: f32) -> bool {
    if !is_land(data, x, y) {
        return false;
    }
    for &(dx, dy) in &[
        (r, 0.0),
        (-r, 0.0),
        (0.0, r),
        (0.0, -r),
        (r * 0.71, r * 0.71),
        (-r * 0.71, r * 0.71),
        (r * 0.71, -r * 0.71),
        (-r * 0.71, -r * 0.71),
    ] {
        if !is_land(data, x + dx, y + dy) {
            return false;
        }
    }
    true
}

fn union_bbox(acc: &mut Option<[f32; 4]>, p: [f32; 2]) {
    match acc {
        Some(b) => {
            b[0] = b[0].min(p[0]);
            b[1] = b[1].min(p[1]);
            b[2] = b[2].max(p[0]);
            b[3] = b[3].max(p[1]);
        }
        None => *acc = Some([p[0], p[1], p[0], p[1]]),
    }
}

fn pad_bbox(mut b: [f32; 4], pad: f32) -> [f32; 4] {
    b[0] -= pad;
    b[1] -= pad;
    b[2] += pad;
    b[3] += pad;
    b
}

// ---------------------------------------------------------------------------
// Feature generation
// ---------------------------------------------------------------------------

const FIELD_CELL: f32 = 0.0072;
const GROVE_CELL: f32 = 0.017;
const HILL_CELL: f32 = 0.013;
const MOUNTAIN_CELL: f32 = 0.012;
const RAVINE_CELL: f32 = 0.024;
const PIT_CELL: f32 = 0.026;

const FIELD_PALETTE: [[u8; 3]; 8] = [
    [116, 146, 78],
    [132, 158, 86],
    [170, 152, 86],
    [186, 166, 100],
    [156, 140, 100],
    [96, 130, 74],
    [160, 152, 96],
    [128, 134, 88],
];

fn world_cells(data: &MapData, cell: f32) -> (i32, i32, i32, i32) {
    (
        0,
        (data.aspect / cell).ceil() as i32,
        0,
        (1.0 / cell).ceil() as i32,
    )
}

fn cell_point(seed: u32, gx: i32, gy: i32, cell: f32) -> [f32; 2] {
    let x = (gx as f32 + 0.15 + 0.70 * rnd(seed, 1)) * cell;
    let y = (gy as f32 + 0.15 + 0.70 * rnd(seed, 2)) * cell;
    [x, y]
}

/// Shared, slightly jittered corner of the field lattice. Adjacent fields use
/// the same corner point so the farmland forms a continuous patchwork.
fn field_vertex(gx: i32, gy: i32, cell: f32) -> [f32; 2] {
    let seed = cell_seed(0, gx, gy, 0x77);
    [
        (gx as f32 + (rnd(seed, 1) - 0.5) * 0.34) * cell,
        (gy as f32 + (rnd(seed, 2) - 0.5) * 0.34) * cell,
    ]
}

fn generate_fields(out: &mut Vec<Field>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, FIELD_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(1, gx, gy, 0x11);
            let p = [
                (gx as f32 + 0.5) * FIELD_CELL,
                (gy as f32 + 0.5) * FIELD_CELL,
            ];
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let e = elevation(p[0], p[1]);
            if rnd(seed, 3) > farm_probability(e, p[0], p[1]) {
                continue;
            }
            let corners = [
                field_vertex(gx, gy, FIELD_CELL),
                field_vertex(gx + 1, gy, FIELD_CELL),
                field_vertex(gx + 1, gy + 1, FIELD_CELL),
                field_vertex(gx, gy + 1, FIELD_CELL),
            ];
            if !corners.iter().all(|q| is_land(data, q[0], q[1])) {
                continue;
            }
            let mut push = |corners: [[f32; 2]; 4], salt: u32| {
                if !corners.iter().all(|q| is_land(data, q[0], q[1])) {
                    return;
                }
                let s = seed.wrapping_add(salt.wrapping_mul(0x9E37_79B9));
                let ci = (rnd(s, 8) * FIELD_PALETTE.len() as f32) as usize;
                let base = FIELD_PALETTE[ci.min(FIELD_PALETTE.len() - 1)];
                let color = shade_rgb(base, 0.92 + 0.16 * rnd(s, 9));
                let stripe = match (rnd(s, 10) * 100.0) as u32 {
                    0..=45 => 0,
                    46..=72 => 1,
                    _ => 2,
                };
                let mut bb: Option<[f32; 4]> = None;
                for c in &corners {
                    union_bbox(&mut bb, *c);
                }
                let bbox = bb.unwrap_or([p[0], p[1], p[0], p[1]]);
                out.push(Field {
                    corners,
                    bbox,
                    color,
                    stripe,
                    seed: s,
                });
            };

            // Some cells are split in two smaller plots, which breaks up the
            // square lattice into a more natural patchwork.
            let split = rnd(seed, 11);
            if split < 0.30 {
                let q = |s: f32, t: f32| quad_point(&corners, s, t);
                let m0 = q(0.5, 0.0);
                let m1 = q(0.5, 1.0);
                push([corners[0], m0, m1, corners[3]], 1);
                push([m0, corners[1], corners[2], m1], 2);
            } else if split < 0.52 {
                let q = |s: f32, t: f32| quad_point(&corners, s, t);
                let m0 = q(0.0, 0.5);
                let m1 = q(1.0, 0.5);
                push([corners[0], corners[1], m1, m0], 1);
                push([m0, m1, corners[2], corners[3]], 2);
            } else {
                push(corners, 0);
            }
        }
    }
}

fn generate_groves(out: &mut Vec<Grove>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, GROVE_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(2, gx, gy, 0x22);
            let p = cell_point(seed, gx, gy, GROVE_CELL);
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let e = elevation(p[0], p[1]);
            if rnd(seed, 3) > grove_probability(e, p[0], p[1]) {
                continue;
            }
            let radius = GROVE_CELL * (0.20 + 0.17 * rnd(seed, 4));
            if !is_land_disc(data, p[0], p[1], radius * 1.15) {
                continue;
            }
            let canopy = mix_rgb([54, 92, 52], [78, 108, 56], rnd(seed, 5));
            let count = 5 + (rnd(seed, 6) * 7.0) as u8;
            out.push(Grove {
                center: p,
                radius,
                bbox: [p[0] - radius, p[1] - radius, p[0] + radius, p[1] + radius],
                count,
                canopy,
                seed,
            });
        }
    }
}

fn generate_hills(out: &mut Vec<Hill>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, HILL_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(3, gx, gy, 0x33);
            let p = cell_point(seed, gx, gy, HILL_CELL);
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let e = elevation(p[0], p[1]);
            if rnd(seed, 3) > hill_probability(e, p[0], p[1]) {
                continue;
            }
            let rx = HILL_CELL
                * (0.30 + 0.34 * rnd(seed, 4))
                * (0.88 + 0.24 * smoothstep(0.30, 0.80, e));
            let ry = rx * (0.52 + 0.28 * rnd(seed, 5));
            let angle = (rnd(seed, 6) - 0.5) * 1.6;
            if !is_land_disc(data, p[0], p[1], rx * 1.25) {
                continue;
            }
            let green = [112.0, 142.0, 82.0];
            let ochre = [152.0, 136.0, 100.0];
            let mix = (0.70 * smoothstep(0.28, 0.62, e) + 0.30 * rnd(seed, 7)).clamp(0.0, 1.0);
            let tint = [
                lerp(green[0], ochre[0], mix) as u8,
                lerp(green[1], ochre[1], mix) as u8,
                lerp(green[2], ochre[2], mix) as u8,
            ];
            out.push(Hill {
                center: p,
                rx,
                ry,
                angle,
                bbox: [
                    p[0] - rx * 1.55,
                    p[1] - rx * 1.55,
                    p[0] + rx * 1.55,
                    p[1] + rx * 1.55,
                ],
                tint,
            });
        }
    }
}

fn generate_mountains(out: &mut Vec<Mountain>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, MOUNTAIN_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(4, gx, gy, 0x44);
            let p = cell_point(seed, gx, gy, MOUNTAIN_CELL);
            let e = elevation(p[0], p[1]);
            if e < 0.50 || rnd(seed, 3) > mountain_probability(e, p[0], p[1]) {
                continue;
            }
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let t = smoothstep(0.50, 0.98, e);
            let half_w = MOUNTAIN_CELL * (0.38 + 0.27 * t) * (0.85 + 0.28 * rnd(seed, 4));
            let height = half_w * (0.92 + 0.48 * t) * (0.90 + 0.20 * rnd(seed, 5));
            let base_y = p[1] + height * 0.35;
            let lean = (rnd(seed, 6) - 0.5) * half_w * 0.75;
            let tilt = (rnd(seed, 7) - 0.5) * 0.45;
            let apex = [p[0] + lean, base_y - height];
            let left = [p[0] - half_w, base_y + tilt * half_w];
            let right = [p[0] + half_w, base_y - tilt * half_w];
            let ridge = [
                p[0] + lean * 0.15 + (rnd(seed, 8) - 0.5) * half_w * 0.16,
                base_y + 0.02 * height,
            ];
            if !is_land(data, apex[0], apex[1])
                || !is_land(data, left[0], left[1])
                || !is_land(data, right[0], right[1])
            {
                continue;
            }
            let snow = e > 0.70 && rnd(seed, 9) < 0.35 + 0.65 * smoothstep(0.70, 0.90, e);
            let sf = 0.27 + 0.13 * rnd(seed, 10);
            let snow_left = lerp2(apex, left, sf + (rnd(seed, 11) - 0.5) * 0.06);
            let snow_right = lerp2(apex, right, sf + (rnd(seed, 12) - 0.5) * 0.06);
            let snow_ridge = lerp2(apex, ridge, (sf * 1.12).min(0.8));
            let palette = match (rnd(seed, 13) * 3.0) as u32 {
                0 => [164, 150, 128],
                1 => [148, 146, 142],
                _ => [138, 137, 136],
            };
            let mut bb: Option<[f32; 4]> = None;
            for q in [apex, left, right, ridge] {
                union_bbox(&mut bb, q);
            }
            let bbox = pad_bbox(bb.unwrap(), half_w * 0.75);
            out.push(Mountain {
                apex,
                left,
                right,
                ridge,
                snow,
                snow_left,
                snow_right,
                snow_ridge,
                bbox,
                lit: palette,
                seed,
            });
        }
    }
}

fn generate_ravines(out: &mut Vec<Ravine>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, RAVINE_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(5, gx, gy, 0x55);
            let p = cell_point(seed, gx, gy, RAVINE_CELL);
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let e = elevation(p[0], p[1]);
            if rnd(seed, 3) > ravine_probability(e, p[0], p[1]) {
                continue;
            }
            let step_len = 0.0042 + 0.0034 * rnd(seed, 4);
            let steps = 5 + (rnd(seed, 5) * 5.0) as usize;
            let mut heading = rnd(seed, 6) * TAU;
            let mut cur = p;
            let mut main_line = vec![cur];
            for i in 0..steps {
                heading += (rnd(seed, 10 + i as u32) - 0.5) * 1.25;
                let next = [
                    cur[0] + heading.cos() * step_len,
                    cur[1] + heading.sin() * step_len,
                ];
                if !is_land(data, next[0], next[1]) {
                    break;
                }
                main_line.push(next);
                cur = next;
            }
            if main_line.len() < 4 {
                continue;
            }
            let mut lines = vec![main_line.clone()];
            let branches = (rnd(seed, 30) * 3.0) as usize;
            for br in 0..branches {
                if main_line.len() < 4 {
                    break;
                }
                let span = main_line.len() - 2;
                let idx = 1 + ((rnd(seed, 31 + br as u32) * span as f32) as usize).min(span - 1);
                let base = main_line[idx];
                let prev = main_line[idx - 1];
                let mut dir = (base[1] - prev[1]).atan2(base[0] - prev[0]);
                let sign = if (seed.wrapping_add(br as u32)) & 1 == 0 {
                    1.0
                } else {
                    -1.0
                };
                dir += sign * (0.55 + 0.55 * rnd(seed, 40 + br as u32));
                let blen = 2 + (rnd(seed, 50 + br as u32) * 3.0) as usize;
                let bstep = step_len * (0.72 + 0.20 * rnd(seed, 60 + br as u32));
                let mut branch = vec![base];
                let mut bp = base;
                for j in 0..blen {
                    dir += (rnd(seed, 70 + (br * 8 + j) as u32) - 0.5) * 1.1;
                    let next = [bp[0] + dir.cos() * bstep, bp[1] + dir.sin() * bstep];
                    if !is_land(data, next[0], next[1]) {
                        break;
                    }
                    branch.push(next);
                    bp = next;
                }
                if branch.len() >= 2 {
                    lines.push(branch);
                }
            }
            let mut bb: Option<[f32; 4]> = None;
            for line in &lines {
                for q in line {
                    union_bbox(&mut bb, *q);
                }
            }
            let bbox = pad_bbox(bb.unwrap_or([p[0], p[1], p[0], p[1]]), 0.001);
            out.push(Ravine {
                lines,
                bbox,
                depth: 0.75 + 0.55 * rnd(seed, 80),
            });
        }
    }
}

fn generate_pits(out: &mut Vec<Pit>, data: &MapData) {
    let (x0, x1, y0, y1) = world_cells(data, PIT_CELL);
    for gy in y0..=y1 {
        for gx in x0..=x1 {
            let seed = cell_seed(6, gx, gy, 0x66);
            let p = cell_point(seed, gx, gy, PIT_CELL);
            if !is_land(data, p[0], p[1]) {
                continue;
            }
            let e = elevation(p[0], p[1]);
            if rnd(seed, 3) > pit_probability(e, p[0], p[1]) {
                continue;
            }
            let rx = 0.0018 + 0.0030 * rnd(seed, 4);
            let ry = rx * (0.58 + 0.34 * rnd(seed, 5));
            let angle = rnd(seed, 6) * PI;
            if !is_land_disc(data, p[0], p[1], rx * 1.65) {
                continue;
            }
            let quarry = rnd(seed, 7) < 0.38;
            out.push(Pit {
                center: p,
                rx,
                ry,
                angle,
                bbox: [
                    p[0] - rx * 1.8,
                    p[1] - rx * 1.8,
                    p[0] + rx * 1.8,
                    p[1] + rx * 1.8,
                ],
                quarry,
            });
        }
    }
}

impl Terrain {
    pub fn generate(data: &MapData) -> Self {
        let mut t = Terrain::default();
        generate_fields(&mut t.fields, data);
        generate_groves(&mut t.groves, data);
        generate_hills(&mut t.hills, data);
        generate_mountains(&mut t.mountains, data);
        generate_ravines(&mut t.ravines, data);
        generate_pits(&mut t.pits, data);
        t
    }

    pub fn paint(&self, painter: &Painter, origin: Pos2, scale: f32, clip: Rect, zoom: f32) {
        if zoom < 1.25 {
            return;
        }
        let to_screen = |p: [f32; 2]| pos2(origin.x + p[0] * scale, origin.y + p[1] * scale);

        // ---- Farmland -----------------------------------------------------
        let field_fade = smoothstep(1.78, 2.60, zoom);
        if field_fade > 0.005 {
            let mut mesh = Mesh::default();
            let mut detail = Mesh::default();
            let fill_alpha = 52.0 * field_fade;
            let stripe_fade = smoothstep(4.0, 5.0, zoom);
            let border_fade = smoothstep(4.4, 5.4, zoom);
            for f in &self.fields {
                if !bbox_visible(&f.bbox, origin, scale, clip) {
                    continue;
                }
                let c: [Pos2; 4] = [
                    to_screen(f.corners[0]),
                    to_screen(f.corners[1]),
                    to_screen(f.corners[2]),
                    to_screen(f.corners[3]),
                ];
                push_quad(&mut mesh, c, rgba(f.color, fill_alpha));

                let size_px = ((c[1] - c[0]).length()
                    + (c[2] - c[3]).length()
                    + (c[3] - c[0]).length()
                    + (c[2] - c[1]).length())
                    * 0.25;
                if stripe_fade > 0.005 && f.stripe != 0 && size_px > 13.0 {
                    let count = 4 + (f.seed % 3) as usize;
                    let light = (f.seed & 4) != 0;
                    let sc = if light { [226, 216, 166] } else { [54, 62, 36] };
                    let stripe_col = rgba(sc, 32.0 * stripe_fade);
                    for k in 1..=count {
                        let t = 0.10 + 0.80 * k as f32 / (count + 1) as f32;
                        let (a, b) = if f.stripe == 1 {
                            (
                                quad_point(&f.corners, 0.10, t),
                                quad_point(&f.corners, 0.90, t),
                            )
                        } else {
                            (
                                quad_point(&f.corners, t, 0.10),
                                quad_point(&f.corners, t, 0.90),
                            )
                        };
                        push_line_quad(
                            &mut detail,
                            to_screen(a),
                            to_screen(b),
                            0.85 * stripe_fade,
                            stripe_col,
                        );
                    }
                }
                if border_fade > 0.005 && size_px > 15.0 {
                    let col = rgba([36, 44, 30], 44.0 * border_fade);
                    for i in 0..4 {
                        push_line_quad(&mut detail, c[i], c[(i + 1) % 4], 0.8 * border_fade, col);
                    }
                }
            }
            if !mesh.is_empty() {
                painter.add(Shape::mesh(mesh));
            }
            if !detail.is_empty() {
                painter.add(Shape::mesh(detail));
            }
        }

        // ---- Groves -------------------------------------------------------
        let grove_fade = smoothstep(2.80, 3.80, zoom);
        if grove_fade > 0.005 {
            let mut mesh = Mesh::default();
            for g in &self.groves {
                if !bbox_visible(&g.bbox, origin, scale, clip) {
                    continue;
                }
                for i in 0..g.count as u32 {
                    let s = g.seed ^ i.wrapping_mul(0x9E37_79B9);
                    let ang = rnd(s, 1) * TAU;
                    let dist = g.radius * rnd(s, 2).sqrt() * 0.92;
                    let wp = to_screen([
                        g.center[0] + ang.cos() * dist,
                        g.center[1] + ang.sin() * dist * 0.85,
                    ]);
                    let r_px = (g.radius * (0.19 + 0.17 * rnd(s, 3)) * scale).clamp(0.9, 34.0);
                    push_ellipse(
                        &mut mesh,
                        wp + vec2(r_px * 0.28, r_px * 0.36),
                        r_px * 1.05,
                        r_px * 0.78,
                        0.0,
                        rgba([22, 38, 25], 50.0 * grove_fade),
                        rgba([22, 38, 25], 0.0),
                        8,
                    );
                    push_ellipse(
                        &mut mesh,
                        wp,
                        r_px,
                        r_px * 0.92,
                        0.0,
                        rgba(g.canopy, 112.0 * grove_fade),
                        rgba(g.canopy, 0.0),
                        10,
                    );
                    let hi = shade_rgb(g.canopy, 1.55);
                    push_ellipse(
                        &mut mesh,
                        wp + vec2(-r_px * 0.24, -r_px * 0.27),
                        r_px * 0.58,
                        r_px * 0.52,
                        0.0,
                        rgba(hi, 48.0 * grove_fade),
                        rgba(hi, 0.0),
                        8,
                    );
                }
            }
            if !mesh.is_empty() {
                painter.add(Shape::mesh(mesh));
            }
        }

        // ---- Hills --------------------------------------------------------
        let hill_fade = smoothstep(1.35, 2.15, zoom) * (0.35 + 0.65 * smoothstep(2.05, 3.15, zoom));
        let contour_fade = smoothstep(4.8, 5.8, zoom);
        if hill_fade > 0.005 {
            let mut mesh = Mesh::default();
            for h in &self.hills {
                if !bbox_visible(&h.bbox, origin, scale, clip) {
                    continue;
                }
                let c = to_screen(h.center);
                let rx = h.rx * scale;
                let ry = h.ry * scale;
                push_ellipse(
                    &mut mesh,
                    c + vec2(rx * 0.16, ry * 0.28),
                    rx * 1.12,
                    ry * 1.06,
                    h.angle,
                    rgba([18, 24, 18], 30.0 * hill_fade),
                    rgba([18, 24, 18], 0.0),
                    10,
                );
                let light = mix_rgb(h.tint, [246, 238, 198], 0.40);
                let shadow = shade_rgb(h.tint, 0.26);
                push_hill_dome(
                    &mut mesh,
                    c,
                    rx * 1.06,
                    ry * 1.06,
                    h.angle,
                    light,
                    shadow,
                    50.0 * hill_fade,
                    14,
                );
            }
            if !mesh.is_empty() {
                painter.add(Shape::mesh(mesh));
            }
            if contour_fade > 0.005 {
                for h in &self.hills {
                    if !bbox_visible(&h.bbox, origin, scale, clip) {
                        continue;
                    }
                    let rx = h.rx * scale;
                    let ry = h.ry * scale;
                    if rx < 18.0 {
                        continue;
                    }
                    let c = to_screen(h.center);
                    // Only the shadow-side arc of an elevation contour is drawn,
                    // so hills get a topographic hint without bullseye rings.
                    let n = 20usize;
                    let mut arc = Vec::with_capacity(n + 1);
                    let ca = h.angle.cos();
                    let sa = h.angle.sin();
                    for i in 0..=n {
                        let t = 0.35 + 0.62 * PI * i as f32 / n as f32;
                        let lx = t.cos() * rx * 0.68;
                        let ly = t.sin() * ry * 0.68;
                        arc.push(c + vec2(lx * ca - ly * sa, lx * sa + ly * ca));
                    }
                    painter.add(Shape::line(
                        arc,
                        Stroke::new(
                            0.75_f32,
                            rgba([26, 34, 24], 58.0 * contour_fade * hill_fade),
                        ),
                    ));
                }
            }
        }

        // ---- Mountains ----------------------------------------------------
        let mountain_fade = smoothstep(1.45, 2.20, zoom);
        if mountain_fade > 0.005 {
            let mut shadows = Mesh::default();
            let mut faces = Mesh::default();
            let mut detail = Mesh::default();
            let detail_fade = smoothstep(3.2, 4.2, zoom);
            let dark = [50u8, 54u8, 66u8];
            for m in &self.mountains {
                if !bbox_visible(&m.bbox, origin, scale, clip) {
                    continue;
                }
                let a = to_screen(m.apex);
                let l = to_screen(m.left);
                let r = to_screen(m.right);
                let ridge = to_screen(m.ridge);
                let base = pos2((l.x + r.x) * 0.5, (l.y + r.y) * 0.5);
                let w_px = (r.x - l.x).abs() * 0.5;
                let h_px = (base.y - a.y).max(4.0);
                push_ellipse(
                    &mut shadows,
                    base + vec2(w_px * 0.10, h_px * 0.08),
                    w_px * 1.35,
                    h_px * 0.26,
                    0.0,
                    rgba([16, 18, 24], 62.0 * mountain_fade),
                    rgba([16, 18, 24], 0.0),
                    12,
                );
                let lit_top = shade_rgb(m.lit, 1.16);
                let lit_base = shade_rgb(m.lit, 0.86);
                push_tri_colored(
                    &mut faces,
                    [a, l, ridge],
                    [
                        rgba(lit_top, 206.0 * mountain_fade),
                        rgba(lit_base, 188.0 * mountain_fade),
                        rgba(lit_base, 194.0 * mountain_fade),
                    ],
                );
                push_tri_colored(
                    &mut faces,
                    [a, ridge, r],
                    [
                        rgba(shade_rgb(dark, 1.28), 190.0 * mountain_fade),
                        rgba(dark, 178.0 * mountain_fade),
                        rgba(shade_rgb(dark, 0.82), 170.0 * mountain_fade),
                    ],
                );
                if m.snow {
                    let sl = to_screen(m.snow_left);
                    let sr = to_screen(m.snow_right);
                    let sc = to_screen(m.snow_ridge);
                    push_tri_colored(
                        &mut faces,
                        [a, sl, sc],
                        [
                            rgba([244, 248, 255], 240.0 * mountain_fade),
                            rgba([228, 237, 249], 220.0 * mountain_fade),
                            rgba([208, 222, 240], 222.0 * mountain_fade),
                        ],
                    );
                    push_tri_colored(
                        &mut faces,
                        [a, sc, sr],
                        [
                            rgba([208, 220, 236], 226.0 * mountain_fade),
                            rgba([178, 196, 218], 208.0 * mountain_fade),
                            rgba([154, 174, 198], 198.0 * mountain_fade),
                        ],
                    );
                }
                if detail_fade > 0.005 && h_px > 13.0 {
                    let p1 = to_screen(lerp2(m.apex, m.left, 0.20 + 0.16 * rnd(m.seed, 21)));
                    let p2 = to_screen(lerp2(m.left, m.ridge, 0.16 + 0.24 * rnd(m.seed, 22)));
                    push_line_quad(
                        &mut detail,
                        p1,
                        p2,
                        0.85 * detail_fade,
                        rgba([38, 40, 48], 72.0 * detail_fade),
                    );
                    let p3 = to_screen(lerp2(m.apex, m.right, 0.36 + 0.14 * rnd(m.seed, 23)));
                    let p4 = to_screen(lerp2(m.right, m.ridge, 0.18 + 0.20 * rnd(m.seed, 24)));
                    push_line_quad(
                        &mut detail,
                        p3,
                        p4,
                        0.8 * detail_fade,
                        rgba([162, 168, 182], 60.0 * detail_fade),
                    );
                }
            }
            if !shadows.is_empty() {
                painter.add(Shape::mesh(shadows));
            }
            if !faces.is_empty() {
                painter.add(Shape::mesh(faces));
            }
            if !detail.is_empty() {
                painter.add(Shape::mesh(detail));
            }
        }

        // ---- Ravines ------------------------------------------------------
        let ravine_fade = smoothstep(2.65, 3.55, zoom);
        if ravine_fade > 0.005 {
            let base_w = (0.85 + 0.20 * zoom).clamp(1.2, 2.6);
            for r in &self.ravines {
                if !bbox_visible(&r.bbox, origin, scale, clip) {
                    continue;
                }
                for (li, line) in r.lines.iter().enumerate() {
                    if line.len() < 2 {
                        continue;
                    }
                    let pts: Vec<Pos2> = line.iter().map(|p| to_screen(*p)).collect();
                    let w = base_w * r.depth * if li == 0 { 1.0 } else { 0.68 };
                    painter.add(Shape::line(
                        pts.clone(),
                        Stroke::new(w * 2.2, rgba([206, 188, 150], 20.0 * ravine_fade)),
                    ));
                    painter.add(Shape::line(
                        pts.clone(),
                        Stroke::new(w, rgba([58, 42, 27], 135.0 * ravine_fade)),
                    ));
                    painter.add(Shape::line(
                        pts,
                        Stroke::new((w * 0.45).max(0.65), rgba([12, 10, 8], 138.0 * ravine_fade)),
                    ));
                }
            }
        }

        // ---- Pits and quarries -------------------------------------------
        let pit_fade = smoothstep(3.0, 4.1, zoom);
        if pit_fade > 0.005 {
            let mut mesh = Mesh::default();
            let detail_fade = smoothstep(4.8, 5.8, zoom);
            for p in &self.pits {
                if !bbox_visible(&p.bbox, origin, scale, clip) {
                    continue;
                }
                let c = to_screen(p.center);
                let rx = p.rx * scale;
                let ry = p.ry * scale;
                // Soft shadow cast to the south-east.
                push_ellipse(
                    &mut mesh,
                    c + vec2(rx * 0.18, ry * 0.30),
                    rx * 1.30,
                    ry * 1.22,
                    p.angle,
                    rgba([12, 11, 10], 30.0 * pit_fade),
                    rgba([12, 11, 10], 0.0),
                    12,
                );
                // A low, earthy rim: just enough contrast to read as a hollow.
                let rim = [174, 154, 120];
                push_ellipse(
                    &mut mesh,
                    c + vec2(-rx * 0.06, -ry * 0.08),
                    rx * 1.12,
                    ry * 1.09,
                    p.angle,
                    rgba(rim, 24.0 * pit_fade),
                    rgba(rim, 52.0 * pit_fade),
                    16,
                );
                // Interior of the depression.
                push_ellipse(
                    &mut mesh,
                    c,
                    rx,
                    ry,
                    p.angle,
                    rgba([22, 18, 14], 168.0 * pit_fade),
                    rgba([82, 64, 42], 82.0 * pit_fade),
                    18,
                );
                push_ellipse(
                    &mut mesh,
                    c + vec2(rx * 0.10, ry * 0.14),
                    rx * 0.54,
                    ry * 0.50,
                    p.angle,
                    rgba([9, 8, 7], 118.0 * pit_fade),
                    rgba([9, 8, 7], 0.0),
                    12,
                );

                if detail_fade > 0.005 && rx > 6.5 {
                    let ring = ellipse_points(c, rx * 0.68, ry * 0.68, p.angle, 22);
                    painter.add(Shape::closed_line(
                        ring,
                        Stroke::new(0.9_f32, rgba([18, 14, 10], 72.0 * detail_fade * pit_fade)),
                    ));
                    if p.quarry {
                        let inner = ellipse_points(c, rx * 0.36, ry * 0.36, p.angle, 18);
                        painter.add(Shape::closed_line(
                            inner,
                            Stroke::new(
                                0.85_f32,
                                rgba([176, 158, 120], 42.0 * detail_fade * pit_fade),
                            ),
                        ));
                        let a = [
                            p.center[0] + p.angle.cos() * p.rx * 0.95,
                            p.center[1] + p.angle.sin() * p.rx * 0.95 * 0.9,
                        ];
                        let b = [
                            p.center[0] + p.angle.cos() * p.rx * 0.38,
                            p.center[1] + p.angle.sin() * p.rx * 0.38 * 0.9,
                        ];
                        painter.add(Shape::line_segment(
                            [to_screen(a), to_screen(b)],
                            Stroke::new(
                                1.0_f32,
                                rgba([166, 150, 118], 38.0 * detail_fade * pit_fade),
                            ),
                        ));
                    } else {
                        let inner = ellipse_points(c, rx * 0.55, ry * 0.55, p.angle, 18);
                        painter.add(Shape::closed_line(
                            inner,
                            Stroke::new(
                                0.85_f32,
                                rgba([146, 128, 102], 28.0 * detail_fade * pit_fade),
                            ),
                        ));
                    }
                }
            }
            if !mesh.is_empty() {
                painter.add(Shape::mesh(mesh));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

fn quad_point(c: &[[f32; 2]; 4], s: f32, t: f32) -> [f32; 2] {
    let top = [lerp(c[0][0], c[1][0], s), lerp(c[0][1], c[1][1], s)];
    let bot = [lerp(c[3][0], c[2][0], s), lerp(c[3][1], c[2][1], s)];
    [lerp(top[0], bot[0], t), lerp(top[1], bot[1], t)]
}

fn bbox_visible(b: &[f32; 4], origin: Pos2, scale: f32, clip: Rect) -> bool {
    let x0 = origin.x + b[0] * scale;
    let y0 = origin.y + b[1] * scale;
    let x1 = origin.x + b[2] * scale;
    let y1 = origin.y + b[3] * scale;
    x1 >= clip.left() && x0 <= clip.right() && y1 >= clip.top() && y0 <= clip.bottom()
}

fn push_quad(mesh: &mut Mesh, p: [Pos2; 4], color: Color32) {
    let base = mesh.vertices.len() as u32;
    for q in p {
        mesh.colored_vertex(q, color);
    }
    mesh.add_triangle(base, base + 1, base + 2);
    mesh.add_triangle(base, base + 2, base + 3);
}

fn push_tri_colored(mesh: &mut Mesh, p: [Pos2; 3], c: [Color32; 3]) {
    let base = mesh.vertices.len() as u32;
    for i in 0..3 {
        mesh.colored_vertex(p[i], c[i]);
    }
    mesh.add_triangle(base, base + 1, base + 2);
}

fn push_line_quad(mesh: &mut Mesh, a: Pos2, b: Pos2, width: f32, color: Color32) {
    let d = b - a;
    let len = d.length();
    if len < 0.01 || width <= 0.01 {
        return;
    }
    let perp = vec2(-d.y, d.x) * (width * 0.5 / len);
    push_quad(mesh, [a + perp, b + perp, b - perp, a - perp], color);
}

/// A lit hill mound: a warm highlight biased to the north-west rolling off into
/// a cool shadow on the south-east flank, with no hard concentric bands.
#[allow(clippy::too_many_arguments)]
fn push_hill_dome(
    mesh: &mut Mesh,
    center: Pos2,
    rx: f32,
    ry: f32,
    angle: f32,
    light: [u8; 3],
    shadow: [u8; 3],
    alpha: f32,
    segments: usize,
) {
    if rx <= 0.05 || ry <= 0.05 {
        return;
    }
    let ca = angle.cos();
    let sa = angle.sin();
    let apex = center
        + vec2(
            -rx * 0.30 * ca + ry * 0.30 * sa,
            -rx * 0.30 * sa - ry * 0.30 * ca,
        );
    let ci = mesh.vertices.len() as u32;
    mesh.colored_vertex(apex, rgba(light, alpha));

    let segments = segments.max(8);
    let outer_start = mesh.vertices.len() as u32;
    // Screen-space light direction: from the north-west.
    const LX: f32 = -std::f32::consts::FRAC_1_SQRT_2;
    const LY: f32 = -std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..segments {
        let t = i as f32 / segments as f32 * TAU;
        let ct = t.cos();
        let st = t.sin();
        let lx = ct * rx;
        let ly = st * ry;
        let offset = vec2(lx * ca - ly * sa, lx * sa + ly * ca);
        let dx = ct * ca - st * sa;
        let dy = ct * sa + st * ca;
        let lit = (dx * LX + dy * LY).clamp(-1.0, 1.0);
        let shade_t = lit * 0.5 + 0.5;
        let col = mix_rgb(shadow, light, 0.12 + 0.62 * shade_t);
        let a = alpha * (0.54 - 0.36 * lit);
        mesh.colored_vertex(center + offset, rgba(col, a));
    }
    for i in 0..segments {
        let a = outer_start + i as u32;
        let b = outer_start + (i as u32 + 1) % segments as u32;
        mesh.add_triangle(ci, a, b);
    }
}

fn push_ellipse(
    mesh: &mut Mesh,
    center: Pos2,
    rx: f32,
    ry: f32,
    angle: f32,
    inner: Color32,
    outer: Color32,
    segments: usize,
) {
    if rx <= 0.05 || ry <= 0.05 {
        return;
    }
    let ci = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, inner);
    let ca = angle.cos();
    let sa = angle.sin();
    let segments = segments.max(6);
    for i in 0..segments {
        let t = i as f32 / segments as f32 * TAU;
        let lx = t.cos() * rx;
        let ly = t.sin() * ry;
        mesh.colored_vertex(center + vec2(lx * ca - ly * sa, lx * sa + ly * ca), outer);
    }
    for i in 0..segments {
        let a = ci + 1 + i as u32;
        let b = ci + 1 + (i as u32 + 1) % segments as u32;
        mesh.add_triangle(ci, a, b);
    }
}

fn ellipse_points(center: Pos2, rx: f32, ry: f32, angle: f32, n: usize) -> Vec<Pos2> {
    let ca = angle.cos();
    let sa = angle.sin();
    (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * TAU;
            let lx = t.cos() * rx;
            let ly = t.sin() * ry;
            center + vec2(lx * ca - ly * sa, lx * sa + ly * ca)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::load_map;
    use crate::render::BASE_WIDTH;

    #[test]
    fn terrain_generation_is_deterministic_and_populated() {
        let data = load_map();
        let a = Terrain::generate(&data);
        let b = Terrain::generate(&data);
        assert_eq!(a.fields.len(), b.fields.len());
        assert_eq!(a.hills.len(), b.hills.len());
        assert_eq!(a.mountains.len(), b.mountains.len());
        assert_eq!(a.ravines.len(), b.ravines.len());
        assert_eq!(a.pits.len(), b.pits.len());
        assert_eq!(a.groves.len(), b.groves.len());

        // All feature origins must sit on land, not in the sea.
        let on_land = |p: [f32; 2]| data.regions.iter().any(|r| region_contains(r, p[0], p[1]));
        let counts = format!(
            "fields={} hills={} mountains={} ravines={} pits={} groves={}",
            a.fields.len(),
            a.hills.len(),
            a.mountains.len(),
            a.ravines.len(),
            a.pits.len(),
            a.groves.len()
        );
        assert!(a.fields.len() > 500, "{counts}");
        assert!(a.hills.len() > 300, "{counts}");
        assert!(a.mountains.len() > 120, "{counts}");
        assert!(a.ravines.len() > 80, "{counts}");
        assert!(a.pits.len() > 50, "{counts}");
        assert!(a.groves.len() > 100, "{counts}");
        assert!(
            a.fields
                .iter()
                .all(|f| f.corners.iter().all(|c| on_land(*c)))
        );
        assert!(a.hills.iter().all(|h| on_land(h.center)));
        assert!(a.mountains.iter().all(|m| on_land(m.apex)));
        assert!(a.pits.iter().all(|p| on_land(p.center)));
    }

    fn paint_stats(terrain: &Terrain, zoom: f32) -> (usize, usize) {
        let ctx = eframe::egui::Context::default();
        let mut raw = eframe::egui::RawInput::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1200.0, 820.0));
        raw.screen_rect = Some(screen);
        let out = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(eframe::egui::LayerId::background());
            let scale = 820.0 * zoom;
            // Look at the Alps, a region rich in every kind of detail.
            let origin = pos2(600.0 - 0.40 * scale, 410.0 - 0.73 * scale);
            terrain.paint(&painter, origin, scale, screen, zoom);
        });
        let mut tris = 0usize;
        for cs in &out.shapes {
            if let Shape::Mesh(mesh) = &cs.shape {
                tris += mesh.indices.len() / 3;
            }
        }
        (out.shapes.len(), tris)
    }

    #[test]
    fn terrain_details_appear_progressively_with_zoom() {
        let data = load_map();
        let terrain = Terrain::generate(&data);

        let (shapes1, tris1) = paint_stats(&terrain, 1.0);
        assert_eq!((shapes1, tris1), (0, 0), "zoomed-out map must stay clean");

        let (shapes2, tris2) = paint_stats(&terrain, 2.2);
        let (shapes4, tris4) = paint_stats(&terrain, 4.2);
        let (shapes8, tris8) = paint_stats(&terrain, 8.0);
        assert!(shapes2 > 0 && tris2 > 1000, "zoom 2.2: {shapes2}/{tris2}");
        assert!(shapes4 > 0 && tris4 > 500, "zoom 4.2: {shapes4}/{tris4}");
        assert!(shapes8 > 0 && tris8 > 200, "zoom 8: {shapes8}/{tris8}");
        // Fine layers add separate draw calls on top of the low-zoom meshes.
        assert!(shapes4 > shapes2);
        // Keep the per-frame geometry comfortably bounded.
        for (s, t) in [
            (shapes1, tris1),
            (shapes2, tris2),
            (shapes4, tris4),
            (shapes8, tris8),
        ] {
            assert!(s < 3000, "too many shapes at once: {s}");
            assert!(t < 120_000, "too many triangles at once: {t}");
        }
        // Keep BASE_WIDTH referenced so the test fails if the base map scale
        // changes without re-checking terrain coordinates.
        assert!(BASE_WIDTH >= 1600);
    }
}
