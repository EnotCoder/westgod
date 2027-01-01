//! Main menu, era selection and toolbar/tool definitions.

use std::f32::consts::TAU;
use std::sync::mpsc::TryRecvError;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontFamily, FontId, Key, Rect, RichText, Sense, Stroke,
    StrokeKind, pos2, vec2,
};

use super::{ACCENT, ACCENT2, App, BORDER, PANEL_BG, TEXT, TEXT_DIM};
use game::Scenario;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Cursor,
    Assign,
    Army,
    NewCountry,
    War,
    Peace,
}

impl Tool {
    pub(super) fn label(self) -> &'static str {
        match self {
            Tool::Cursor => "Курсор",
            Tool::Assign => "Земли",
            Tool::Army => "Армия",
            Tool::NewCountry => "Новая страна",
            Tool::War => "Война",
            Tool::Peace => "Мир",
        }
    }
    pub(super) fn tip(self) -> &'static str {
        match self {
            Tool::Cursor => "Выбирать области и государства на карте (1)",
            Tool::Assign => "Присваивать области выбранной стране — клик или перетаскивание (2)",
            Tool::Army => {
                "Кисть армии: ЛКМ — прокачать область, Shift+ЛКМ — разорить (6). ПКМ — сдвиг карты"
            }
            Tool::NewCountry => "Создать новое государство из выбранной области (3)",
            Tool::War => "Объявить войну: кликните по области первой страны, затем второй (4)",
            Tool::Peace => "Заключить мир: кликните по области первой страны, затем второй (5)",
        }
    }
}

/// Which regional military stat the «Армия» brush changes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArmyBrushScope {
    Both,
    Fort,
    Recruit,
}

impl ArmyBrushScope {
    pub(super) fn label(self) -> &'static str {
        match self {
            ArmyBrushScope::Both => "Всё",
            ArmyBrushScope::Fort => "Укрепл.",
            ArmyBrushScope::Recruit => "База",
        }
    }

    pub(super) fn full_label(self) -> &'static str {
        match self {
            ArmyBrushScope::Both => "укрепления + база",
            ArmyBrushScope::Fort => "укрепления",
            ArmyBrushScope::Recruit => "военная база",
        }
    }
}

/// Top-level screens before the map becomes interactive.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    MainMenu,
    EraSelect,
    Loading,
    Playing,
}

fn menu_button(
    ui: &mut egui::Ui,
    text: &str,
    width: f32,
    height: f32,
    primary: bool,
    bold_fam: &FontFamily,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let pressed = resp.is_pointer_button_down_on();
    let (fill, stroke_col, text_col) = if primary {
        (
            if hovered {
                Color32::from_rgb(255, 221, 132)
            } else {
                ACCENT
            },
            Color32::from_rgb(255, 240, 190),
            Color32::from_rgb(18, 22, 30),
        )
    } else if hovered {
        (Color32::from_rgb(30, 52, 82), ACCENT2, Color32::WHITE)
    } else {
        (Color32::from_rgb(18, 31, 50), BORDER, TEXT)
    };
    let p = ui.painter();
    // Chunky hard shadow and sharp 2px border give the menu its pixel look.
    p.rect_filled(
        rect.translate(vec2(4.0, 4.0)),
        0.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 125),
    );
    let offset = if pressed {
        vec2(2.0, 2.0)
    } else {
        vec2(0.0, 0.0)
    };
    let face = rect.translate(offset);
    p.rect_filled(face, 0.0, fill);
    p.rect_stroke(
        face,
        0.0,
        Stroke::new(2.0_f32, stroke_col),
        StrokeKind::Inside,
    );
    p.text(
        face.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(if primary { 17.0 } else { 14.5 }, bold_fam.clone()),
        text_col,
    );
    resp
}

