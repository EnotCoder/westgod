//! Main menu, era selection and toolbar/tool definitions.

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
    NewCountry,
    War,
    Peace,
}

impl Tool {
    pub(super) fn label(self) -> &'static str {
        match self {
            Tool::Cursor => "Курсор",
            Tool::Assign => "Земли",
            Tool::NewCountry => "Новая страна",
            Tool::War => "Война",
            Tool::Peace => "Мир",
        }
    }
    pub(super) fn tip(self) -> &'static str {
        match self {
            Tool::Cursor => "Выбирать области и государства на карте",
            Tool::Assign => "Присваивать области выбранной стране (клик или перетаскивание)",
            Tool::NewCountry => "Создать новое государство из выбранной области",
            Tool::War => "Объявить войну: кликните по области первой страны, затем второй",
            Tool::Peace => "Заключить мир: кликните по области первой страны, затем второй",
        }
    }
}

/// Top-level screens before the map becomes interactive.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    MainMenu,
    EraSelect,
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
    let (fill, stroke_col, text_col) = if primary {
        (
            ACCENT,
            Color32::from_rgb(255, 232, 170),
            Color32::from_rgb(18, 22, 30),
        )
    } else {
        (Color32::from_rgb(18, 31, 50), BORDER, TEXT)
    };
    let btn = egui::Button::new(
        RichText::new(text)
            .size(if primary { 17.0 } else { 14.5 })
            .color(text_col)
            .family(bold_fam.clone()),
    )
    .fill(fill)
    .stroke(Stroke::new(1.3_f32, stroke_col))
    .corner_radius(10.0)
    .min_size(vec2(width, height));
    ui.add(btn).on_hover_cursor(CursorIcon::PointingHand)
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
        rect.translate(vec2(0.0, 7.0)),
        16.0,
        Color32::from_rgba_unmultiplied(0, 0, 0, 100),
    );
    p.rect_filled(
        rect,
        16.0,
        if hovered {
            Color32::from_rgb(19, 35, 57)
        } else {
            Color32::from_rgb(12, 23, 39)
        },
    );
    p.rect_stroke(
        rect,
        16.0,
        Stroke::new(
            if hovered { 2.0_f32 } else { 1.2_f32 },
            if hovered { accent_col } else { BORDER },
        ),
        StrokeKind::Inside,
    );

    let pad = 22.0;
    let left = rect.left() + pad;
    let right = rect.right() - pad;

    // Small era badge in the top-right corner.
    let badge_galley = p.layout_no_wrap(
        scenario.badge().to_string(),
        FontId::new(10.5, bold_fam.clone()),
        accent_col,
    );
    let badge_w = badge_galley.size().x + 18.0;
    let badge_h = badge_galley.size().y + 8.0;
    let badge_rect = Rect::from_min_size(
        pos2(right - badge_w, rect.top() + pad + 4.0),
        vec2(badge_w, badge_h),
    );
    p.rect_filled(
        badge_rect,
        10.0,
        Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 28),
    );
    p.rect_stroke(
        badge_rect,
        10.0,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent[0], accent[1], accent[2], 160),
        ),
        StrokeKind::Inside,
    );
    p.galley(badge_rect.min + vec2(9.0, 4.0), badge_galley, accent_col);

    let year_galley = p.layout_no_wrap(
        scenario.label().to_string(),
        FontId::new(46.0, bold_fam.clone()),
        accent_col,
    );
    let mut y = rect.top() + pad;
    let year_h = year_galley.size().y;
    p.galley(pos2(left, y), year_galley, accent_col);
    y += year_h + 2.0;

    let title_galley = p.layout_no_wrap(
        scenario.title().to_string(),
        FontId::new(20.0, bold_fam.clone()),
        TEXT,
    );
    let title_h = title_galley.size().y;
    p.galley(pos2(left, y), title_galley, TEXT);
    y += title_h + 2.0;

    let date_galley = p.layout_no_wrap(
        scenario.date_label().to_string(),
        FontId::proportional(12.5),
        TEXT_DIM,
    );
    let date_h = date_galley.size().y;
    p.galley(pos2(left, y), date_galley, TEXT_DIM);
    y += date_h + 12.0;

    p.line_segment(
        [pos2(left, y), pos2(right, y)],
        Stroke::new(1.0_f32, BORDER),
    );
    y += 13.0;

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
    p.rect_filled(btn_rect, 9.0, btn_fill);
    p.rect_stroke(
        btn_rect,
        9.0,
        Stroke::new(
            1.1_f32,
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
        "Начать игру  >",
        FontId::new(14.5, bold_fam.clone()),
        btn_text,
    );

    let clicked = resp.clicked();
    resp.on_hover_text(format!("Начать игру: {}", scenario.title()));
    clicked
}

impl App {
    /// Paint the current map as a dark, full-window backdrop for the menus.
    fn paint_menu_backdrop(&self, painter: &egui::Painter, rect: Rect, overlay_alpha: u8) {
        painter.rect_filled(rect, 0.0, Color32::from_rgb(5, 10, 19));
        if let Some(tex) = &self.tex {
            let map_aspect = self.game.data.aspect;
            let rect_aspect = (rect.width() / rect.height().max(1.0)).max(0.1);
            let uv = if rect_aspect > map_aspect {
                let visible = map_aspect / rect_aspect;
                Rect::from_min_max(
                    pos2((1.0 - visible) * 0.5, 0.0),
                    pos2((1.0 + visible) * 0.5, 1.0),
                )
            } else {
                let visible = rect_aspect / map_aspect;
                Rect::from_min_max(
                    pos2(0.0, (1.0 - visible) * 0.5),
                    pos2(1.0, (1.0 + visible) * 0.5),
                )
            };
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
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 180);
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
        let frame = egui::Frame::new()
            .fill(PANEL_BG)
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let rect = ui.max_rect();
            let painter = ui.painter_at(rect);
            self.paint_menu_backdrop(&painter, rect, 205);
            let k = (rect.width() / 1440.0).clamp(0.72, 1.18);
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.075).max(18.0));
                ui.label(self.rich_bold("ВЫБЕРИТЕ ЭПОХУ", 40.0 * k, TEXT));
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Каждая эпоха — своя карта Европы, страны, границы и войны")
                        .size(14.0 * k)
                        .color(TEXT_DIM),
                );
                ui.add_space(22.0 * k);
            });

            let gap = 26.0;
            let side = 34.0;
            let card_w = ((rect.width() - 2.0 * side - gap) * 0.5).clamp(300.0, 430.0);
            let card_h = (rect.height() * 0.50).clamp(300.0, 390.0);
            let total_w = card_w * 2.0 + gap;
            let left = ((rect.width() - total_w) * 0.5).max(12.0);
            ui.horizontal(|ui| {
                ui.add_space(left);
                for (i, sc) in Scenario::ALL.into_iter().enumerate() {
                    if i > 0 {
                        ui.add_space(gap);
                    }
                    if era_card(ui, sc, card_w, card_h, &self.bold_fam) {
                        chosen = Some(sc);
                    }
                }
            });
            ui.add_space(18.0);
            ui.vertical_centered(|ui| {
                let resp = menu_button(ui, "< НАЗАД", 190.0 * k, 44.0, false, &self.bold_fam);
                if resp.clicked() {
                    back = true;
                }
            });
        });
        if let Some(scenario) = chosen {
            self.start_new_game(scenario);
        } else if back || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.screen = Screen::MainMenu;
        }
    }
}
