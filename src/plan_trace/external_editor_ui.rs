use super::*;
#[cfg(target_arch = "wasm32")]
use crate::plan_trace::platform::dialog as rfd;

impl App {
    pub(super) fn external_editor_blocked(&self) -> bool {
        self.input_locked
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
            || self.mesh_job.is_some()
            || self.drag.is_some()
            || self.mode.is_some()
            || self.arc_placement.is_some()
            || self.scaling_op.is_some()
            || self.underlay_drag.is_some()
    }

    pub(crate) fn external_editor_controls(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Внешний редактор").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let ledger = &mut self.external_editor.ledger;
                ui.label("Название слоёв");
                egui::ComboBox::from_id_salt("external_editor_layer_order")
                    .width(96.)
                    .selected_text(ledger.layer_order.label())
                    .show_ui(ui, |ui| {
                        for order in [LayerOrder::FloorType, LayerOrder::TypeFloor] {
                            ui.selectable_value(&mut ledger.layer_order, order, order.label());
                        }
                    });
                egui::ComboBox::from_id_salt("external_editor_export_format")
                    .width(64.)
                    .selected_text(ledger.export_format.label())
                    .show_ui(ui, |ui| {
                        for format in [ExportFormat::Dxf, ExportFormat::Dwg] {
                            ui.selectable_value(&mut ledger.export_format, format, format.label());
                        }
                    })
                    .response
                    .on_hover_text("Формат экспорта всей геометрии и выделенных объектов");
            });
            let format = self.external_editor.ledger.export_format;
            let enabled = self.external_editor.job.is_none() && self.drag.is_none()
                && self.mode.is_none() && self.arc_placement.is_none()
                && self.scaling_op.is_none() && self.underlay_drag.is_none();
            if ui.add_enabled(enabled && source_contours(self, Scope::Model).next().is_some(),
                egui::Button::new(format!("Экспорт геометрии в {}", format.label())))
                .on_hover_text("Исходные контуры всех этажей в XY, включая скрытые. Автоматические вырезы плит перестраиваются в FEM. Колонны выгружаются блоками с точкой привязки и сечением.").clicked() {
                self.save_external_editor_file(Scope::Model);
            }
            let has_selection = self.selected.is_some() || !self.selection_ids.is_empty();
            if ui.add_enabled(enabled && has_selection && source_contours(self, Scope::Selection).next().is_some(),
                egui::Button::new(format!("Экспорт выделенного в {}", format.label())))
                .on_hover_text("Выгрузить выделенные исходные контуры с их ID. Чтобы править ручное отверстие вместе с плитой, выделите оба контура.")
                .on_disabled_hover_text("Выделите исходные контуры и завершите текущее редактирование").clicked() {
                self.save_external_editor_file(Scope::Selection);
            }
            if ui.add_enabled(enabled, egui::Button::new("Обновить геометрию из DXF / DWG"))
                .on_hover_text("Сравнить геометрию по совпавшим ID. Объекты, удалённые из чертежа, остаются в FEM. Допускаются новые вершины и дуги.").clicked() {
                self.pick_external_editor(ui.ctx());
            }
            if self.external_editor.job.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Выбор и чтение чертежа…");
                    if ui.button("Отмена").clicked() {
                        self.external_editor.job = None;
                        #[cfg(target_arch = "wasm32")]
                        cancel_drawing_picker();
                    }
                });
            }
            ui.add(egui::Label::new("Изменяйте вершины и дуги. Не расчленяйте блоки колонн и не копируйте объекты FEM.").wrap());
        });
    }

    fn save_external_editor_file(&mut self, scope: Scope) {
        let format = self.external_editor.ledger.export_format;
        let (bytes, warnings) = match export_file(self, scope) {
            Ok(result) => result,
            Err(error) => {
                self.status = format!("Внешний редактор: {error}");
                return;
            }
        };
        let stem = match scope {
            Scope::Model => "FEM_Внешний_редактор",
            Scope::Selection => "FEM_Выделенные_объекты",
        };
        let ext = format.extension();
        let Some(path) = rfd::FileDialog::new()
            .add_filter(
                &format!("{} для внешнего редактора", format.label()),
                &[ext],
            )
            .set_file_name(format!("{stem}.{ext}"))
            .save_file()
        else {
            return;
        };
        if !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(ext))
        {
            self.status = format!("Выберите имя файла с расширением .{ext}");
            return;
        }
        self.status =
            match crate::plan_trace::platform::write(&path, bytes) {
                Ok(()) => format!(
                "{} сохранён: {} · {} объектов · только просмотр: {}. Сохраните и сам проект FEM",
                format.label(), path.display(), source_contours(self, scope).count(), warnings.len()
            ),
                Err(error) => format!("Внешний редактор: {error}"),
            };
    }

    fn pick_external_editor(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Внешний редактор FEM", &["dxf", "dwg"])
                .pick_file()
            else {
                return;
            };
            let (tx, rx) = mpsc::channel();
            self.external_editor.job = Some(rx);
            let ctx = ctx.clone();
            crate::plan_trace::platform::spawn(move || {
                let result = std::fs::metadata(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|m| {
                        if m.len() > 64 * 1024 * 1024 {
                            return Err("Чертёж превышает 64 МиБ".into());
                        }
                        std::fs::read(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|bytes| dxf::read_update(&bytes).map(Some))
                    });
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (tx, rx) = mpsc::channel();
            self.external_editor.job = Some(rx);
            let ctx = ctx.clone();
            let picker = pick_drawing();
            wasm_bindgen_futures::spawn_local(async move {
                let result = match wasm_bindgen_futures::JsFuture::from(picker).await {
                    Ok(value) if value.is_null() => Ok(None),
                    Ok(value) => {
                        dxf::read_update(&js_sys::Uint8Array::new(&value).to_vec()).map(Some)
                    }
                    Err(error) => Err(error
                        .as_string()
                        .unwrap_or_else(|| "Не удалось прочитать чертёж".into())),
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
    }

    pub(crate) fn external_editor_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.external_editor.job {
            match rx.try_recv() {
                Ok(Ok(None)) => self.external_editor.job = None,
                Ok(Ok(Some(p))) => {
                    self.external_editor.prepared = Some(p);
                    self.external_editor.review = None;
                    self.external_editor.job = None;
                }
                Ok(Err(e)) => {
                    self.status = format!("Внешний редактор: {e}");
                    self.external_editor.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Чтение чертежа прервано".into();
                    self.external_editor.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100))
                }
            }
        }
        let Some(p) = self.external_editor.prepared.take() else {
            return;
        };
        if self.external_editor.review.is_none() {
            self.external_editor.review = Some(patch(self, &p));
        }
        let validation = self.external_editor.review.as_ref().unwrap();
        let blocked = self.external_editor_blocked();
        let mut open = true;
        let mut apply = false;
        let mut recheck = false;
        egui::Window::new("Внешний редактор · изменения чертежа").open(&mut open).resizable(true).default_width(620.).default_height(380.).show(ctx,|ui|{
            ui.label("Геометрия оставшихся объектов обновляется по ID. Свойства, этажи и параметры нагрузок сохраняются.");
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(340.).show(ui,|ui|{
                let scroll = &ui.spacing().scroll;
                if scroll.floating {
                    ui.set_max_width((ui.available_width() - scroll.bar_width - scroll.bar_inner_margin).max(0.));
                }
                match validation {
                    Ok(patch)=>{
                        ui.label(format!("Изменено объектов: {}",patch.replacements.len()));
                        if patch.skipped_deleted > 0 {
                            ui.label(format!("Удалённых в FEM объектов пропущено: {}",patch.skipped_deleted));
                        }
                        if patch.skipped_missing_dxf > 0 {
                            ui.label(format!("Пропущено объектов без совпавшего ID в чертеже: {}",patch.skipped_missing_dxf));
                        }
                        for description in &patch.descriptions {ui.label(description);}
                    }
                    Err(e)=>{ui.colored_label(egui::Color32::LIGHT_RED,e);}
                }
                for warning in &p.warnings {ui.add(egui::Label::new(warning).wrap());}
            });
            ui.separator();
            apply=ui.add_enabled(!blocked && validation.as_ref().is_ok_and(|p|!p.replacements.is_empty()),egui::Button::new("Применить изменения")).clicked();
            recheck=ui.button("Проверить заново").clicked();
            ui.label("Одна операция Ctrl+Z. Расчётную сетку после изменения геометрии нужно построить заново.");
        });
        if apply {
            match self.apply_external_editor(&p) {
                Ok(count) => {
                    self.status = format!("Обновлено объектов: {count}. Ctrl+Z — отменить");
                    return;
                }
                Err(e) => {
                    self.status = format!("Внешний редактор: {e}");
                    self.external_editor.review = Some(Err(e));
                }
            }
        }
        if recheck {
            self.external_editor.review = None;
        }
        if open {
            self.external_editor.prepared = Some(p);
        }
    }
}

// One native browser chooser. No second modal or focus timeout that could
// discard a large file while the browser is still completing the selection.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
let pending;
export function cancelDrawingPicker() { pending?.(); }
export function pickDrawing() {
    cancelDrawingPicker();
    return new Promise((resolve, reject) => {
        const input = document.createElement('input');
        input.type = 'file';
        input.accept = '.dxf,.dwg';
        input.hidden = true;
        let reader;
        const finish = (value, error) => {
            if (pending !== cancel) return;
            pending = undefined;
            input.remove();
            if (error) reject(error);
            else resolve(value);
        };
        const cancel = () => {
            finish(null);
            if (reader?.readyState === 1) reader.abort();
        };
        pending = cancel;
        input.oncancel = cancel;
        input.onchange = () => {
            const file = input.files[0];
            if (!file) return cancel();
            if (file.size > 64*1024*1024) return finish(null, 'Чертёж превышает 64 МиБ');
            try {
                reader = new FileReader();
                reader.onload = () => finish(reader.result);
                reader.onerror = () => finish(null, 'Не удалось прочитать чертёж');
                reader.onabort = cancel;
                reader.readAsArrayBuffer(file);
            } catch (_) { finish(null, 'Не удалось прочитать чертёж'); }
        };
        document.body.append(input);
        try { input.click(); } catch (_) { finish(null, 'Не удалось открыть выбор файла'); }
    });
}
"#)]
extern "C" {
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = pickDrawing)]
    fn pick_drawing() -> js_sys::Promise;
    #[wasm_bindgen::prelude::wasm_bindgen(js_name = cancelDrawingPicker)]
    fn cancel_drawing_picker();
}
