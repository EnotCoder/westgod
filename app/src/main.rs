fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 880.0])
            .with_min_inner_size([1020.0, 640.0])
            .with_title("westgod"),
        ..Default::default()
    };
    let res = eframe::run_native(
        "westgod",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    );
    if let Err(err) = &res {
        eprintln!("Не удалось запустить игру: {err}");
    }
    res
}

mod map;
mod menu;
mod panels;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, FontFamily, FontId, Galley, Key, Pos2, Rect, RichText,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, pos2, vec2,
};

use engine::data::parse_hex;
use engine::render::MapRenderer;
use game::{Game, Ideology, Scenario};
use map::{PointerDrag, Xf};
use menu::{ArmyBrushScope, Screen, Tool};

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

/// Small pixel-art flag icon for a country code (12x8 logical pixels).
/// Drawn procedurally to match the game's pixel style and avoid external assets.
pub(crate) fn draw_flag_icon(p: &egui::Painter, rect: Rect, code: &str, fallback: Color32) {
    let code = code.trim().to_ascii_uppercase();
    let w = rect.width();
    let h = rect.height();
    if w <= 1.0 || h <= 1.0 {
        return;
    }
    let px_w = 12.0_f32;
    let px_h = 8.0_f32;
    // Keep pixels square for a crisp pixel-art look, centered in the frame.
    let step = ((w / px_w).floor().min((h / px_h).floor())).max(1.0);
    let step_x = step;
    let step_y = step;
    let draw_w = step_x * px_w;
    let draw_h = step_y * px_h;
    let ox = (rect.left() + ((w - draw_w) / 2.0)).floor();
    let oy = (rect.top() + ((h - draw_h) / 2.0)).floor();

    let rgb = |r: u8, g: u8, b: u8| Color32::from_rgb(r, g, b);
    let c = |name: &str| match name {
        "red" => rgb(220, 60, 60),
        "darkred" => rgb(160, 35, 40),
        "white" => rgb(240, 242, 245),
        "blue" => rgb(60, 110, 210),
        "darkblue" => rgb(35, 60, 140),
        "lightblue" => rgb(120, 190, 235),
        "green" => rgb(70, 160, 90),
        "darkgreen" => rgb(35, 100, 60),
        "yellow" => rgb(245, 210, 80),
        "orange" => rgb(235, 150, 60),
        "black" => rgb(30, 34, 42),
        "gold" => rgb(230, 190, 70),
        "cyan" => rgb(90, 200, 210),
        "brown" => rgb(120, 80, 50),
        _ => rgb(120, 130, 150),
    };

    // Pattern definitions: (rows as palette chars, palette)
    // '.' transparent/unused -> uses background; we fill whole area anyway.
    let paint_pixel = |x: usize, y: usize, color: Color32| {
        let x0 = ox + x as f32 * step_x;
        let y0 = oy + y as f32 * step_y;
        p.rect_filled(
            Rect::from_min_size(pos2(x0, y0), vec2(step_x, step_y)),
            0.0,
            color,
        );
    };

    let fill_solid = |color: Color32| {
        p.rect_filled(
            Rect::from_min_size(pos2(ox, oy), vec2(draw_w, draw_h)),
            0.0,
            color,
        );
    };

    let draw_stripes_h = |painter: &egui::Painter, colors: &[(usize, Color32)]| {
        let mut y = 0usize;
        for (rows, color) in colors {
            for _ in 0..*rows {
                if y >= px_h as usize {
                    break;
                }
                let x0 = ox;
                let y0 = oy + y as f32 * step_y;
                painter.rect_filled(
                    Rect::from_min_size(pos2(x0, y0), vec2(draw_w, step_y)),
                    0.0,
                    *color,
                );
                y += 1;
            }
        }
    };

    let draw_stripes_v = |painter: &egui::Painter, colors: &[(usize, Color32)]| {
        let mut x = 0usize;
        for (cols, color) in colors {
            for _ in 0..*cols {
                if x >= px_w as usize {
                    break;
                }
                let x0 = ox + x as f32 * step_x;
                let y0 = oy;
                painter.rect_filled(
                    Rect::from_min_size(pos2(x0, y0), vec2(step_x, draw_h)),
                    0.0,
                    *color,
                );
                x += 1;
            }
        }
    };

    let _draw_cross = |painter: &egui::Painter, bg: Color32, cross: Color32| {
        painter.rect_filled(Rect::from_min_size(pos2(ox, oy), vec2(draw_w, draw_h)), 0.0, bg);
        let _cx = 4usize; // vertical bar col start
        let cy = 3usize; // horizontal bar row start
        for y in 0..8usize {
            for x in 4..6usize {
                let x0 = ox + x as f32 * step_x;
                let y0 = oy + y as f32 * step_y;
                painter.rect_filled(Rect::from_min_size(pos2(x0,y0), vec2(step_x,step_y)), 0.0, cross);
            }
        }
        for y in cy..(cy+2) {
            for x in 0..12usize {
                let x0 = ox + x as f32 * step_x;
                let y0 = oy + y as f32 * step_y;
                painter.rect_filled(Rect::from_min_size(pos2(x0,y0), vec2(step_x,step_y)), 0.0, cross);
            }
        }
    };

    let draw_nordic = |painter: &egui::Painter, bg: Color32, cross: Color32| {
        painter.rect_filled(Rect::from_min_size(pos2(ox, oy), vec2(draw_w, draw_h)), 0.0, bg);
        for y in 0..8usize { for x in 3..5usize {
            painter.rect_filled(Rect::from_min_size(pos2(ox + x as f32*step_x, oy + y as f32*step_y), vec2(step_x,step_y)), 0.0, cross);
        }}
        for y in 3..5usize { for x in 0..12usize {
            painter.rect_filled(Rect::from_min_size(pos2(ox + x as f32*step_x, oy + y as f32*step_y), vec2(step_x,step_y)), 0.0, cross);
        }}
    };

    // Default base
    fill_solid(Color32::from_rgb(60, 70, 90));

    match code.as_str() {
        "DE" | "DEU" | "GER" | "PRU" | "WGR" | "EGR" => draw_stripes_h(p, &[(3,c("black")),(2,c("red")),(3,c("gold"))]),
        "PL" | "POL" => draw_stripes_h(p, &[(4,c("white")),(4,c("red"))]),
        "UA" | "UKR" => draw_stripes_h(p, &[(4,c("blue")),(4,c("yellow"))]),
        "RU" | "RUS" | "SUN" | "USR" => draw_stripes_h(p, &[(3,c("white")),(2,c("blue")),(3,c("red"))]),
        "FR" | "FRA" => draw_stripes_v(p, &[(4,c("blue")),(4,c("white")),(4,c("red"))]),
        "IT" | "ITA" => draw_stripes_v(p, &[(4,c("green")),(4,c("white")),(4,c("red"))]),
        "IE" | "IRL" => draw_stripes_v(p, &[(4,c("green")),(4,c("white")),(4,c("orange"))]),
        "RO" | "ROM" => draw_stripes_v(p, &[(4,c("blue")),(4,c("yellow")),(4,c("red"))]),
        "BE" | "BEL" => draw_stripes_v(p, &[(4,c("black")),(4,c("yellow")),(4,c("red"))]),
        "NL" | "NED" | "HOL" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("blue"))]),
        "LU" | "LUX" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("lightblue"))]),
        "HU" | "HUN" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("green"))]),
        "BG" | "BUL" => draw_stripes_h(p, &[(3,c("white")),(2,c("green")),(3,c("red"))]),
        "AT" | "AUT" | "HAB" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("red"))]),
        "ES" | "ESP" => draw_stripes_h(p, &[(2,c("red")),(4,c("yellow")),(2,c("red"))]),
        "PT" | "POR" => { draw_stripes_v(p, &[(5,c("green")),(7,c("red"))]); paint_pixel(4,3,c("yellow")); paint_pixel(5,3,c("yellow")); paint_pixel(4,4,c("yellow")); paint_pixel(5,4,c("yellow")); }
        "LT" | "LIT" => draw_stripes_h(p, &[(3,c("yellow")),(2,c("green")),(3,c("red"))]),
        "LV" | "LAT" => draw_stripes_h(p, &[(3,c("darkred")),(2,c("white")),(3,c("darkred"))]),
        "EE" | "EST" => draw_stripes_h(p, &[(3,c("lightblue")),(2,c("black")),(3,c("white"))]),
        "AM" | "ARM" => draw_stripes_h(p, &[(3,c("red")),(2,c("blue")),(3,c("orange"))]),
        "AZ" | "AZE" => draw_stripes_h(p, &[(3,c("lightblue")),(2,c("red")),(3,c("green"))]),
        "SI" | "SLO" => draw_stripes_h(p, &[(3,c("white")),(2,c("blue")),(3,c("red"))]),
        "SK" | "SVK" => draw_stripes_h(p, &[(3,c("white")),(2,c("blue")),(3,c("red"))]),
        "CZ" | "CZE" | "BOH" => { draw_stripes_h(p, &[(4,c("white")),(4,c("red"))]); for y in 0..8 { for x in 0..(4 - (y as i32-3).abs().max(0) as usize).min(5) { paint_pixel(x,y,c("blue")); } } }
        "GB" | "GBR" | "ENG" => {
            fill_solid(c("darkblue"));
            // white diagonals simplified
            for i in 0..8 { paint_pixel(i + 2, i, c("white")); paint_pixel(11-(i+2).min(11), i, c("white")); }
            // red cross
            for y in 0..8 { for x in 5..7 { paint_pixel(x,y,c("red")); } }
            for y in 3..5 { for x in 0..12 { paint_pixel(x,y,c("red")); } }
        }
        "CH" | "SUI" => { fill_solid(c("red")); for y in 2..6 { for x in 5..7 { paint_pixel(x,y,c("white")); } } for y in 3..5 { for x in 3..9 { paint_pixel(x,y,c("white")); } } }
        "DK" | "DEN" => draw_nordic(p, c("red"), c("white")),
        "SE" | "SWE" => draw_nordic(p, c("blue"), c("yellow")),
        "NO" | "NOR" => { draw_nordic(p, c("red"), c("white")); for y in 0..8 { paint_pixel(4,y,c("darkblue")); } for x in 0..12 { paint_pixel(x,4,c("darkblue")); } },
        "FI" | "FIN" => draw_nordic(p, c("white"), c("darkblue")),
        "IS" | "ISL" => { draw_nordic(p, c("darkblue"), c("white")); for y in 0..8 { paint_pixel(4,y,c("red")); } for x in 0..12 { paint_pixel(x,4,c("red")); } },
        "GR" | "GRE" | "BYZ" => { draw_stripes_h(p, &[(1,c("blue")),(1,c("white")),(1,c("blue")),(1,c("white")),(1,c("blue")),(1,c("white")),(1,c("blue")),(1,c("white"))]); for y in 0..5 { for x in 0..5 { paint_pixel(x,y,c("blue")); } } for y in 0..5 { paint_pixel(2,y,c("white")); } for x in 0..5 { paint_pixel(x,2,c("white")); } }
        "TR" | "TUR" | "OTT" => { fill_solid(c("red")); for y in 2..6 { for x in 4..8 { paint_pixel(x,y,c("white")); } } for y in 3..5 { for x in 5..7 { paint_pixel(x,y,c("red")); } } paint_pixel(8,3,c("white")); paint_pixel(8,4,c("white")); }
        "JP" | "JPN" => { fill_solid(c("white")); for y in 2..6 { for x in 4..8 { paint_pixel(x,y,c("red")); } } }
        "US" | "USA" => { draw_stripes_h(p, &[(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white"))]); for y in 0..4 { for x in 0..5 { paint_pixel(x,y,c("darkblue")); } } }
        "CN" | "CHN" => { fill_solid(c("red")); for y in 1..4 { for x in 1..4 { paint_pixel(x,y,c("yellow")); } } }
        "BR" | "BRA" => { fill_solid(c("green")); for y in 1..7 { for x in (4 - (y as i32-4).abs()) as usize..(8 + (y as i32-4).abs()) as usize { if x<12 { paint_pixel(x,y,c("yellow")); } } } for y in 3..5 { for x in 5..7 { paint_pixel(x,y,c("darkblue")); } } }
        "AR" | "ARG" => draw_stripes_h(p, &[(3,c("lightblue")),(2,c("white")),(3,c("lightblue"))]),
        "IN" | "IND" => draw_stripes_h(p, &[(3,c("orange")),(2,c("white")),(3,c("green"))]),
        "PK" | "PAK" => { draw_stripes_v(p, &[(3,c("white")),(9,c("darkgreen"))]); paint_pixel(7,3,c("white")); paint_pixel(8,3,c("white")); paint_pixel(7,4,c("white")); }
        "IR" | "IRN" | "PER" => draw_stripes_h(p, &[(3,c("green")),(2,c("white")),(3,c("red"))]),
        "IQ" | "IRQ" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("black"))]),
        "SY" | "SYR" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("black"))]),
        "EG" | "EGY" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("black"))]),
        "YE" | "YEM" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("black"))]),
        "SA" | "SAU" => { fill_solid(c("darkgreen")); for x in 3..9 { paint_pixel(x,4,c("white")); } }
        "AE" | "UAE" => { draw_stripes_h(p, &[(3,c("green")),(2,c("white")),(3,c("black"))]); for y in 0..8 { for x in 0..3 { paint_pixel(x,y,c("red")); } } }
        "JO" | "JOR" => { draw_stripes_h(p, &[(3,c("black")),(2,c("white")),(3,c("green"))]); for y in 0..8 { let m = 4 - (y as i32-4).abs() as usize; for x in 0..m.min(5) { paint_pixel(x,y,c("red")); } } }
        "IL" | "ISR" => { fill_solid(c("white")); for x in 0..12 { paint_pixel(x,1,c("blue")); paint_pixel(x,6,c("blue")); } for y in 2..6 { paint_pixel(6,y,c("blue")); } }
        "LB" | "LBN" => draw_stripes_h(p, &[(2,c("red")),(4,c("white")),(2,c("red"))]),
        "MA" | "MAR" => { fill_solid(c("red")); paint_pixel(5,3,c("green")); paint_pixel(6,3,c("green")); paint_pixel(5,4,c("green")); paint_pixel(6,4,c("green")); }
        "DZ" | "ALG" => { draw_stripes_v(p, &[(6,c("green")),(6,c("white"))]); paint_pixel(5,3,c("red")); paint_pixel(6,3,c("red")); paint_pixel(5,4,c("red")); }
        "TN" | "TUN" => { fill_solid(c("red")); for y in 2..6 { for x in 4..8 { paint_pixel(x,y,c("white")); } } paint_pixel(6,3,c("red")); paint_pixel(6,4,c("red")); }
        "LY" | "LBA" | "LBY" => { draw_stripes_h(p, &[(2,c("red")),(4,c("black")),(2,c("green"))]); paint_pixel(5,3,c("white")); paint_pixel(6,3,c("white")); paint_pixel(6,4,c("white")); }
        "KZ" | "KAZ" => { fill_solid(c("cyan")); paint_pixel(5,3,c("yellow")); paint_pixel(6,3,c("yellow")); paint_pixel(5,4,c("yellow")); paint_pixel(6,4,c("yellow")); paint_pixel(1,2,c("yellow")); paint_pixel(1,3,c("yellow")); paint_pixel(1,4,c("yellow")); paint_pixel(1,5,c("yellow")); }
        "UZ" | "UZB" => draw_stripes_h(p, &[(3,c("lightblue")),(2,c("white")),(3,c("green"))]),
        "TM" | "TKM" => { fill_solid(c("green")); for y in 0..8 { for x in 0..3 { paint_pixel(x,y,c("red")); } } }
        "AF" | "AFG" => draw_stripes_v(p, &[(4,c("black")),(4,c("red")),(4,c("green"))]),
        "GE" | "GEO" => { fill_solid(c("white")); for y in 0..8 { paint_pixel(5,y,c("red")); paint_pixel(6,y,c("red")); } for x in 0..12 { paint_pixel(x,3,c("red")); paint_pixel(x,4,c("red")); } }
        "MK" | "MKD" => { fill_solid(c("red")); paint_pixel(5,3,c("yellow")); paint_pixel(6,3,c("yellow")); paint_pixel(5,4,c("yellow")); paint_pixel(6,4,c("yellow")); }
        "AL" | "ALB" => { fill_solid(c("red")); paint_pixel(5,3,c("black")); paint_pixel(6,3,c("black")); paint_pixel(5,4,c("black")); paint_pixel(6,4,c("black")); paint_pixel(4,4,c("black")); paint_pixel(7,4,c("black")); }
        "RS" | "SRB" | "YUG" => draw_stripes_h(p, &[(3,c("red")),(2,c("darkblue")),(3,c("white"))]),
        "HR" | "CRO" => draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("blue"))]),
        "BA" | "BIH" => { fill_solid(c("blue")); for y in 1..7 { for x in 3..9 { if (x+y)%2==0 { paint_pixel(x,y,c("yellow")); } } } }
        "ME" | "MNE" => { fill_solid(c("red")); p.rect_stroke(Rect::from_min_size(pos2(ox,oy), vec2(draw_w,draw_h)), 0.0, Stroke::new(1.0_f32, c("gold")), StrokeKind::Inside); }
        "XK" | "KOS" => { fill_solid(c("darkblue")); paint_pixel(5,3,c("yellow")); paint_pixel(6,3,c("yellow")); paint_pixel(5,4,c("yellow")); paint_pixel(6,4,c("yellow")); }
        "MD" | "MDA" => draw_stripes_v(p, &[(4,c("blue")),(4,c("yellow")),(4,c("red"))]),
        "BY" | "BLR" => { draw_stripes_h(p, &[(6,c("red")),(2,c("green"))]); for y in 0..8 { paint_pixel(0,y,c("white")); if y%2==0 { paint_pixel(1,y,c("red")); } } }
        "CY" | "CYP" => { fill_solid(c("white")); for y in 2..6 { for x in 4..8 { paint_pixel(x,y,c("orange")); } } }
        "MT" | "MLT" => { draw_stripes_v(p, &[(6,c("white")),(6,c("red"))]); paint_pixel(2,2,c("red")); paint_pixel(2,3,c("red")); paint_pixel(1,3,c("red")); paint_pixel(3,3,c("red")); }
        "MC" | "MCO" => draw_stripes_h(p, &[(4,c("red")),(4,c("white"))]),
        "SM" | "SMR" => draw_stripes_h(p, &[(4,c("white")),(4,c("lightblue"))]),
        "VA" | "VAT" => draw_stripes_v(p, &[(6,c("yellow")),(6,c("white"))]),
        "LI" | "LIE" => draw_stripes_h(p, &[(4,c("blue")),(4,c("red"))]),
        "AD" | "AND" => draw_stripes_v(p, &[(4,c("blue")),(4,c("yellow")),(4,c("red"))]),
        "MX" | "MEX" => draw_stripes_v(p, &[(4,c("green")),(4,c("white")),(4,c("red"))]),
        "CA" | "CAN" => { draw_stripes_v(p, &[(3,c("red")),(6,c("white")),(3,c("red"))]); paint_pixel(5,3,c("red")); paint_pixel(6,3,c("red")); paint_pixel(5,4,c("red")); paint_pixel(6,4,c("red")); }
        "AU" | "AUS" => { fill_solid(c("darkblue")); for y in 0..4 { for x in 0..6 { paint_pixel(x,y,c("darkblue")); } } for y in 0..4 { paint_pixel(2,y,c("white")); paint_pixel(3,y,c("white")); } for x in 0..6 { paint_pixel(x,1,c("white")); paint_pixel(x,2,c("white")); } for y in 0..4 { paint_pixel(2,y,c("red")); paint_pixel(3,y,c("red")); } for x in 0..6 { paint_pixel(x,1,c("red")); paint_pixel(x,2,c("red")); } }
        "NZ" | "NZL" => { fill_solid(c("darkblue")); for y in 0..4 { paint_pixel(2,y,c("red")); paint_pixel(3,y,c("red")); } for x in 0..6 { paint_pixel(x,1,c("red")); paint_pixel(x,2,c("red")); } paint_pixel(9,2,c("red")); paint_pixel(8,4,c("red")); paint_pixel(10,5,c("red")); }
        "KR" | "KOR" => { fill_solid(c("white")); for y in 3..5 { for x in 5..7 { paint_pixel(x,y,c("red")); } } }
        "KP" | "PRK" => draw_stripes_h(p, &[(1,c("blue")),(1,c("white")),(4,c("red")),(1,c("white")),(1,c("blue"))]),
        "VN" | "VNM" => { fill_solid(c("red")); paint_pixel(6,3,c("yellow")); paint_pixel(5,4,c("yellow")); paint_pixel(6,4,c("yellow")); paint_pixel(7,4,c("yellow")); }
        "TH" | "THA" => draw_stripes_h(p, &[(1,c("red")),(1,c("white")),(4,c("darkblue")),(1,c("white")),(1,c("red"))]),
        "ID" | "IDN" => draw_stripes_h(p, &[(4,c("red")),(4,c("white"))]),
        "MY" | "MYS" => draw_stripes_h(p, &[(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white")),(1,c("red")),(1,c("white"))]),
        "PH" | "PHL" => { draw_stripes_h(p, &[(4,c("blue")),(4,c("red"))]); for y in 0..8 { let m = 4 - (y as i32-4).abs() as usize; for x in 0..m { paint_pixel(x,y,c("white")); } } }
        "ZA" | "ZAF" => { draw_stripes_h(p, &[(3,c("red")),(2,c("white")),(3,c("blue"))]); for y in 0..8 { let m = 5 - (y as i32-4).abs() as usize; for x in 0..m.min(6) { paint_pixel(x,y,c("green")); } } }
        "NG" | "NGA" => draw_stripes_v(p, &[(4,c("green")),(4,c("white")),(4,c("green"))]),
        "KE" | "KEN" => draw_stripes_h(p, &[(2,c("black")),(1,c("white")),(2,c("red")),(1,c("white")),(2,c("green"))]),
        "ET" | "ETH" => draw_stripes_h(p, &[(3,c("green")),(2,c("yellow")),(3,c("red"))]),
        "CU" | "CUB" => { draw_stripes_h(p, &[(2,c("blue")),(1,c("white")),(2,c("blue")),(1,c("white")),(2,c("blue"))]); for y in 0..8 { let m = 4 - (y as i32-4).abs() as usize; for x in 0..m { paint_pixel(x,y,c("red")); } } }
        "VE" | "VEN" => draw_stripes_h(p, &[(3,c("yellow")),(2,c("blue")),(3,c("red"))]),
        "CO" | "COL" => draw_stripes_h(p, &[(4,c("yellow")),(2,c("blue")),(2,c("red"))]),
        "CL" | "CHL" => { draw_stripes_h(p, &[(4,c("white")),(4,c("red"))]); for y in 0..4 { for x in 0..4 { paint_pixel(x,y,c("blue")); } } paint_pixel(2,2,c("white")); }
        "PE" | "PERU" => draw_stripes_v(p, &[(4,c("red")),(4,c("white")),(4,c("red"))]),
        "MN" | "MNG" => { draw_stripes_v(p, &[(4,c("red")),(4,c("blue")),(4,c("red"))]); paint_pixel(1,3,c("yellow")); paint_pixel(1,4,c("yellow")); }
        "PS" | "PSE" => { draw_stripes_h(p, &[(3,c("black")),(2,c("white")),(3,c("green"))]); for y in 0..8 { let m = 4 - (y as i32-4).abs() as usize; for x in 0..m { paint_pixel(x,y,c("red")); } } }
        "QA" | "QAT" => { fill_solid(c("darkred")); for y in 0..8 { for x in 0..3 { paint_pixel(x,y,c("white")); } } }
        "KW" | "KWT" => { draw_stripes_h(p, &[(3,c("green")),(2,c("white")),(3,c("red"))]); for y in 0..8 { let m = 3 - (y as i32-4).abs().max(0) as usize; for x in 0..m { paint_pixel(x,y,c("black")); } } }
        "OM" | "OMN" => { draw_stripes_h(p, &[(3,c("white")),(2,c("red")),(3,c("green"))]); for y in 0..8 { for x in 0..3 { paint_pixel(x,y,c("red")); } } }
        "BH" | "BHR" => { fill_solid(c("red")); for y in 0..8 { for x in 0..3 { paint_pixel(x,y,c("white")); } } }
        "NP" | "NPL" => { fill_solid(c("red")); for y in 0..8 { let m = 6 - (y as i32-4).abs() as usize; for x in 0..m.min(8) { paint_pixel(x,y,c("darkblue")); } } }
        "BD" | "BGD" => { fill_solid(c("darkgreen")); for y in 2..6 { for x in 4..7 { paint_pixel(x,y,c("red")); } } }
        "LK" | "LKA" => { draw_stripes_v(p, &[(2,c("green")),(2,c("orange")),(8,c("darkred"))]); }
        "MM" | "MMR" => draw_stripes_h(p, &[(3,c("yellow")),(2,c("green")),(3,c("red"))]),
        "KH" | "KHM" => draw_stripes_h(p, &[(2,c("blue")),(4,c("red")),(2,c("blue"))]),
        "LA" | "LAO" => draw_stripes_h(p, &[(2,c("red")),(4,c("darkblue")),(2,c("red"))]),
        "SG" | "SGP" => draw_stripes_h(p, &[(4,c("red")),(4,c("white"))]),
        "TW" | "TWN" => { fill_solid(c("red")); for y in 0..4 { for x in 0..5 { paint_pixel(x,y,c("darkblue")); } } }
        "HK" | "HKG" => { fill_solid(c("red")); paint_pixel(5,3,c("white")); paint_pixel(6,4,c("white")); paint_pixel(4,4,c("white")); paint_pixel(5,5,c("white")); }
        "MO" | "MAC" => { fill_solid(c("darkgreen")); paint_pixel(5,3,c("white")); paint_pixel(6,3,c("white")); paint_pixel(5,4,c("white")); paint_pixel(6,4,c("white")); }
        "GL" | "GRL" => draw_stripes_h(p, &[(4,c("white")),(4,c("red"))]),
        "FO" | "FRO" => draw_nordic(p, c("white"), c("red")),
        "AX" | "ALA" => { draw_nordic(p, c("blue"), c("yellow")); for y in 0..8 { paint_pixel(4,y,c("red")); } for x in 0..12 { paint_pixel(x,4,c("red")); } }
        _ => {
            // Generic fallback: two-color diagonal-ish banner from country color.
            fill_solid(fallback);
            for y in 0..8usize { for x in 0..12usize { if (x + y) % 3 == 0 { paint_pixel(x,y,Color32::from_rgba_unmultiplied(255,255,255,35)); } } }
            // small "?"-like center mark
            let dot = Color32::from_rgba_unmultiplied(0,0,0,70);
            paint_pixel(5,2,dot); paint_pixel(6,2,dot); paint_pixel(6,3,dot); paint_pixel(5,4,dot); paint_pixel(5,6,dot);
        }
    }

    // Pixel frame
    p.rect_stroke(
        Rect::from_min_size(pos2(ox, oy), vec2(draw_w, draw_h)),
        0.0,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 160)),
        StrokeKind::Inside,
    );
    p.rect_stroke(
        Rect::from_min_size(pos2(ox, oy), vec2(draw_w, draw_h)).expand(1.0),
        0.0,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 30)),
        StrokeKind::Outside,
    );
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GalleyKey {
    kind: u8,
    text: String,
    size_q: u32,
    wrap_q: u32,
}

