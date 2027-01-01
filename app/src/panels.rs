//! Side panels, top bar, context views and the event chronicle.

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Key, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, pos2, vec2,
};

use super::{
    ACCENT, ACCENT2, App, BORDER, GREEN, RED, ROW_BG, TEXT, TEXT_DIM, Tool, ideology_color,
};
use engine::data::{NEW_COLORS, parse_hex};
use game::{EventKind, Ideology, REGION_MIL_MAX};

use super::menu::ArmyBrushScope;

impl App {
    // ---------------------------------------------------------------------
    // Top bar
    // ---------------------------------------------------------------------
    pub(super) fn show_top(&mut self, ui: &mut egui::Ui) {
        let avail_h = ui.available_height();
        // Fill the panel's (possibly user-stretched) height so TopBottomPanel
        // remembers the dragged height instead of snapping back to content size.
        ui.set_min_height(avail_h);
        let avail_w = ui.available_width();
        let single_row =
            self.tool != Tool::Army && avail_w >= if self.paused { 1020.0 } else { 950.0 };
        if single_row {
            let pad_top = ((avail_h - 38.0) * 0.5).max(0.0);
            ui.add_space(pad_top);
            ui.horizontal(|ui| {
                self.top_tool_buttons(ui);
                let rem_w = ui.available_width();
                let ctrl_w = rem_w.min(if self.paused { 520.0 } else { 455.0 });
                ui.allocate_ui_with_layout(
                    vec2(rem_w, ui.available_height()),
                    Layout::right_to_left(Align::Center),
                    |ui| {
                        ui.allocate_ui_with_layout(
                            vec2(ctrl_w, ui.available_height()),
                            Layout::left_to_right(Align::Center),
                            |ui| self.top_controls(ui),
                        );
                    },
                );
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                self.top_tool_buttons(ui);
            });
            ui.horizontal_wrapped(|ui| {
                self.top_controls(ui);
            });
        }
    }

    fn top_tool_buttons(&mut self, ui: &mut egui::Ui) {
        let title = ui
            .add(
                egui::Label::new(
                    RichText::new("West God")
                        .size(18.0)
                        .color(ACCENT)
                        .family(self.bold_fam.clone()),
                )
                .sense(Sense::click()),
            )
            .on_hover_text("Вернуться в главное меню (M / Esc)");
        if title.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            ui.painter().line_segment(
                [
                    pos2(title.rect.left(), title.rect.bottom()),
                    pos2(title.rect.right(), title.rect.bottom()),
                ],
                Stroke::new(2.0_f32, ACCENT),
            );
        }
        if title.clicked() {
            self.open_main_menu();
        }
        ui.add_space(4.0);
        ui.separator();
        for tool in [
            Tool::Cursor,
            Tool::Assign,
            Tool::Army,
            Tool::NewCountry,
            Tool::War,
            Tool::Peace,
        ] {
            let active = self.tool == tool;
            let text_color = if active {
                Color32::from_rgb(18, 22, 30)
            } else {
                TEXT
            };
            let btn = egui::Button::new(
                RichText::new(tool.label())
                    .size(13.5)
                    .color(text_color)
                    .family(self.bold_fam.clone()),
            )
            .fill(if active {
                ACCENT
            } else {
                Color32::from_rgb(22, 36, 56)
            })
            .stroke(Stroke::new(1.5_f32, if active { ACCENT } else { BORDER }))
            .corner_radius(0.0);
            let resp = ui.add(btn).on_hover_text(tool.tip());
            if resp.clicked() {
                self.set_tool(tool);
            }
        }

