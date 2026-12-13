//! Runtime-only compact viewer; project data and desktop input stay independent.
use super::*;

fn choice_id() -> egui::Id {
    egui::Id::unique("mobile_view_choice")
}
pub(super) fn choose(ctx: &egui::Context, value: bool) {
    ctx.data_mut(|d| d.insert_temp(choice_id(), value));
    ctx.request_repaint();
}
fn device(ctx: &egui::Context) -> bool {
    let key = egui::Id::unique("mobile_touch_device");
    if let Some(value) = ctx.data(|d| d.get_temp::<bool>(key)) {
        return value;
    }
    #[cfg(target_arch = "wasm32")]
    let value = js_sys::Reflect::get(&js_sys::global(), &"navigator".into())
        .ok()
        .and_then(|n| js_sys::Reflect::get(&n, &"maxTouchPoints".into()).ok())
        .and_then(|n| n.as_f64())
        .is_some_and(|n| n > 0.);
    #[cfg(not(target_arch = "wasm32"))]
    let value = false;
    ctx.data_mut(|d| d.insert_temp(key, value));
    value
}
pub(super) fn compact(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(choice_id()))
        .unwrap_or_else(|| {
            let size = ctx.content_rect().size();
            (size.x <= 900. || size.x <= 1400. && size.y <= 600.)
                && (device(ctx) || ctx.input(|i| i.has_touch_screen()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_view_fits_portrait_landscape_and_keeps_choice_when_reopening_project() {
        for size in [egui::vec2(390., 844.), egui::vec2(844., 390.)] {
            let ctx = egui::Context::default();
            ctx.data_mut(|d| d.insert_temp(egui::Id::unique("mobile_touch_device"), true));
            let mut app = App::new_project();
            app.status = "Очень длинное сообщение состояния ".repeat(25);
            let _ = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    ..Default::default()
                },
                |root| {
                    let ctx = &root.ctx().clone();
                    assert!(app.prepare_mobile_view(ctx));
                    app.mobile_view_bar(root);
                    egui::CentralPanel::default().show(root, |ui| {
                        let r = ui.available_rect_before_wrap();
                        assert!(r.width() >= size.x - 20.);
                        assert!(r.height() >= size.y - 160.);
                        assert!(r.right() <= size.x + 1.);
                    });
                    assert!(app.spatial.enabled);
                    choose(ctx, false);
                    assert!(!compact(ctx));
                    choose(ctx, true);
                    app = App::new_project();
                    assert!(app.prepare_mobile_view(ctx));
                },
            );
        }
        let ctx = egui::Context::default();
        let _ = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440., 900.))),
                ..Default::default()
            },
            |ctx| assert!(!compact(ctx)),
        );
    }
}
impl App {
    pub(super) fn prepare_mobile_view(&mut self, ctx: &egui::Context) -> bool {
        let compact = compact(ctx);
        let key = egui::Id::unique("mobile_view_entered");
        let before = ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        if compact && !before {
            self.cancel();
            self.select_only(None);
            self.clipboard_op = None;
            self.scaling_op = None;
            self.cad_edit.operation = None;
            self.measurements.active = false;
            self.grid_pick_origin = false;
            self.properties.open = false;
            self.generator.open = false;
        }
        if compact {
            self.spatial.enabled = true;
            self.soil_view.open = false;
        }
        ctx.data_mut(|d| d.insert_temp(key, compact));
        compact
    }
    pub(super) fn mobile_view_bar(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        egui::Panel::top("mobile_view_bar").show(root, |ui| {
            ui.spacing_mut().interact_size.y = 36.;
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        self.load.is_none() && !self.pdf_busy(),
                        egui::Button::new("Открыть"),
                    )
                    .clicked()
                {
                    self.open_project_dialog();
                }
                if ui.button("Вписать").clicked() {
                    self.spatial.fit_view();
                }
                ui.menu_button("Вид", |ui| {
                    self.mobile_projection_menu(ui);
                    ui.separator();
                    if ui.button("Флаги рисования").clicked() {
                        self.drawing_flags_open = true;
                        ui.close();
                    }
                    if ui.checkbox(&mut self.show_loads, "Нагрузки").changed() {
                        self.invalidate_scene_buffers();
                    }
                    #[cfg(target_arch = "wasm32")]
                    self.opfs_controls(ui, self.load.is_none());
                    ui.separator();
                    ui.label("1 палец — вращение");
                    ui.label("2 пальца — панорама, щипок — масштаб");
                });
                if ui.button("Полный интерфейс").clicked() {
                    choose(ctx, false);
                }
            });
            let title = self
                .project_path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Откройте проект .slab.zip".into());
            ui.add(egui::Label::new(title).truncate());
            // The desktop's next-step calculation hint is irrelevant to viewing a file.
            if !self.status.is_empty()
                && self.status != "Проект открыт. Постройте КЭ-сетку и выполните расчёт."
            {
                ui.add(egui::Label::new(egui::RichText::new(&self.status).small()).truncate())
                    .on_hover_text(&self.status);
            }
        });
    }
}