/// One selectable era card on the scenario screen. The whole card is the
/// button, with a large year, summary and a highlighted call to action.
fn era_card(ui: &mut egui::Ui, scenario: Scenario, w: f32, h: f32, bold_fam: &FontFamily) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let p = ui.painter();
    let accent = scenario.accent();
    let accent_col = Color32::from_rgb(accent[0], accent[1], accent[2]);

    p.rect_filled(
        rect.translate(vec2(6.0, 6.0)),
        0.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 140),
    );
    p.rect_filled(
        rect,
        0.0,
        if hovered {
            Color32::from_rgb(21, 39, 63)
        } else {
            Color32::from_rgb(12, 23, 39)
        },
    );
    p.rect_stroke(
        rect,
        0.0,
        Stroke::new(
            if hovered { 2.5_f32 } else { 2.0_f32 },
            if hovered { accent_col } else { BORDER },
        ),
        StrokeKind::Inside,
    );

    let pad = 20.0;
    let left = rect.left() + pad;
    let right = rect.right() - pad;

    // Small era badge at the top, leaving the year its own full-width line.
    let badge_galley = p.layout_no_wrap(
        scenario.badge().to_string(),
        FontId::new(10.5, bold_fam.clone()),
        accent_col,
    );
    let badge_w = badge_galley.size().x + 16.0;
    let badge_h = badge_galley.size().y + 7.0;
    let badge_rect = Rect::from_min_size(pos2(left, rect.top() + pad), vec2(badge_w, badge_h));
    p.rect_filled(
        badge_rect,
        0.0,
        Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 28),
    );
    p.rect_stroke(
        badge_rect,
        0.0,
        Stroke::new(
            1.5_f32,
            Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 170),
        ),
        StrokeKind::Inside,
    );
    p.galley(badge_rect.min + vec2(8.0, 3.5), badge_galley, accent_col);

    let year_galley = p.layout_no_wrap(
        scenario.label().to_string(),
        FontId::new(44.0, bold_fam.clone()),
        accent_col,
    );
    let mut y = badge_rect.bottom() + 2.0;
    let year_h = year_galley.size().y;
    p.galley(pos2(left, y), year_galley, accent_col);
    y += year_h + 1.0;

    let title_galley = p.layout_no_wrap(
        scenario.title().to_string(),
        FontId::new(18.0, bold_fam.clone()),
        TEXT,
    );
    let title_h = title_galley.size().y;
    p.galley(pos2(left, y), title_galley, TEXT);
    y += title_h + 1.0;

    let date_galley = p.layout_no_wrap(
        scenario.date_label().to_string(),
        FontId::proportional(12.0),
        TEXT_DIM,
    );
    let date_h = date_galley.size().y;
    p.galley(pos2(left, y), date_galley, TEXT_DIM);
    y += date_h + 10.0;

    p.line_segment(
        [pos2(left, y), pos2(right, y)],
        Stroke::new(1.5_f32, BORDER),
    );
    y += 11.0;

    let desc_col = Color32::from_rgb(198, 212, 228);
    let desc_galley = p.layout(
        scenario.description().to_string(),
        FontId::proportional(13.0),
        desc_col,
        w - 2.0 * pad,
    );
    p.galley(pos2(left, y), desc_galley, desc_col);

    let btn_rect = Rect::from_min_size(
        pos2(left, rect.bottom() - pad - 42.0),
        vec2(right - left, 42.0),
    );
    let (btn_fill, btn_text) = if hovered {
        (accent_col, Color32::from_rgb(14, 20, 28))
    } else {
        (Color32::from_rgb(22, 39, 63), accent_col)
    };
    p.rect_filled(
        btn_rect.translate(vec2(3.0, 3.0)),
        0.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 120),
    );
    p.rect_filled(btn_rect, 0.0, btn_fill);
    p.rect_stroke(
        btn_rect,
        0.0,
        Stroke::new(
            2.0_f32,
            Color32::from_rgba_unmultiplied(
                accent[0],
                accent[1],
                accent[2],
                if hovered { 255 } else { 175 },
            ),
        ),
        StrokeKind::Inside,
    );
    p.text(
        btn_rect.center(),
        Align2::CENTER_CENTER,
        "НАЧАТЬ ИГРУ  >",
        FontId::new(14.5, bold_fam.clone()),
        btn_text,
    );

    let clicked = resp.clicked();
    resp.on_hover_text(format!("Начать игру: {}", scenario.title()));
    clicked
}