        if self.tool == Tool::Army {
            ui.separator();
            ui.label(RichText::new("Кисть:").size(12.0).color(TEXT_DIM));
            for (ruin, label, active_col, tip) in [
                (
                    false,
                    "Улучшать",
                    Color32::from_rgb(38, 92, 62),
                    "Каждый мазок повышает уровень выбранных параметров (Shift временно разоряет)",
                ),
                (
                    true,
                    "Разорять",
                    Color32::from_rgb(110, 40, 40),
                    "Каждый мазок снижает уровень выбранных параметров (Shift временно улучшает)",
                ),
            ] {
                let active = self.army_brush_ruin == ruin;
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(12.0)
                        .color(if active { TEXT } else { TEXT_DIM }),
                )
                .fill(if active { active_col } else { ROW_BG })
                .stroke(Stroke::new(1.5_f32, if active { TEXT_DIM } else { BORDER }))
                .corner_radius(0.0);
                if ui.add(btn).on_hover_text(tip).clicked() {
                    self.army_brush_ruin = ruin;
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Что:").size(12.0).color(TEXT_DIM));
            for scope in [
                ArmyBrushScope::Both,
                ArmyBrushScope::Fort,
                ArmyBrushScope::Recruit,
            ] {
                let active = self.army_brush_scope == scope;
                let btn = egui::Button::new(
                    RichText::new(scope.label())
                        .size(12.0)
                        .color(if active { Color32::from_rgb(18, 22, 30) } else { TEXT }),
                )
                .fill(if active { ACCENT } else { ROW_BG })
                .stroke(Stroke::new(1.5_f32, if active { ACCENT } else { BORDER }))
                .corner_radius(0.0);
                if ui
                    .add(btn)
                    .on_hover_text("Какие параметры области меняет кисть")
                    .clicked()
                {
                    self.army_brush_scope = scope;
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Шаг:").size(12.0).color(TEXT_DIM));
            for step in [1.0_f32, 2.0, 5.0] {
                let active = (self.army_brush_step - step).abs() < 0.01;
                let btn = egui::Button::new(
                    RichText::new(format!("{}", step as i32))
                        .size(12.0)
                        .color(if active { Color32::from_rgb(18, 22, 30) } else { TEXT }),
                )
                .fill(if active { ACCENT } else { ROW_BG })
                .stroke(Stroke::new(1.5_f32, if active { ACCENT } else { BORDER }))
                .corner_radius(0.0)
                .min_size(vec2(24.0, 0.0));
                if ui.add(btn).clicked() {
                    self.army_brush_step = step;
                }
            }
        }
    }

    fn top_controls(&mut self, ui: &mut egui::Ui) {
        let pause_label = if self.paused { "> Пуск" } else { "Пауза" };
        let pause_btn = egui::Button::new(
            RichText::new(pause_label)
                .size(if self.paused { 14.0 } else { 13.0 })
                .color(if self.paused {
                    Color32::from_rgb(22, 24, 28)
                } else {
                    TEXT
                })
                .family(self.bold_fam.clone()),
        )
        .fill(if self.paused {
            ACCENT
        } else {
            Color32::from_rgb(22, 36, 56)
        })
        .stroke(Stroke::new(
            2.0_f32,
            if self.paused {
                Color32::from_rgb(255, 232, 170)
            } else {
                BORDER
            },
        ))
        .corner_radius(0.0)
        .min_size(vec2(72.0, 0.0));
        if ui
            .add(pause_btn)
            .on_hover_text("Пробел — пуск / пауза")
            .clicked()
        {
            self.paused = !self.paused;
        }
        if self.paused {
            egui::Frame::new()
                .fill(Color32::from_rgb(58, 44, 17))
                .stroke(Stroke::new(1.5_f32, ACCENT))
                .corner_radius(0.0)
                .inner_margin(egui::Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.label(self.rich_bold("ПАУЗА", 12.0, ACCENT));
                });
        }
        ui.separator();
        for (idx, label) in [(0usize, "1×"), (1, "2×"), (2, "4×"), (3, "8×")] {
            let active = self.speed_idx == idx && !self.paused;
            let col = if active {
                Color32::from_rgb(16, 24, 34)
            } else if self.paused {
                Color32::from_rgb(104, 122, 144)
            } else {
                TEXT
            };
            let btn = egui::Button::new(RichText::new(label).size(12.5).color(col))
                .fill(if active {
                    ACCENT2
                } else {
                    Color32::from_rgb(22, 36, 56)
                })
                .stroke(Stroke::new(1.5_f32, if active { ACCENT2 } else { BORDER }))
                .corner_radius(0.0)
                .min_size(vec2(36.0, 0.0));
            if ui.add(btn).clicked() {
                self.speed_idx = idx;
                self.paused = false;
            }
        }
        ui.separator();
        ui.label(
            RichText::new(self.game.date_string())
                .size(13.0)
                .color(if self.paused { ACCENT } else { TEXT_DIM }),
        )
        .on_hover_text(format!("День {}", self.game.day));
    }

    // ---------------------------------------------------------------------
    // Left panel: countries list
    // ---------------------------------------------------------------------
    pub(super) fn show_left(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(self.rich_bold("ГОСУДАРСТВА", 12.5, ACCENT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let alive = self.game.countries.iter().filter(|c| c.alive).count();
                ui.label(
                    RichText::new(format!("{} / {}", alive, self.game.countries.len()))
                        .size(11.5)
                        .color(TEXT_DIM),
                );
            });
        });
        ui.add_space(2.0);
        let compact = ui.available_width() < 210.0;
        ui.horizontal(|ui| {
            let ai_label = if compact {
                "ИИ-войны"
            } else {
                "ИИ: редкие войны"
            };
            ui.checkbox(
                &mut self.game.ai_wars,
                RichText::new(ai_label).size(11.5).color(TEXT_DIM),
            )
            .on_hover_text("Соседние страны изредка начинают войны, которые идут по границам");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Сброс").size(11.0).color(TEXT_DIM))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::new(1.5_f32, BORDER))
                            .corner_radius(0.0),
                    )
                    .on_hover_text("Сбросить карту к исходному состоянию")
                    .clicked()
                {
                    self.game.reset();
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
                    self.rendered_version = 0;
                    self.rendered_front_key = 0;
                    self.rename_for = None;
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(2.0);

        let bold = self.bold_fam.clone();
        let game = &self.game;
        let selected_country = self.selected_country;
        let paint_target = self.paint_target;
        let assign_tool = self.tool == Tool::Assign;

        let mut clicked_country: Option<usize> = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let w = ui.available_width();
                let mut ids: Vec<usize> = (0..game.countries.len()).collect();
                ids.sort_by(|&a, &b| {
                    let ca = &game.countries[a];
                    let cb = &game.countries[b];
                    cb.alive
                        .cmp(&ca.alive)
                        .then_with(|| cb.alive.cmp(&ca.alive))
                        .then_with(|| game.country_area(b).total_cmp(&game.country_area(a)))
                        .then_with(|| ca.name.cmp(&cb.name))
                });
                for cid in ids {
                    let c = &game.countries[cid];
                    let area_share = game.country_area_share(cid);
                    let army = c.army.round() as i64;
                    let alive = c.alive;
                    let at_war = alive && game.wars.keys().any(|&(a, b)| a == cid || b == cid);
                    let col = if alive {
                        Color32::from_rgb(c.color[0], c.color[1], c.color[2])
                    } else {
                        Color32::from_rgb(70, 80, 94)
                    };
                    let name = c.name.clone();
                    let sub = if alive {
                        format!(
                            "{} · {:.1}% земли · {}",
                            c.ideology.short_label(),
                            area_share,
                            army
                        )
                    } else {
                        "уничтожено".to_string()
                    };
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, 41.0), Sense::click());
                    let p = ui.painter_at(rect);
                    let selected = selected_country == Some(cid);
                    let is_target = assign_tool && paint_target == Some(cid);
                    let hovered = resp.hovered();
                    if selected || hovered || is_target {
                        let bg = if selected {
                            Color32::from_rgb(31, 53, 82)
                        } else if is_target {
                            Color32::from_rgb(40, 46, 42)
                        } else {
                            Color32::from_rgb(22, 37, 58)
                        };
                        p.rect_filled(rect.shrink2(vec2(0.0, 1.0)), 0.0, bg);
                    }
                    if is_target {
                        p.rect_stroke(
                            rect.shrink2(vec2(0.0, 1.0)),
                            0.0,
                            Stroke::new(2.0_f32, ACCENT),
                            StrokeKind::Inside,
                        );
                    }
                    if selected {
                        p.rect_filled(
                            Rect::from_min_size(
                                rect.min + vec2(0.0, 1.0),
                                vec2(3.0, rect.height() - 2.0),
                            ),
                            0.0,
                            ACCENT,
                        );
                    }
                    let swatch = Rect::from_min_size(rect.min + vec2(8.0, 10.0), vec2(4.0, 20.0));
                    p.rect_filled(swatch, 0.0, col);
                    p.rect_stroke(
                        swatch,
                        0.0,
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 45)),
                        StrokeKind::Inside,
                    );
                    let flag_rect = Rect::from_min_size(rect.min + vec2(16.0, 10.0), vec2(20.0, 20.0));
                    super::draw_flag_icon(&p, flag_rect, &c.code, col);
                    let text_x = 42.0;
                    p.text(
                        rect.min + vec2(text_x, 3.0),
                        Align2::LEFT_TOP,
                        &name,
                        FontId::new(13.5, bold.clone()),
                        if alive { TEXT } else { TEXT_DIM },
                    );
                    p.text(
                        rect.min + vec2(text_x, 22.0),
                        Align2::LEFT_TOP,
                        &sub,
                        FontId::proportional(11.0),
                        TEXT_DIM,
                    );
                    if at_war {
                        let led = pos2(rect.right() - 13.0, rect.center().y);
                        p.rect_filled(
                            Rect::from_center_size(led, vec2(10.0, 10.0)),
                            0.0,
                            Color32::from_rgb(35, 14, 18),
                        );
                        p.rect_filled(Rect::from_center_size(led, vec2(6.0, 6.0)), 0.0, RED);
                    }
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let resp = resp.on_hover_text(format!(
                        "{name}\n{sub}\nКлик — выбрать · потяните правый край панели, чтобы расширить её"
                    ));
                    if resp.clicked() {
                        clicked_country = Some(cid);
                    }
                    // text is clipped to rect because painter_at clips to rect
                    ui.add_space(1.0);
                }
            });

        if let Some(cid) = clicked_country {
            self.selected_country = Some(cid);
            self.selected_region = None;
            self.paint_target = Some(cid);
            self.rename_for = None;
        }
    }

    // ---------------------------------------------------------------------
    // Right panel: context
    // ---------------------------------------------------------------------
    pub(super) fn show_right(&mut self, ui: &mut egui::Ui) {
        if self.rename_for != self.selected_country {
            self.rename_for = self.selected_country;
            self.rename_buf = self
                .selected_country
                .and_then(|cid| self.game.countries.get(cid))
                .map(|c| c.name.clone())
                .unwrap_or_default();
        }
        let selected_region = self.selected_region;
        let selected_country = self.selected_country;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(rid) = selected_region {
                    self.region_panel(ui, rid);
                } else if let Some(cid) = selected_country {
                    if cid < self.game.countries.len() {
                        self.country_panel(ui, cid);
                    } else {
                        self.overview_panel(ui);
                    }
                } else {
                    self.overview_panel(ui);
                }
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(4.0);
                self.chronicle(ui);
            });
    }

    fn section_title(&self, ui: &mut egui::Ui, text: &str) {
        ui.add_space(4.0);
        ui.label(self.rich_bold(text, 11.5, TEXT_DIM));
        ui.add_space(1.0);
    }

    fn region_panel(&mut self, ui: &mut egui::Ui, rid: usize) {
        let region = self.game.data.regions[rid].clone();
        let owner = self.game.owner[rid];
        ui.label(self.rich_bold("ОБЛАСТЬ", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.label(self.rich_bold(region.name.clone(), 20.0, TEXT));
        ui.add_space(4.0);

        if let Some(cid) = owner {
            let (name, code, color) = {
                let c = &self.game.countries[cid];
                (
                    c.name.clone(),
                    c.code.clone(),
                    Color32::from_rgb(c.color[0], c.color[1], c.color[2]),
                )
            };
            let owner_ideology = self.game.countries[cid].ideology;
            ui.horizontal(|ui| {
                let (flag_rect, _) = ui.allocate_exact_size(vec2(22.0, 16.0), Sense::hover());
                super::draw_flag_icon(ui.painter(), flag_rect, &code, color);
                ui.label(RichText::new("■").size(15.0).color(color));
                ui.label(RichText::new(name).size(14.0).color(TEXT));
                ui.label(
                    RichText::new(format!("· {}", owner_ideology.short_label()))
                        .size(12.0)
                        .color(ideology_color(owner_ideology)),
                );
            });
            let is_cap = self.game.countries[cid].capital == Some(rid);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Ценность области: {}", region.value))
                        .size(12.0)
                        .color(TEXT_DIM),
                );
                if is_cap {
                    ui.label(RichText::new("· столица").size(12.0).color(ACCENT));
                }
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Соседних областей: {}",
                        self.game.data.adj[rid].len()
                    ))
                    .size(12.0)
                    .color(TEXT_DIM),
                );
            });
            ui.add_space(4.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("Открыть государство").size(12.5))
                        .fill(ROW_BG)
                        .stroke(Stroke::new(1.5_f32, BORDER))
                        .corner_radius(0.0),
                )
                .clicked()
            {
                self.selected_region = None;
                self.selected_country = Some(cid);
                self.rename_for = None;
            }
        } else {
            ui.label(RichText::new("Неизвестные земли").size(14.0).color(TEXT));
            ui.label(
                RichText::new(
                    "Эти земли в этой эпохе ещё неизвестны. Захватываются соседями и через режим «Земли» без сопротивления и без потерь армии.",
                )
                .size(12.0)
                .color(TEXT_DIM),
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Захват: 0").size(12.0).color(TEXT_DIM));
                ui.label(RichText::new("· Оборона: 0").size(12.0).color(TEXT_DIM));
            });
        }

        ui.add_space(8.0);
        ui.separator();
        self.region_mil_editor(ui, rid, owner);

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "БОГ-РЕЖИМ");

        if ui
            .add_sized(
                [ui.available_width(), 30.0],
                egui::Button::new(RichText::new("Сделать независимой").size(13.0).color(TEXT))
                    .fill(Color32::from_rgb(30, 50, 78))
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(60, 96, 140)))
                    .corner_radius(0.0),
            )
            .on_hover_text("Провозгласить новое государство из этой области")
            .clicked()
        {
            if let Some(cid) = self.game.new_country_from_region(rid) {
                self.selected_region = None;
                self.selected_country = Some(cid);
                self.paint_target = Some(cid);
                self.rename_for = None;
                self.tool = Tool::Cursor;
            }
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Отдать государству:")
                .size(12.0)
                .color(TEXT_DIM),
        );
        ui.add_space(2.0);
        let mut ids: Vec<usize> = (0..self.game.countries.len())
            .filter(|&c| Some(c) != owner)
            .collect();
        ids.sort_by(|&a, &b| {
            let ca = &self.game.countries[a];
            let cb = &self.game.countries[b];
            cb.alive.cmp(&ca.alive).then_with(|| ca.name.cmp(&cb.name))
        });
        let selected_text = "Выбрать страну…";
        let mut choice: Option<usize> = None;
        egui::ComboBox::from_id_salt("region_assign_combo")
            .selected_text(RichText::new(selected_text).size(13.0))
            .width(ui.available_width())
            .height(280.0)
            .show_ui(ui, |ui| {
                for cid in ids {
                    let c = &self.game.countries[cid];
                    let col = if c.alive {
                        Color32::from_rgb(c.color[0], c.color[1], c.color[2])
                    } else {
                        Color32::from_rgb(90, 98, 110)
                    };
                    let label = if c.alive {
                        c.name.clone()
                    } else {
                        format!("{} (возродить)", c.name)
                    };
                    let text = RichText::new(format!("■ {}", label)).size(12.5).color(col);
                    if ui.selectable_label(false, text).clicked() {
                        choice = Some(cid);
                    }
                }
            });
        if let Some(t) = choice {
            if self.game.assign_region(rid, t) {
                self.selected_country = Some(t);
                self.rename_for = None;
            }
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new("Совет: в режиме «Земли» можно закрашивать области подряд, просто ведя мышью по карте.")
                .size(11.0)
                .color(TEXT_DIM),
        );
    }

    /// Segmented 0..10 level bar with −/+ buttons. Returns a new value if edited.
    fn mil_param_row(
        &mut self,
        ui: &mut egui::Ui,
        title: &str,
        value: f32,
        bar_color: Color32,
        tip: &str,
    ) -> Option<f32> {
        let mut result = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).size(12.5).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let shift = ui.input(|i| i.modifiers.shift);
                let step = if shift { 5.0_f32 } else { 1.0_f32 };
                let btn_style = |label: &str| {
                    egui::Button::new(RichText::new(label).size(13.0).color(TEXT))
                        .fill(ROW_BG)
                        .stroke(Stroke::new(1.5_f32, BORDER))
                        .corner_radius(0.0)
                        .min_size(vec2(26.0, 21.0))
                };
                if ui
                    .add(btn_style("+"))
                    .on_hover_text(format!("Повысить (+{}) · Shift — +5", step as i32))
                    .clicked()
                {
                    result = Some((value + step).min(REGION_MIL_MAX));
                }
                ui.label(
                    RichText::new(format!("{:.1}", value))
                        .size(12.5)
                        .color(bar_color),
                );
                if ui
                    .add(btn_style("−"))
                    .on_hover_text(format!("Понизить (−{}) · Shift — −5", step as i32))
                    .clicked()
                {
                    result = Some((value - step).max(0.0));
                }
            });
        });
        let width = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 9.0), Sense::hover());
        resp.on_hover_text(tip);
        let p = ui.painter();
        p.rect_filled(rect, 0.0, Color32::from_rgb(10, 17, 28));
        let gap = 2.0;
        let cell_w = ((rect.width() - gap * 9.0) / 10.0).max(2.0);
        for i in 0..10 {
            let x0 = rect.left() + i as f32 * (cell_w + gap);
            let cell = Rect::from_min_size(pos2(x0, rect.top() + 1.0), vec2(cell_w, rect.height() - 2.0));
            let on = value >= i as f32 + 0.5;
            p.rect_filled(
                cell,
                0.0,
                if on {
                    bar_color
                } else {
                    Color32::from_rgb(28, 42, 62)
                },
            );
        }
        ui.add_space(3.0);
        result
    }

    fn region_mil_editor(&mut self, ui: &mut egui::Ui, rid: usize, owner: Option<usize>) {
        self.section_title(ui, "АРМИЯ ОБЛАСТИ");
        let mil = self.game.region_mil(rid);
        if let Some(v) = self.mil_param_row(
            ui,
            "Укрепления",
            mil.fort,
            Color32::from_rgb(240, 188, 92),
            "Местный гарнизон и укрепления: повышают оборону области, цену её захвата и число местных защитников в бою. Соседние свои области с сильными укреплениями делятся местными гарнизонами.",
        ) {
            self.game.set_region_mil(rid, v, mil.recruit);
        }
        if let Some(v) = self.mil_param_row(
            ui,
            "Военная база",
            mil.recruit,
            Color32::from_rgb(110, 220, 140),
            "Казармы, склады и военное производство: повышают дневной прирост и лимит армии владельца, пропускную способность фронта и число местных штурмовых отрядов из этой области.",
        ) {
            self.game.set_region_mil(rid, mil.fort, v);
        }

        ui.horizontal_wrapped(|ui| {
            let small_btn = |label: &str, col: Color32| {
                egui::Button::new(RichText::new(label).size(11.5).color(col))
                    .fill(ROW_BG)
                    .stroke(Stroke::new(1.5_f32, BORDER))
                    .corner_radius(0.0)
            };
            if ui
                .add(small_btn("Максимум", GREEN))
                .on_hover_text("Укрепления и база = 10")
                .clicked()
            {
                self.game.set_region_mil(rid, REGION_MIL_MAX, REGION_MIL_MAX);
            }
            if ui
                .add(small_btn("Разорить", RED))
                .on_hover_text("Укрепления и база = 0: область почти не даёт ни обороны, ни призыва")
                .clicked()
            {
                self.game.set_region_mil(rid, 0.0, 0.0);
            }
            if ui
                .add(small_btn("Сброс", TEXT))
                .on_hover_text("Вернуть начальные для этого сценария уровни")
                .clicked()
            {
                self.game.reset_region_mil(rid);
            }
        });

        ui.add_space(4.0);
        if let Some(cid) = owner {
            let def = self.game.region_defense(rid).round() as i64;
            let cost = self.game.capture_cost(rid, false).round() as i64;
            let naval_cost = self.game.capture_cost(rid, true).round() as i64;
            ui.label(
                RichText::new(format!("Оборона: {}  ·  Захват: {} (десант {})", def, cost, naval_cost))
                    .size(11.5)
                    .color(TEXT_DIM),
            );
            let mob = self.game.mobilization_mult(cid);
            ui.label(
                RichText::new(format!("Мобилизация страны: ×{:.2}", mob))
                    .size(11.5)
                    .color(TEXT_DIM),
            )
            .on_hover_text(
                "Множитель военных баз страны к дневному приросту и лимиту армии. Средний уровень баз ~2.0 даёт ×1.0, 0 — ×0.5, 10 — ×3.0.",
            );
            if self.game.region_supplied(rid) {
                ui.label(
                    RichText::new("Снабжение: есть путь до столицы (или снабжение по морю)")
                        .size(11.0)
                        .color(GREEN),
                );
            } else {
                ui.label(
                    RichText::new("Отрезана от столицы! Оборона ×0.7, захват ×0.8, призыв ×0.35")
                        .size(11.0)
                        .color(RED),
                );
            }
        } else {
            ui.label(
                RichText::new("Земля ничья: уровни сохранятся и начнут работать с первым владельцем.")
                    .size(11.0)
                    .color(TEXT_DIM),
            );
        }
        ui.label(
            RichText::new("Штурм рушит укрепления (−60%) и базу (−25%). Мирная передача сохраняет.")
                .size(10.5)
                .color(TEXT_DIM),
        );
        ui.add_space(4.0);
        if ui
            .add(
                egui::Button::new(RichText::new("Кисть «Армия» (6)").size(12.0).color(TEXT))
                    .fill(if self.tool == Tool::Army {
                        Color32::from_rgb(38, 92, 62)
                    } else {
                        Color32::from_rgb(30, 50, 78)
                    })
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(60, 96, 140)))
                    .corner_radius(0.0),
            )
            .on_hover_text("Красить укрепления и базы сразу по множеству областей на карте")
            .clicked()
        {
            self.set_tool(Tool::Army);
        }
    }

    fn country_panel(&mut self, ui: &mut egui::Ui, cid: usize) {
        let c = self.game.countries[cid].clone();
        let col = Color32::from_rgb(c.color[0], c.color[1], c.color[2]);
        let area_share = self.game.country_area_share(cid);
        let tv = self.game.total_value(cid);
        let max_army = self.game.max_army(cid);
        let wars: Vec<(usize, usize)> = self
            .game
            .wars
            .keys()
            .copied()
            .filter(|&(a, b)| a == cid || b == cid)
            .collect();

        ui.label(self.rich_bold("ГОСУДАРСТВО", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let (flag_rect, _) = ui.allocate_exact_size(vec2(28.0, 20.0), Sense::hover());
            super::draw_flag_icon(ui.painter(), flag_rect, &c.code, col);
            ui.add_space(2.0);
            ui.label(RichText::new("■").size(15.0).color(col));
            ui.label(self.rich_bold(c.name.clone(), 19.0, if c.alive { TEXT } else { TEXT_DIM }));
        });
        ui.add_space(4.0);

        if !c.alive {
            ui.label(
                RichText::new(
                    "Государство уничтожено. Дайте ему хотя бы одну область, чтобы возродить.",
                )
                .size(12.0)
                .color(TEXT_DIM),
            );
            ui.add_space(6.0);
            if ui
                .add_sized(
                    [ui.available_width(), 30.0],
                    egui::Button::new(
                        RichText::new("Возродить: выбрать земли")
                            .size(13.0)
                            .color(TEXT),
                    )
                    .fill(Color32::from_rgb(30, 50, 78))
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(60, 96, 140)))
                    .corner_radius(0.0),
                )
                .clicked()
            {
                self.paint_target = Some(cid);
                self.tool = Tool::Assign;
                self.selected_region = None;
            }
        }

        egui::Grid::new("country_stats")
            .num_columns(2)
            .spacing([12.0, 4.0])
            .show(ui, |ui| {
                ui.label(RichText::new("Площадь").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!("{:.2}% карты", area_share))
                        .size(12.5)
                        .color(TEXT),
                );
                ui.end_row();
                ui.label(RichText::new("Ценность земель").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!("{}", tv.round() as i64))
                        .size(12.5)
                        .color(TEXT),
                );
                ui.end_row();
                ui.label(RichText::new("Армия").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        c.army.round() as i64,
                        max_army.round() as i64
                    ))
                    .size(12.5)
                    .color(TEXT),
                );
                ui.end_row();
                ui.label(RichText::new("Прирост").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(format!("+{:.1} армии в день", self.game.army_growth(cid)))
                        .size(12.5)
                        .color(GREEN),
                );
                ui.end_row();
                ui.label(RichText::new("Идеология").size(12.5).color(TEXT_DIM));
                ui.label(
                    RichText::new(c.ideology.label())
                        .size(12.5)
                        .color(ideology_color(c.ideology)),
                );
                ui.end_row();
                ui.label(RichText::new("Столица").size(12.5).color(TEXT_DIM));
                let cap_name = if !c.capital_name.is_empty() {
                    c.capital_name.clone()
                } else {
                    c.capital
                        .and_then(|r| self.game.data.regions.get(r))
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| "—".to_string())
                };
                ui.label(RichText::new(cap_name).size(12.5).color(TEXT));
                ui.end_row();
            });

        if c.alive {
            let frac = if max_army > 0.0 {
                (c.army / max_army).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            ui.add_space(3.0);
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_height(8.0)
                    .corner_radius(0.0)
                    .fill(Color32::from_rgb(78, 150, 230)),
            );
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "ЦВЕТ СТРАНЫ");
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Свой цвет:").size(12.0).color(TEXT_DIM));
            let mut rgb = [
                c.color[0] as f32 / 255.0,
                c.color[1] as f32 / 255.0,
                c.color[2] as f32 / 255.0,
            ];
            let resp = ui
                .color_edit_button_rgb(&mut rgb)
                .on_hover_text("Выбрать цвет (палитра / RGB)");
            if resp.changed() {
                let new = [
                    (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                    (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                ];
                self.game.set_country_color(cid, new);
            }
        });
        ui.add_space(4.0);
        ui.label(
            RichText::new("Рекомендуемые цвета:")
                .size(11.5)
                .color(TEXT_DIM),
        );
        ui.add_space(2.0);
        let current = self.game.countries[cid].color;
        let mut picked: Option<[u8; 3]> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for hex in NEW_COLORS {
                let col = parse_hex(hex);
                let selected = col == current;
                let (rect, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
                let p = ui.painter_at(rect);
                let fill = Color32::from_rgb(col[0], col[1], col[2]);
                p.rect_filled(rect, 0.0, fill);
                let border = if selected {
                    ACCENT
                } else if resp.hovered() {
                    Color32::WHITE
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 45)
                };
                p.rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, border),
                    StrokeKind::Inside,
                );
                if selected {
                    p.rect_stroke(
                        rect.shrink(2.0),
                        0.0,
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 140)),
                        StrokeKind::Inside,
                    );
                }
                let resp = resp.on_hover_text(format!("#{}", hex.trim_start_matches('#').to_uppercase()));
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    picked = Some(col);
                }
            }
        });
        if let Some(col) = picked {
            self.game.set_country_color(cid, col);
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "ИДЕОЛОГИЯ · ВОЛЯ БОГА");
        let current_ideology = c.ideology;
        let ideology_col = ideology_color(current_ideology);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("■").size(14.0).color(ideology_col));
            ui.label(self.rich_bold(current_ideology.label(), 14.0, ideology_col));
        });
        ui.label(
            RichText::new(current_ideology.description())
                .size(11.5)
                .color(TEXT_DIM),
        );
        ui.add_space(3.0);
        let mut ideology_choice: Option<Ideology> = None;
        egui::ComboBox::from_id_salt(("ideology_combo", cid))
            .selected_text(
                RichText::new(format!("Сменить: {}", current_ideology.short_label()))
                    .size(12.5)
                    .color(TEXT),
            )
            .width(ui.available_width())
            .height(250.0)
            .show_ui(ui, |ui| {
                for ideology in Ideology::ALL {
                    let label = RichText::new(format!("■ {}", ideology.label()))
                        .size(12.0)
                        .color(ideology_color(ideology));
                    if ui
                        .selectable_label(ideology == current_ideology, label)
                        .on_hover_text(ideology.description())
                        .clicked()
                    {
                        ideology_choice = Some(ideology);
                    }
                }
            });
        if let Some(ideology) = ideology_choice {
            self.game.set_ideology(cid, ideology);
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "АРМИЯ · ДАР БОГА");
        if c.alive {
            let mob = self.game.mobilization_mult(cid);
            ui.label(
                RichText::new(format!(
                    "Военные базы областей: ×{:.2}  ·  прирост {:.1}/день",
                    mob,
                    self.game.army_growth(cid)
                ))
                .size(11.5)
                .color(TEXT_DIM),
            )
            .on_hover_text(
                "Множитель зависит от среднего уровня «Военная база» областей страны (отрезанные от столицы областей учитываются на 35%). Улучшайте области вручную или кистью «Армия» (6).",
            );
            ui.add_space(2.0);
        }
        ui.horizontal_wrapped(|ui| {
            for (label, delta) in [("+50", 50.0), ("+200", 200.0), ("-50", -50.0)] {
                let enabled = c.alive;
                let btn = egui::Button::new(RichText::new(label).size(12.5))
                    .fill(ROW_BG)
                    .stroke(Stroke::new(1.5_f32, BORDER))
                    .corner_radius(0.0);
                if ui.add_enabled(enabled, btn).clicked() {
                    self.game.grant_army(cid, delta);
                }
            }
            let btn = egui::Button::new(RichText::new("Обнулить").size(12.5))
                .fill(ROW_BG)
                .stroke(Stroke::new(1.5_f32, BORDER))
                .corner_radius(0.0);
            if ui.add_enabled(c.alive, btn).clicked() {
                let cur = self.game.countries[cid].army;
                self.game.grant_army(cid, -cur);
            }
        });

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "ДИПЛОМАТИЯ");
        let mut peace_with: Option<usize> = None;
        if wars.is_empty() {
            ui.label(
                RichText::new("Ни с кем не воюет")
                    .size(12.0)
                    .color(TEXT_DIM),
            );
        } else {
            for (a, b) in &wars {
                let other = if *a == cid { *b } else { *a };
                if other >= self.game.countries.len() {
                    continue;
                }
                let (oname, ocol) = {
                    let oc = &self.game.countries[other];
                    (
                        oc.name.clone(),
                        Color32::from_rgb(oc.color[0], oc.color[1], oc.color[2]),
                    )
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new("■").size(13.0).color(ocol));
                    ui.label(
                        RichText::new(format!("война с {}", oname))
                            .size(12.5)
                            .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Мир").size(11.5).color(GREEN))
                                    .fill(Color32::from_rgb(22, 44, 34))
                                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(52, 104, 78)))
                                    .corner_radius(0.0),
                            )
                            .clicked()
                        {
                            peace_with = Some(other);
                        }
                    });
                });
            }
        }
        if let Some(other) = peace_with {
            self.game.make_peace(cid, other);
        }

        if c.alive {
            ui.add_space(4.0);
            let mut targets: Vec<usize> = (0..self.game.countries.len())
                .filter(|&o| {
                    o != cid
                        && self.game.countries[o].alive
                        && !self.game.is_at_war(cid, o)
                        && self.game.has_contact(cid, o)
                })
                .collect();
            targets.sort_by(|&a, &b| {
                self.game.countries[a]
                    .name
                    .cmp(&self.game.countries[b].name)
            });
            let mut war_target: Option<usize> = None;
            egui::ComboBox::from_id_salt(("war_combo", cid))
                .selected_text(RichText::new("Объявить войну…").size(12.5))
                .width(ui.available_width())
                .height(260.0)
                .show_ui(ui, |ui| {
                    for t in targets {
                        let tc = &self.game.countries[t];
                        let col = Color32::from_rgb(tc.color[0], tc.color[1], tc.color[2]);
                        let text = RichText::new(format!("■ {}", tc.name))
                            .size(12.5)
                            .color(col);
                        if ui.selectable_label(false, text).clicked() {
                            war_target = Some(t);
                        }
                    }
                });
            if let Some(t) = war_target {
                self.game.declare_war(cid, t);
            }
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "УПРАВЛЕНИЕ");
        if c.alive
            && ui
                .add_sized(
                    [ui.available_width(), 30.0],
                    egui::Button::new(
                        RichText::new("Присвоить земли этой стране")
                            .size(13.0)
                            .color(ACCENT),
                    )
                    .fill(Color32::from_rgb(34, 46, 44))
                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(104, 96, 54)))
                    .corner_radius(0.0),
                )
                .on_hover_text("Включит режим «Земли»: кликайте по областям на карте")
                .clicked()
        {
            self.paint_target = Some(cid);
            self.selected_region = None;
            self.tool = Tool::Assign;
            self.pending_country = None;
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Название:").size(12.0).color(TEXT_DIM));
        ui.add_space(2.0);
        let mut buf = std::mem::take(&mut self.rename_buf);
        let mut apply = false;
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut buf)
                .desired_width((ui.available_width() - 72.0).max(80.0))
                .font(FontId::proportional(13.0))
                .text_color(TEXT)
                .margin(egui::Margin::symmetric(8, 5));
            let resp = ui.add(edit);
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                apply = true;
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("ОК").size(12.5))
                        .fill(ROW_BG)
                        .stroke(Stroke::new(1.5_f32, BORDER))
                        .corner_radius(0.0),
                )
                .clicked()
            {
                apply = true;
            }
        });
        if apply && self.game.rename_country(cid, &buf) {
            self.rename_buf = buf.trim().to_string();
        } else {
            self.rename_buf = buf;
        }
    }

    fn overview_panel(&mut self, ui: &mut egui::Ui) {
        ui.label(self.rich_bold("ВЛАСТЬ БОГА", 11.5, ACCENT));
        ui.add_space(2.0);
        ui.label(self.rich_bold("Европа в ваших руках", 19.0, TEXT));
        ui.add_space(4.0);
        ui.label(
            RichText::new("Выберите область или страну на карте, чтобы творить историю. А можете просто наблюдать, как державы воюют сами.")
                .size(12.5)
                .color(TEXT_DIM),
        );
        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "АКТИВНЫЕ ВОЙНЫ");
        let wars: Vec<(usize, usize)> = self.game.wars.keys().copied().collect();
        if wars.is_empty() {
            ui.label(RichText::new("В Европе мир").size(12.0).color(TEXT_DIM));
        } else {
            let mut peace: Option<(usize, usize)> = None;
            for (a, b) in wars {
                let na = self.game.countries[a].name.clone();
                let nb = self.game.countries[b].name.clone();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{}  —  {}", na, nb))
                            .size(12.0)
                            .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Мир").size(11.0).color(GREEN))
                                    .fill(Color32::from_rgb(22, 44, 34))
                                    .stroke(Stroke::new(1.5_f32, Color32::from_rgb(52, 104, 78)))
                                    .corner_radius(0.0),
                            )
                            .clicked()
                        {
                            peace = Some((a, b));
                        }
                    });
                });
            }
            if let Some((a, b)) = peace {
                self.game.make_peace(a, b);
            }
        }

        ui.add_space(8.0);
        ui.separator();
        self.section_title(ui, "КАК ИГРАТЬ");
        for line in [
            "Клик по области — выбрать её и посмотреть владельца.",
            "«Земли» — выберите страну слева и закрашивайте области кликом или перетаскиванием.",
            "«Война» / «Мир» — кликните по области первой страны, затем второй.",
            "Фронты идут по границам сразу в нескольких местах, а морские десанты высаживаются с кораблей.",
            "«Новая страна» — провозгласить независимость области.",
            "Идеологию страны можно сменить в её панели справа; сами страны меняют её крайне редко.",
            "Колесо — масштаб (при приближении границы рисуются векторно и остаются чёткими); перетаскивание, ПКМ или СКМ — сдвиг карты.",
            "Во время войны приблизьте карту — на фронтах появятся точки солдат: атакующие бегут в чужую область, пока не перебьют её защитников и не захватят её.",
            "Края левой, правой и верхней панелей можно тянуть мышью — менять их ширину и высоту, если что-то не помещается.",
            "H — чистая карта без панелей, но со столицами и названиями государств (повторное нажатие возвращает интерфейс).",
            "Пробел — пуск / пауза, M или Esc — главное меню, ПКМ — отмена, R — сбросить вид, 1–5 — инструменты.",
        ] {
            ui.label(
                RichText::new(format!("• {}", line))
                    .size(12.0)
                    .color(TEXT_DIM),
            );
        }
    }

    fn chronicle(&mut self, ui: &mut egui::Ui) {
        ui.label(self.rich_bold("ХРОНИКА", 11.5, ACCENT));
        ui.add_space(2.0);
        let events: Vec<(u32, EventKind, String)> = self
            .game
            .events
            .iter()
            .rev()
            .take(10)
            .map(|e| (e.day, e.kind, e.text.clone()))
            .collect();
        if events.is_empty() {
            ui.label(
                RichText::new("Пока ничего не произошло.")
                    .size(12.0)
                    .color(TEXT_DIM),
            );
            return;
        }
        for (day, kind, text) in events {
            let color = match kind {
                EventKind::War => RED,
                EventKind::Peace => GREEN,
                EventKind::Capture => ACCENT2,
                EventKind::NewCountry => ACCENT,
                EventKind::Death => Color32::from_rgb(180, 140, 140),
                EventKind::Ideology => Color32::from_rgb(198, 154, 255),
                EventKind::Info => TEXT_DIM,
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("д.{}", day))
                        .size(10.5)
                        .color(Color32::from_rgb(96, 114, 136)),
                );
                ui.label(RichText::new(text).size(11.5).color(color));
            });
        }
    }
}