#[derive(Clone, Copy)]
struct Flash {
    region: usize,
    color: [u8; 3],
    start: f64,
}

/// Result of a background scenario build, ready to be installed on the UI thread.
pub(crate) struct LoadedScenario {
    pub(crate) game: Game,
    pub(crate) renderer: MapRenderer,
    pub(crate) map_image: ColorImage,
    pub(crate) border_image: ColorImage,
    pub(crate) coast_image: ColorImage,
    pub(crate) front_image: ColorImage,
    pub(crate) front_key: u64,
}

pub(crate) struct ScenarioLoad {
    pub(crate) scenario: Scenario,
    pub(crate) rx: Receiver<LoadedScenario>,
    pub(crate) started: Instant,
}

pub struct App {
    game: Game,
    renderer: MapRenderer,
    tex: Option<TextureHandle>,
    border_tex: Option<TextureHandle>,
    coast_tex: Option<TextureHandle>,
    front_tex: Option<TextureHandle>,
    /// Cached text layouts for map labels so frames do not re-layout fonts.
    galley_cache: RefCell<HashMap<GalleyKey, Arc<Galley>>>,
    /// Clean map mode (toggled with H): hide UI panels and gameplay overlays,
    /// keeping country names, capitals and unknown-land labels on the map.
    map_only: bool,
    /// Show major (non-capital) cities on the map (toggled with C).
    show_major_cities: bool,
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
    /// «Армия» brush mode: false = fortify/mobilize, true = ruin. Shift inverts.
    army_brush_ruin: bool,
    army_brush_scope: ArmyBrushScope,
    army_brush_step: f32,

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
    loading: Option<ScenarioLoad>,
}