/// UV sub-rectangle of the map texture covering `rect` with its original
/// aspect ratio (cropping overflow instead of stretching), plus slow drift/zoom.
fn menu_backdrop_uv(map_aspect: f32, rect: Rect, time: f32) -> Rect {
    let map_aspect = map_aspect.max(1e-3);
    let rect_aspect = (rect.width() / rect.height().max(1.0)).max(1e-3);
    // Drawing a UV slice (vis_w x vis_h) into `rect` keeps proportions when
    // (vis_w / vis_h) * map_aspect == rect_aspect. Take the largest such slice
    // inside [0, 1] so it fills the window without borders.
    let (base_w, base_h) = if rect_aspect >= map_aspect {
        // Window is wider than the map: fit width, crop top and bottom.
        (1.0, map_aspect / rect_aspect)
    } else {
        // Window is narrower than the map: fit height, crop left and right.
        (rect_aspect / map_aspect, 1.0)
    };
    // Slow Ken Burns zoom + drift, kept inside the map's bounds.
    let zoom = 1.10 + 0.035 * (time * 0.17).sin();
    let vis_w = (base_w / zoom).clamp(0.0, 1.0);
    let vis_h = (base_h / zoom).clamp(0.0, 1.0);
    let drift_x = 0.030 * (time * 0.11).sin();
    let drift_y = 0.020 * (time * 0.13 + 1.2).cos();
    let u0 = (0.5 + drift_x - vis_w * 0.5).clamp(0.0, 1.0 - vis_w);
    let v0 = (0.5 + drift_y - vis_h * 0.5).clamp(0.0, 1.0 - vis_h);
    Rect::from_min_max(pos2(u0, v0), pos2(u0 + vis_w, v0 + vis_h))
}

/// Era cards laid out as centered rows (a short last row is centered too).
/// Explicit positions are used instead of `egui::Grid`, which ignores
/// `vertical_centered` and always starts cells from the left edge.
fn show_era_cards(ui: &mut egui::Ui, window_rect: Rect, bold_fam: &FontFamily) -> Option<Scenario> {
    let mut chosen = None;
    let gap = 16.0;
    let side = 24.0;
    let count = Scenario::ALL.len();
    let columns = if window_rect.width() >= 1180.0 {
        4
    } else if window_rect.width() >= 760.0 {
        3
    } else {
        2
    };
    let columns_f = columns as f32;
    let rows = count.div_ceil(columns) as f32;
    let card_h = (window_rect.height() * 0.34).clamp(300.0, 330.0);
    let k = (window_rect.width() / 1440.0).clamp(0.72, 1.18);
    let grid_h = rows * card_h + (rows - 1.0) * gap;
    let scroll_h = (window_rect.height() - 178.0 * k).clamp(280.0, grid_h);

    egui::ScrollArea::vertical()
        .id_salt("era_select_cards")
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail_w = ui.available_width();
            let card_w =
                ((avail_w - 2.0 * side - gap * (columns_f - 1.0)) / columns_f).clamp(230.0, 405.0);
            // Reserve the grid height for the scroll area without creating a
            // widget that could cover the cards.
            let (_, block) = ui.allocate_space(vec2(avail_w, grid_h));

            for (row, chunk) in Scenario::ALL.chunks(columns).enumerate() {
                let row_len = chunk.len() as f32;
                let row_w = row_len * card_w + (row_len - 1.0) * gap;
                let row_left = block.center().x - row_w * 0.5;
                let top = block.top() + row as f32 * (card_h + gap);
                for (col, &sc) in chunk.iter().enumerate() {
                    let card_rect = Rect::from_min_size(
                        pos2(row_left + col as f32 * (card_w + gap), top),
                        vec2(card_w, card_h),
                    );
                    let mut card_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("era_card", sc.label()))
                            .max_rect(card_rect)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    if era_card(&mut card_ui, sc, card_w, card_h, bold_fam) {
                        chosen = Some(sc);
                    }
                }
            }
        });
    chosen
}

