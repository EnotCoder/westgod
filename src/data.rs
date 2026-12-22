use serde::Deserialize;

#[derive(Deserialize, Clone)]
pub struct RegionDef {
    pub name: String,
    pub value: u32,
    pub label: [f32; 2],
    pub bbox: [f32; 4],
    pub polys: Vec<Vec<[f32; 2]>>,
    pub country: usize,
}

#[derive(Deserialize, Clone)]
pub struct CountryDef {
    pub code: String,
    pub name: String,
    #[allow(dead_code)]
    pub name_en: String,
    pub color: String,
    pub label: [f32; 2],
}

#[derive(Deserialize, Clone)]
pub struct BorderDef {
    pub a: usize,
    pub b: usize,
    pub lines: Vec<Vec<[f32; 2]>>,
}

#[derive(Deserialize, Clone)]
pub struct MapData {
    pub aspect: f32,
    pub regions: Vec<RegionDef>,
    pub countries: Vec<CountryDef>,
    pub adj: Vec<Vec<usize>>,
    pub coast: Vec<Vec<[f32; 2]>>,
    pub borders: Vec<BorderDef>,
}

pub fn load_map() -> MapData {
    serde_json::from_str(include_str!("../assets/europe.json"))
        .expect("assets/europe.json is missing or malformed")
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
    "#ff6b6b", "#ffd93d", "#6bcb77", "#4d96ff", "#c77dff", "#ff9f1c",
    "#2ec4b6", "#e71d36", "#8ac926", "#1982c4", "#ff595e", "#6a4c93",
    "#f72585", "#4cc9f0", "#b5179e", "#80ed99", "#f4a261", "#4361ee",
    "#e9c46a", "#2a9d8f", "#fb8500", "#a8dadc", "#7b2cbf", "#06d6a0",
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
        if ((yi > y) != (yj > y))
            && (x < (xj - xi) * (y - yi) / (yj - yi + f32::EPSILON) + xi)
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Find the region under a world-space point. If several overlap (enclaves),
/// the smallest one wins.
pub fn region_at(data: &MapData, x: f32, y: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, r) in data.regions.iter().enumerate() {
        let b = r.bbox;
        if x < b[0] || x > b[2] || y < b[1] || y > b[3] {
            continue;
        }
        let mut hit = false;
        for poly in &r.polys {
            if point_in_poly(poly, x, y) {
                hit = true;
                break;
            }
        }
        if hit {
            let area = (b[2] - b[0]) * (b[3] - b[1]);
            if best.map_or(true, |(_, a)| area < a) {
                best = Some((i, area));
            }
        }
    }
    best.map(|(i, _)| i)
}