const SPEEDS: [f32; 4] = [1.0, 2.0, 4.0, 8.0];

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        let bold_fam = Self::install_style(ctx);

        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678_9ABC_DEF0);
        let game = Game::new_scenario(seed, Scenario::Europe1939);
        let mut renderer = MapRenderer::new(&game.data);
        renderer.rebuild_full(&game.data, &game.owner, &game.countries);
        Self::from_parts(ctx, game, renderer, bold_fam)
    }

    fn install_style(ctx: &egui::Context) -> FontFamily {
        // ---- Fonts --------------------------------------------------------
        // Handjet is a pixel display font with full Cyrillic support. Embedding
        // it keeps the pixel UI identical on every machine while the default
        // egui fonts remain as a fallback for rare glyphs.
        let mut fonts = egui::FontDefinitions::default();
        let fallback_prop = fonts
            .families
            .get(&FontFamily::Proportional)
            .cloned()
            .unwrap_or_default();
        fonts.font_data.insert(
            "pixel-reg".to_owned(),
            Arc::new(egui::FontData::from_static(include_bytes!(
                "../../assets/fonts/font.ttf"
            ))),
        );
        fonts.font_data.insert(
            "pixel-bold".to_owned(),
            Arc::new(egui::FontData::from_static(include_bytes!(
                "../../assets/fonts/font.ttf"
            ))),
        );
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(list) = fonts.families.get_mut(&family) {
                list.insert(0, "pixel-reg".to_owned());
            }
        }
        let bold_fam = FontFamily::Name("bold".into());
        let mut bold_list = vec!["pixel-bold".to_owned(), "pixel-reg".to_owned()];
        bold_list.extend(fallback_prop);
        fonts.families.insert(bold_fam.clone(), bold_list);
        ctx.set_fonts(fonts);

        // ---- Visual style -------------------------------------------------
        let mut v = egui::Visuals::dark();
        v.panel_fill = PANEL_BG;
        v.window_fill = PANEL_BG2;
        v.extreme_bg_color = Color32::from_rgb(8, 14, 24);
        v.faint_bg_color = Color32::from_rgb(17, 28, 44);
        v.override_text_color = Some(TEXT);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.window_stroke = Stroke::new(2.0_f32, BORDER);
        v.selection.bg_fill = Color32::from_rgb(46, 84, 128);
        v.selection.stroke = Stroke::new(1.5_f32, ACCENT2);
        v.widgets.noninteractive.bg_fill = PANEL_BG;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.5_f32, BORDER);
        v.widgets.noninteractive.corner_radius = CornerRadius::ZERO;
        v.widgets.inactive.bg_fill = ROW_BG;
        v.widgets.inactive.weak_bg_fill = ROW_BG;
        v.widgets.inactive.bg_stroke = Stroke::new(1.5_f32, BORDER);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.corner_radius = CornerRadius::ZERO;
        v.widgets.hovered.bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.hovered.bg_stroke = Stroke::new(2.0_f32, Color32::from_rgb(70, 110, 160));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.hovered.corner_radius = CornerRadius::ZERO;
        v.widgets.active.bg_fill = Color32::from_rgb(45, 76, 116);
        v.widgets.active.weak_bg_fill = Color32::from_rgb(45, 76, 116);
        v.widgets.active.bg_stroke = Stroke::new(2.0_f32, ACCENT2);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
        v.widgets.active.corner_radius = CornerRadius::ZERO;
        v.widgets.open.bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.open.weak_bg_fill = Color32::from_rgb(33, 53, 82);
        v.widgets.open.bg_stroke = Stroke::new(2.0_f32, Color32::from_rgb(70, 110, 160));
        v.widgets.open.corner_radius = CornerRadius::ZERO;
        ctx.set_visuals(v);

        let mut style = (*ctx.style()).clone();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 5.0);
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        ctx.set_style(style);
        bold_fam
    }

    fn from_parts(
        ctx: &egui::Context,
        game: Game,
        mut renderer: MapRenderer,
        bold_fam: FontFamily,
    ) -> Self {
        // ---- Game + initial map texture ----------------------------------
        renderer.rebuild_full(&game.data, &game.owner, &game.countries);
        let tex = ctx.load_texture("europe_map", renderer.image(), TextureOptions::NEAREST);
        let border_tex = ctx.load_texture(
            "europe_border",
            renderer.border_image(),
            TextureOptions::NEAREST,
        );
        let coast_tex = ctx.load_texture(
            "europe_coast",
            renderer.coast_image(),
            TextureOptions::NEAREST,
        );
        let front_tex = ctx.load_texture(
            "europe_front",
            renderer.front_overlay_image(),
            TextureOptions::NEAREST,
        );

        App {
            rendered_version: game.visual_version,
            rendered_front_key: 0,
            game,
            renderer,
            tex: Some(tex),
            border_tex: Some(border_tex),
            coast_tex: Some(coast_tex),
            front_tex: Some(front_tex),
            galley_cache: RefCell::new(HashMap::new()),
            map_only: false,
            show_major_cities: true,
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
            army_brush_ruin: false,
            army_brush_scope: ArmyBrushScope::Both,
            army_brush_step: 2.0,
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
            loading: None,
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

    /// Start building the chosen era in a worker thread so the menu never
    /// freezes while the map, its links and the raster layers are prepared.
    pub(crate) fn begin_scenario_load(&mut self, scenario: Scenario, ctx: &egui::Context) {
        let ai_wars = self.game.ai_wars;
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678_9ABC_DEF0)
            ^ self.start.elapsed().as_nanos() as u64;
        let (tx, rx) = mpsc::channel();
        let repaint_ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("scenario-loader".to_string())
            .spawn(move || {
                let mut game = Game::new_scenario(seed, scenario);
                game.ai_wars = ai_wars;
                let mut renderer = MapRenderer::new(&game.data);
                renderer.rebuild_full(&game.data, &game.owner, &game.countries);
                let fronts = game.front_views();
                renderer.update_fronts(&game.data, &fronts);
                let front_key = Self::front_key(&fronts);
                let loaded = LoadedScenario {
                    map_image: renderer.image(),
                    border_image: renderer.border_image(),
                    coast_image: renderer.coast_image(),
                    front_image: renderer.front_overlay_image(),
                    front_key,
                    game,
                    renderer,
                };
                let _ = tx.send(loaded);
                repaint_ctx.request_repaint();
            });
        self.loading = Some(ScenarioLoad {
            scenario,
            rx,
            started: Instant::now(),
        });
        self.paused = true;
        self.drag = None;
        self.screen = Screen::Loading;
        ctx.request_repaint();
    }

    pub(crate) fn install_loaded_scenario(&mut self, loaded: LoadedScenario, ctx: &egui::Context) {
        let LoadedScenario {
            game,
            renderer,
            map_image,
            border_image,
            coast_image,
            front_image,
            front_key,
        } = loaded;
        self.game = game;
        self.renderer = renderer;
        if let Some(tex) = &mut self.tex {
            tex.set(map_image, TextureOptions::NEAREST);
        } else {
            self.tex = Some(ctx.load_texture("europe_map", map_image, TextureOptions::NEAREST));
        }
        if let Some(tex) = &mut self.border_tex {
            tex.set(border_image, TextureOptions::NEAREST);
        } else {
            self.border_tex =
                Some(ctx.load_texture("europe_border", border_image, TextureOptions::NEAREST));
        }
        if let Some(tex) = &mut self.coast_tex {
            tex.set(coast_image, TextureOptions::NEAREST);
        } else {
            self.coast_tex =
                Some(ctx.load_texture("europe_coast", coast_image, TextureOptions::NEAREST));
        }
        if let Some(tex) = &mut self.front_tex {
            tex.set(front_image, TextureOptions::NEAREST);
        } else {
            self.front_tex =
                Some(ctx.load_texture("europe_front", front_image, TextureOptions::NEAREST));
        }
        self.reset_play_session();
        self.rendered_version = self.game.visual_version;
        self.rendered_front_key = front_key;
        self.map_only = false;
        self.game_started = true;
        self.menu_was_paused = true;
        self.loading = None;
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

    fn front_key(fronts: &[game::FrontView]) -> u64 {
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
            tex.set(img, TextureOptions::NEAREST);
        } else {
            self.tex = Some(ctx.load_texture("europe_map", img, TextureOptions::NEAREST));
        }
        let border = self.renderer.border_image();
        if let Some(tex) = &mut self.border_tex {
            tex.set(border, TextureOptions::NEAREST);
        } else {
            self.border_tex =
                Some(ctx.load_texture("europe_border", border, TextureOptions::NEAREST));
        }
        let coast = self.renderer.coast_image();
        if let Some(tex) = &mut self.coast_tex {
            tex.set(coast, TextureOptions::NEAREST);
        } else {
            self.coast_tex = Some(ctx.load_texture("europe_coast", coast, TextureOptions::NEAREST));
        }
        let fronts = self.renderer.front_overlay_image();
        if let Some(tex) = &mut self.front_tex {
            tex.set(fronts, TextureOptions::NEAREST);
        } else {
            self.front_tex =
                Some(ctx.load_texture("europe_front", fronts, TextureOptions::NEAREST));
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
                    tex.set_partial([min[0], min[1]], sub, TextureOptions::NEAREST);
                    let border_sub = self.renderer.border_sub_image(min, max);
                    if let Some(border_tex) = &mut self.border_tex {
                        border_tex.set_partial(
                            [min[0], min[1]],
                            border_sub,
                            TextureOptions::NEAREST,
                        );
                    }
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
                    tex.set_partial([min[0], min[1]], sub, TextureOptions::NEAREST);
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
        let (space, esc, r, h, c, m, x, k1, k2, k3, k4, k5, k6) = ctx.input(|i| {
            (
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::R),
                i.key_pressed(Key::H),
                i.key_pressed(Key::C),
                i.key_pressed(Key::M),
                i.key_pressed(Key::X),
                i.key_pressed(Key::Num1),
                i.key_pressed(Key::Num2),
                i.key_pressed(Key::Num3),
                i.key_pressed(Key::Num4),
                i.key_pressed(Key::Num5),
                i.key_pressed(Key::Num6),
            )
        });
        if space {
            self.paused = !self.paused;
        }
        if h {
            self.map_only = !self.map_only;
        }
        if c {
            self.show_major_cities = !self.show_major_cities;
        }
        if m {
            self.open_main_menu();
        }
        if esc {
            self.open_main_menu();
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
        if k6 {
            self.set_tool(Tool::Army);
        }
        if x && self.tool == Tool::Army {
            self.army_brush_ruin = !self.army_brush_ruin;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        match self.screen {
            Screen::MainMenu => {
                self.show_main_menu(ctx);
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            Screen::EraSelect => {
                self.show_era_select(ctx);
                ctx.request_repaint_after(Duration::from_millis(16));
                return;
            }
            Screen::Loading => {
                self.show_loading(ctx);
                ctx.request_repaint_after(Duration::from_millis(16));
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
        self.show_game_panels(ctx);

        // Rebuild map if a click in the panels/map changed ownership; keep
        // animations smooth while unpaused.
        let dirty = self.rendered_version != self.game.visual_version;
        let animating = !self.flashes.is_empty() || self.drag.is_some();
        if dirty || animating || !self.paused {
            ctx.request_repaint();
        }
    }
}

impl App {
    fn show_game_panels(&mut self, ctx: &egui::Context) {
        if !self.map_only {
            let top_frame = egui::Frame::new()
                .fill(PANEL_BG)
                .inner_margin(egui::Margin::symmetric(12, 8))
                .stroke(Stroke::new(2.0_f32, BORDER));
            egui::TopBottomPanel::top("top_bar")
                .frame(top_frame)
                .resizable(true)
                .show_separator_line(true)
                .default_height(52.0)
                .height_range(44.0..=200.0)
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
            let left_max = (win_w * 0.45).clamp(240.0, 600.0);
            let right_max = (win_w * 0.5).clamp(280.0, 720.0);
            egui::SidePanel::left("left_panel")
                .resizable(true)
                .show_separator_line(true)
                .default_width(left_w)
                .width_range(190.0..=left_max)
                .frame(side_frame)
                .show(ctx, |ui| self.show_left(ui));
            egui::SidePanel::right("right_panel")
                .resizable(true)
                .show_separator_line(true)
                .default_width(right_w)
                .width_range(236.0..=right_max)
                .frame(side_frame)
                .show(ctx, |ui| self.show_right(ui));
        }

        let map_frame = egui::Frame::new()
            .fill(Color32::from_rgb(5, 10, 19))
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default()
            .frame(map_frame)
            .show(ctx, |ui| self.show_map(ui));
    }
}

/// Small helper so main can read a hex color if needed elsewhere.
#[allow(dead_code)]
pub fn color_from_hex(s: &str) -> Color32 {
    let [r, g, b] = parse_hex(s);
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::map::{SOLDIER_REVEAL_END, paint_soldiers, soldier_position, soldier_reveal};
    use super::*;
    use eframe::egui::{Context, LayerId, RawInput};
    use game::{Country, Soldier, SoldierSide};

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
    fn soldiers_render_only_when_zoomed_in_and_are_viewport_culled() {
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
            "soldiers must stay hidden until zoomed in"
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

    #[test]
    fn dump_preview() {
        let g = Game::new(42);
        let mut r = engine::render::MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        let img = r.image();
        let mut out = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
        let data = &img.pixels;
        for px in data {
            out.extend_from_slice(&[px.r(), px.g(), px.b()]);
        }
        std::fs::write("/tmp/opencode/map_preview.ppm", out).unwrap();
    }

    #[test]
    fn unknown_lands_render_white_and_recolor_on_capture() {
        for scenario in [Scenario::Europe480, Scenario::Europe862] {
            let mut g = Game::new_scenario(42, scenario);
            let mut r = engine::render::MapRenderer::new(&g.data);
            r.rebuild_full(&g.data, &g.owner, &g.countries);
            let img = r.image();
            let sx = r.width as f32 / g.data.aspect;
            let sy = r.height as f32;
            // Brightest interior sample of a region avoids dark border strokes.
            let interior_pixel = |rid: usize, img: &eframe::egui::ColorImage| -> Option<(usize, usize)> {
                let b = g.data.regions[rid].bbox;
                let mut best: Option<((usize, usize), u32)> = None;
                for iy in 0..9 {
                    for ix in 0..9 {
                        let x = b[0] + (b[2] - b[0]) * (ix as f32 + 0.5) / 9.0;
                        let y = b[1] + (b[3] - b[1]) * (iy as f32 + 0.5) / 9.0;
                        if engine::data::region_at(&g.data, x, y) == Some(rid) {
                            let px = (x * sx).floor().min((r.width - 1) as f32) as usize;
                            let py = (y * sy).floor().min((r.height - 1) as f32) as usize;
                            let p = img.pixels[py * r.width as usize + px];
                            let lum = p.r() as u32 + p.g() as u32 + p.b() as u32;
                            if best.is_none_or(|(_, bl)| lum > bl) {
                                best = Some(((px, py), lum));
                            }
                        }
                    }
                }
                best.map(|(pos, _)| pos)
            };

            let mut sampled = Vec::new();
            for (rid, owner) in g.owner.iter().enumerate() {
                if owner.is_some() {
                    continue;
                }
                if let Some((px, py)) = interior_pixel(rid, &img) {
                    let p = img.pixels[py * r.width as usize + px];
                    assert!(
                        p.r() >= 235 && p.g() >= 235 && p.b() >= 235,
                        "unknown region {rid} should render white on {scenario:?}, got {p:?}"
                    );
                    sampled.push((rid, px, py));
                }
            }
            assert!(!sampled.is_empty(), "expected sampled unknown regions");

            // Capture one unknown region: its white pixel must take the new owner's color.
            let (target, px, py) = sampled[0];
            let cid = (0..g.countries.len())
                .find(|&c| {
                    let col = g.countries[c].color;
                    c != 0 && col[0].min(col[1]).min(col[2]) < 200
                })
                .unwrap_or(0);
            assert!(g.assign_region(target, cid));
            let dirty = std::mem::take(&mut g.dirty_regions);
            r.update(&g.data, &g.owner, &g.countries, &dirty);
            let updated = r.image();
            let p = updated.pixels[py * r.width as usize + px];
            assert!(
                !(p.r() >= 235 && p.g() >= 235 && p.b() >= 235),
                "captured unknown region should no longer be white, got {p:?}"
            );
        }
    }

    #[test]
    fn incremental_update_returns_small_rects() {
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
        let mut r = engine::render::MapRenderer::new(&g.data);
        r.rebuild_full(&g.data, &g.owner, &g.countries);
        g.declare_war(de, fr);
        let mut saw_front = false;
        for _ in 0..200 {
            g.tick_day();
            let dirty = std::mem::take(&mut g.dirty_regions);
            if !dirty.is_empty() {
                let full_refresh = dirty.iter().any(|&rid| {
                    let bbox = g.data.regions[rid].bbox;
                    (bbox[2] - bbox[0]) * (r.width as f32 / g.data.aspect) < 2.0
                        || (bbox[3] - bbox[1]) * (r.height as f32) < 2.0
                });
                let rects = r.update(&g.data, &g.owner, &g.countries, &dirty);
                if full_refresh {
                    assert_eq!(rects, vec![([0, 0], [r.width as usize, r.height as usize])]);
                }
                for (min, max) in rects {
                    assert!(max[0] <= r.width as usize && max[1] <= r.height as usize);
                    let img = r.sub_image(min, max);
                    assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
                    if !full_refresh {
                        assert!(
                            (max[0] - min[0]) * (max[1] - min[1])
                                < (r.width * r.height / 4) as usize
                        );
                    }
                }
            }
            let fronts = g.front_views();
            saw_front |= !fronts.is_empty();
            for (min, max) in r.update_fronts(&g.data, &fronts) {
                let img = r.front_sub_image(min, max);
                assert_eq!(img.size, [max[0] - min[0], max[1] - min[1]]);
            }
        }
        assert!(saw_front, "war should have produced a front");
    }

    #[test]
    fn capturing_a_small_region_matches_a_full_pixel_art_rebuild() {
        let mut game = Game::new_scenario(42, Scenario::Europe1939);
        let (rid, neighbor) = game
            .data
            .borders
            .iter()
            .flat_map(|border| [(border.a, border.b), (border.b, border.a)])
            .filter(|&(rid, neighbor)| game.owner[rid] != game.owner[neighbor])
            .min_by(|&(a, _), &(b, _)| {
                let area = |rid: usize| {
                    let bbox = game.data.regions[rid].bbox;
                    (bbox[2] - bbox[0]) * (bbox[3] - bbox[1])
                };
                area(a).total_cmp(&area(b))
            })
            .expect("map should have a contested region border");
        let next_owner = game.owner[neighbor].expect("neighbor should have an owner");
        let mut incremental = MapRenderer::new(&game.data);
        incremental.rebuild_full(&game.data, &game.owner, &game.countries);

        assert!(game.assign_region(rid, next_owner));
        let dirty = std::mem::take(&mut game.dirty_regions);
        let rects = incremental.update(&game.data, &game.owner, &game.countries, &dirty);
        assert_eq!(
            rects,
            vec![(
                [0, 0],
                [incremental.width as usize, incremental.height as usize]
            )]
        );

        let mut full = MapRenderer::new(&game.data);
        full.rebuild_full(&game.data, &game.owner, &game.countries);
        let incremental_image = incremental.image();
        let full_image = full.image();
        let changed: Vec<usize> = incremental_image
            .pixels
            .iter()
            .zip(&full_image.pixels)
            .enumerate()
            .filter_map(|(idx, (a, b))| (a != b).then_some(idx))
            .collect();
        assert!(
            changed.is_empty(),
            "incremental capture of {} changed {} map pixels; bounds {:?}; region bbox {:?}; label {:?}; pixel {:?} -> {:?}",
            game.data.regions[rid].name,
            changed.len(),
            changed
                .iter()
                .fold([usize::MAX, usize::MAX, 0, 0], |[x0, y0, x1, y1], idx| {
                    let x = idx % incremental_image.size[0];
                    let y = idx / incremental_image.size[0];
                    [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
                }),
            game.data.regions[rid].bbox,
            game.data.regions[rid].label,
            changed.first().map(|idx| incremental_image.pixels[*idx]),
            changed.first().map(|idx| full_image.pixels[*idx])
        );
        assert_eq!(
            incremental.border_image().pixels,
            full.border_image().pixels,
            "incremental capture should repaint country borders identically"
        );
    }
}