impl App {
    /// Paint the current map as a dark, full-window backdrop for the menus,
    /// with a slow camera drift and zoom.
    fn paint_menu_backdrop(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        overlay_alpha: u8,
        time: f32,
    ) {
        painter.rect_filled(rect, 0.0, Color32::from_rgb(5, 10, 19));
        if let Some(tex) = &self.tex {
            let tex_size = tex.size_vec2();
            let map_aspect = if tex_size.y > 0.0 {
                tex_size.x / tex_size.y
            } else {
                self.game.data.aspect
            };
            let uv = menu_backdrop_uv(map_aspect, rect, time);
            painter.image(
                tex.id(),
                rect,
                uv,
                Color32::from_rgba_unmultiplied(255, 255, 255, 165),
            );
        }
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(5, 10, 19, overlay_alpha),
        );
    }

    pub(super) fn show_main_menu(&mut self, ctx: &egui::Context) {
        let mut want_continue = false;
        let mut want_play = false;
        let mut want_quit = false;
        let time = ctx.input(|i| i.time) as f32;
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 180, time);
            let k = (rect.width() / 1440.0).clamp(0.72, 1.18);
            let btn_w = 330.0 * k;
            let btn_h = 54.0 * k;
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.16).max(26.0));
                ui.label(
                    RichText::new("ИСТОРИЧЕСКАЯ СТРАТЕГИЯ")
                        .size(12.0 * k)
                        .color(ACCENT2),
                );
                ui.add_space(2.0);
                ui.label(self.rich_bold("West God", 68.0 * k, ACCENT));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(
                        "Перекроите границы, разожгите войны и решите, какой будет Европа",
                    )
                    .size(15.0 * k)
                    .color(TEXT),
                );
                ui.add_space(36.0 * k);
                if self.game_started {
                    let resp = menu_button(ui, "ПРОДОЛЖИТЬ", btn_w, btn_h, true, &self.bold_fam)
                        .on_hover_text("Вернуться к текущей партии");
                    if resp.clicked() {
                        want_continue = true;
                    }
                    ui.add_space(10.0);
                    let resp = menu_button(
                        ui,
                        "ВЫБРАТЬ ЭПОХУ",
                        btn_w,
                        btn_h * 0.82,
                        false,
                        &self.bold_fam,
                    )
                    .on_hover_text("Начать новую партию");
                    if resp.clicked() {
                        want_play = true;
                    }
                } else {
                    let resp = menu_button(ui, "ИГРАТЬ", btn_w, btn_h, true, &self.bold_fam)
                        .on_hover_text("Выбрать эпоху и начать");
                    if resp.clicked() {
                        want_play = true;
                    }
                }
                ui.add_space(10.0);
                let resp = menu_button(ui, "ВЫХОД", btn_w, btn_h * 0.78, false, &self.bold_fam);
                if resp.clicked() {
                    want_quit = true;
                }
                if !self.game_started {
                    ui.add_space(26.0 * k);
                    ui.label(
                        RichText::new(
                            "Войны, революции, солдаты и передел границ — всё на одной карте",
                        )
                        .size(11.5)
                        .color(TEXT_DIM),
                    );
                }
            });
        });
        if want_quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if want_continue {
            self.continue_game();
        } else if want_play {
            self.screen = Screen::EraSelect;
        }
    }

    pub(super) fn show_era_select(&mut self, ctx: &egui::Context) {
        let mut chosen: Option<Scenario> = None;
        let mut back = false;
        let time = ctx.input(|i| i.time) as f32;
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 202, time);
            let k = (rect.width() / 1440.0).clamp(0.72, 1.18);
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.035).max(10.0));
                ui.label(self.rich_bold("ВЫБЕРИТЕ ЭПОХУ", 40.0 * k, TEXT));
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Каждая эпоха — своя карта Европы, страны, границы и войны")
                        .size(14.0 * k)
                        .color(TEXT_DIM),
                );
                ui.add_space(12.0 * k);
            });

            chosen = show_era_cards(ui, rect, &self.bold_fam);
            ui.add_space(10.0);
            ui.vertical_centered(|ui| {
                let resp = menu_button(ui, "< НАЗАД", 190.0 * k, 42.0, false, &self.bold_fam);
                if resp.clicked() {
                    back = true;
                }
            });
        });
        if let Some(scenario) = chosen {
            self.begin_scenario_load(scenario, ctx);
        } else if back || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.screen = Screen::MainMenu;
        }
    }

    pub(super) fn show_loading(&mut self, ctx: &egui::Context) {
        let mut loaded = None;
        let mut disconnected = false;
        if let Some(load) = &self.loading {
            match load.rx.try_recv() {
                Ok(result) => loaded = Some(result),
                Err(TryRecvError::Disconnected) => disconnected = true,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(result) = loaded {
            self.install_loaded_scenario(result, ctx);
            return;
        }
        if disconnected {
            self.loading = None;
            self.screen = Screen::EraSelect;
            return;
        }
        let Some(load) = &self.loading else {
            self.screen = Screen::EraSelect;
            return;
        };
        let scenario = load.scenario;
        let elapsed = load.started.elapsed().as_secs_f32();
        let time = ctx.input(|i| i.time) as f32;
        let accent = scenario.accent();
        let accent_col = Color32::from_rgb(accent[0], accent[1], accent[2]);
        let mut cancel = false;
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 214, time);

            let k = (rect.width() / 1440.0).clamp(0.78, 1.15);
            let card_w = (rect.width() * 0.46).clamp(420.0, 620.0);
            let card_h = 330.0;
            let card = Rect::from_center_size(rect.center(), vec2(card_w, card_h));
            painter.rect_filled(
                card.translate(vec2(7.0, 7.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            );
            painter.rect_filled(card, 0.0, Color32::from_rgba_unmultiplied(10, 20, 36, 245));
            painter.rect_stroke(
                card,
                0.0,
                Stroke::new(
                    2.0_f32,
                    Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 195),
                ),
                StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_size(card.min + vec2(24.0, 0.0), vec2(card.width() - 48.0, 4.0)),
                0.0,
                accent_col,
            );

            // Rotating staircase of pixel blocks.
            let spinner_c = pos2(card.center().x, card.top() + 62.0);
            let dots = 16;
            for i in 0..dots {
                let t = i as f32 / dots as f32;
                let angle = time * 2.6 + t * TAU;
                let alpha = (35.0 + 220.0 * t.powf(2.0)) as u8;
                let p = spinner_c + vec2(angle.cos(), angle.sin()) * (23.0 + 3.0 * t);
                let side = 3.5 + 3.0 * t;
                painter.rect_filled(
                    Rect::from_center_size(p, vec2(side, side)),
                    0.0,
                    Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], alpha),
                );
            }

            painter.text(
                pos2(card.center().x, card.top() + 108.0),
                Align2::CENTER_CENTER,
                "ЗАГРУЗКА ЭПОХИ",
                FontId::new(11.5 * k, self.bold_fam.clone()),
                accent_col,
            );
            painter.text(
                pos2(card.center().x, card.top() + 155.0),
                Align2::CENTER_CENTER,
                scenario.label(),
                FontId::new(52.0 * k, self.bold_fam.clone()),
                accent_col,
            );
            painter.text(
                pos2(card.center().x, card.top() + 197.0),
                Align2::CENTER_CENTER,
                scenario.title(),
                FontId::new(19.0 * k, self.bold_fam.clone()),
                TEXT,
            );
            let phases = [
                "Собираем границы и государства…",
                "Расставляем армии и фронты…",
                "Рисуем карту Европы…",
            ];
            let phase = phases[(elapsed * 1.25) as usize % phases.len()];
            painter.text(
                pos2(card.center().x, card.top() + 229.0),
                Align2::CENTER_CENTER,
                phase,
                FontId::proportional(12.5),
                TEXT_DIM,
            );

            // Chunky segmented indeterminate progress bar.
            let track = Rect::from_center_size(
                pos2(card.center().x, card.bottom() - 78.0),
                vec2(card.width() - 96.0, 12.0),
            );
            painter.rect_filled(track, 0.0, Color32::from_rgba_unmultiplied(5, 10, 19, 255));
            painter.rect_stroke(
                track,
                0.0,
                Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(62, 88, 120, 140)),
                StrokeKind::Inside,
            );
            let cells = 20usize;
            let gap = 3.0;
            let inner = track.shrink(3.0);
            let cell_w = ((inner.width() - gap * (cells - 1) as f32) / cells as f32).max(1.0);
            let head = ((elapsed * 11.0) as usize) % (cells + 5);
            for i in 0..cells {
                let x = inner.left() + i as f32 * (cell_w + gap);
                let cell = Rect::from_min_size(pos2(x, inner.top()), vec2(cell_w, inner.height()));
                let lit = head >= i && head - i < 5;
                let col = if lit {
                    Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 255)
                } else {
                    Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 45)
                };
                painter.rect_filled(cell, 0.0, col);
            }

            let back_rect = Rect::from_center_size(
                pos2(card.center().x, card.bottom() - 34.0),
                vec2(170.0, 32.0),
            );
            let back_resp = ui.interact(
                back_rect,
                ui.id().with("cancel_scenario_load"),
                Sense::click(),
            );
            if back_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            painter.rect_filled(
                back_rect.translate(vec2(3.0, 3.0)),
                0.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 110),
            );
            painter.rect_filled(
                back_rect,
                0.0,
                if back_resp.hovered() {
                    Color32::from_rgba_unmultiplied(30, 52, 82, 235)
                } else {
                    Color32::from_rgba_unmultiplied(14, 26, 44, 235)
                },
            );
            painter.rect_stroke(
                back_rect,
                0.0,
                Stroke::new(1.5_f32, if back_resp.hovered() { ACCENT2 } else { BORDER }),
                StrokeKind::Inside,
            );
            painter.text(
                back_rect.center(),
                Align2::CENTER_CENTER,
                "< ОТМЕНА",
                FontId::new(11.5 * k, self.bold_fam.clone()),
                if back_resp.hovered() { TEXT } else { TEXT_DIM },
            );
            if back_resp.clicked() {
                cancel = true;
            }
        });
        if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.loading = None;
            self.screen = Screen::EraSelect;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_backdrop_uv_preserves_aspect_ratio_and_stays_in_bounds() {
        for map_aspect in [1.44305_f32, 1.0, 2.4] {
            for (w, h) in [
                (1920.0, 1080.0),
                (3440.0, 1440.0), // ultrawide
                (1440.0, 880.0),  // default window
                (1020.0, 640.0),  // minimum window
                (800.0, 1200.0),  // tall portrait window
                (1000.0, 1000.0),
            ] {
                let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
                for time in [0.0_f32, 4.2, 19.5, 61.0, 240.0] {
                    let uv = menu_backdrop_uv(map_aspect, rect, time);
                    assert!(
                        uv.min.x >= -1e-5
                            && uv.min.y >= -1e-5
                            && uv.max.x <= 1.0 + 1e-5
                            && uv.max.y <= 1.0 + 1e-5,
                        "uv slice must stay inside texture: {uv:?}"
                    );
                    let src_aspect = (uv.width() / uv.height()) * map_aspect;
                    let dst_aspect = w / h;
                    let rel_err = (src_aspect - dst_aspect).abs() / dst_aspect;
                    assert!(
                        rel_err < 1e-4,
                        "stretched map at {w}x{h} (map_aspect={map_aspect}, t={time}): \
                         src_aspect={src_aspect}, dst_aspect={dst_aspect}"
                    );
                }
            }
        }
    }

    fn run_era_frame(
        ctx: &egui::Context,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Scenario>) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), size)),
            events,
            ..Default::default()
        };
        let mut chosen = None;
        let out = ctx.run(raw, |ctx| {
            let frame = egui::Frame::new()
                .fill(PANEL_BG)
                .inner_margin(egui::Margin::same(0));
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                let rect = ui.max_rect();
                chosen = show_era_cards(ui, rect, &FontFamily::Proportional);
            });
        });
        (out, chosen)
    }

    fn rendered_card_rects(out: &egui::FullOutput) -> Vec<Rect> {
        let mut rects: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.fill == Color32::from_rgb(12, 23, 39)
                        && (290.0..=340.0).contains(&r.rect.height()) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| {
            if (a.top() - b.top()).abs() > 5.0 {
                a.top().partial_cmp(&b.top()).unwrap()
            } else {
                a.left().partial_cmp(&b.left()).unwrap()
            }
        });
        rects
    }

    #[test]
    fn era_select_cards_are_centered_in_every_row() {
        for (w, h) in [
            (2560.0, 1440.0),
            (1920.0, 1080.0),
            (1440.0, 880.0),
            (1100.0, 800.0), // 3 columns -> short last row of 2 cards
            (1020.0, 640.0), // minimum window size -> scrolling + short last row
            (740.0, 700.0),  // 2 columns
        ] {
            let ctx = egui::Context::default();
            let size = vec2(w, h);
            let mut out = None;
            for _ in 0..4 {
                out = Some(run_era_frame(&ctx, size, Vec::new()).0);
            }
            let rects = rendered_card_rects(&out.unwrap());
            assert_eq!(
                rects.len(),
                Scenario::ALL.len(),
                "expected all era cards at {w}x{h}, got {rects:?}"
            );

            let columns = if w >= 1180.0 {
                4
            } else if w >= 760.0 {
                3
            } else {
                2
            };
            let mut index = 0;
            while index < rects.len() {
                let row_end = (index + columns).min(rects.len());
                let row = &rects[index..row_end];
                let first = row.first().unwrap();
                let last = row.last().unwrap();
                let row_mid = (first.left() + last.right()) * 0.5;
                // Up to half a scrollbar width (~6-8px) off the window center when
                // the vertical scrollbar is visible, otherwise dead center.
                let offset = (row_mid - w * 0.5).abs();
                assert!(
                    offset < 12.0,
                    "row {index}..{row_end} off-center at {w}x{h}: row_mid={row_mid} (offset {offset}px), row={row:?}"
                );
                for pair in row.windows(2) {
                    let gap_x = pair[1].left() - pair[0].right();
                    assert!(
                        (gap_x - 16.0).abs() < 1.5,
                        "unexpected horizontal gap {gap_x} at {w}x{h}: {pair:?}"
                    );
                    assert!(
                        (pair[0].top() - pair[1].top()).abs() < 0.5,
                        "cards in one row are misaligned vertically: {row:?}"
                    );
                }
                index = row_end;
            }
        }
    }

    #[test]
    fn clicking_centered_card_selects_only_that_scenario() {
        for (w, h) in [(1920.0, 1080.0), (1100.0, 800.0)] {
            let ctx = egui::Context::default();
            let size = vec2(w, h);
            for _ in 0..4 {
                run_era_frame(&ctx, size, Vec::new());
            }
            // Click a few cards across different rows; move the pointer out of
            // the cards before measuring so hover highlighting doesn't change fills.
            for target in [0usize, 3, 4] {
                run_era_frame(&ctx, size, vec![egui::Event::PointerGone]);
                let out = run_era_frame(&ctx, size, vec![egui::Event::PointerGone]).0;
                let rects = rendered_card_rects(&out);
                assert_eq!(rects.len(), Scenario::ALL.len());
                let pos = rects[target].center();
                run_era_frame(
                    &ctx,
                    size,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                let (_, chosen) = run_era_frame(
                    &ctx,
                    size,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
                assert_eq!(
                    chosen,
                    Some(Scenario::ALL[target]),
                    "click at {pos:?} in {w}x{h} selected {chosen:?}, expected {:?}",
                    Scenario::ALL[target]
                );
                // Let hover/tooltip state settle before next click.
                run_era_frame(&ctx, size, Vec::new());
            }
        }
    }
}
