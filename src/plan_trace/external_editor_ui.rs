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
        egui::CollapsingHeader::new("Внешний редактор").show(ui,|ui|{
            ui.horizontal(|ui|{
                ui.label("Название слоёв");
                egui::ComboBox::from_id_salt("external_editor_layer_order")
                    .selected_text(self.external_editor.ledger.layer_order.label())
                    .show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.external_editor.ledger.layer_order,LayerOrder::FloorType,"этаж_тип");
                        ui.selectable_value(&mut self.external_editor.ledger.layer_order,LayerOrder::TypeFloor,"тип_этаж");
                    });
            });
            ui.label("AutoCAD / DXF · пилот");
            let enabled=self.external_editor.job.is_none() && self.drag.is_none()
                && self.mode.is_none() && self.arc_placement.is_none()
                && self.scaling_op.is_none() && self.underlay_drag.is_none();
            if ui.add_enabled(enabled && source_contours(self, Scope::Model).next().is_some(),egui::Button::new("Экспорт геометрии в DXF"))
                .on_hover_text("Исходные контуры всех этажей в XY, включая скрытые. Автоматические вырезы плит перестраиваются в FEM. Колонны выгружаются блоками с точкой привязки и сечением.").clicked() {
                self.save_external_editor_dxf(Scope::Model);
            }
            let has_selection = self.selected.is_some() || !self.selection_ids.is_empty();
            if ui.add_enabled(enabled && has_selection && source_contours(self, Scope::Selection).next().is_some(),egui::Button::new("Экспорт выделенного в DXF"))
                .on_hover_text("Выгрузить выделенные исходные контуры с их ID. Чтобы править ручное отверстие вместе с плитой, выделите оба контура.")
                .on_disabled_hover_text("Выделите исходные контуры и завершите текущее редактирование").clicked() {
                self.save_external_editor_dxf(Scope::Selection);
            }
            if ui.add_enabled(enabled,egui::Button::new("Обновить геометрию из DXF"))
                .on_hover_text("Сравнить геометрию по совпавшим ID. Объекты, удалённые из DXF, остаются в FEM. Допускаются новые вершины и дуги.").clicked() {
                self.pick_external_editor(ui.ctx());
            }
            if self.external_editor.job.is_some(){ui.horizontal(|ui|{ui.spinner();ui.label("Чтение DXF…");});}
            ui.add(egui::Label::new("Изменяйте вершины и дуги. Не расчленяйте блоки колонн и не копируйте объекты FEM.").wrap());
        });
    }

    fn save_external_editor_dxf(&mut self, scope: Scope) {
        let (text, warnings) = match export(self, scope) {
            Ok(result) => result,
            Err(error) => {
                self.status = format!("Внешний редактор: {error}");
                return;
            }
        };
        let name = match scope {
            Scope::Model => "FEM_Внешний_редактор.dxf",
            Scope::Selection => "FEM_Выделенные_объекты.dxf",
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("DXF для внешнего редактора", &["dxf"])
            .set_file_name(name)
            .save_file()
        else {
            return;
        };
        self.status =
            match crate::plan_trace::platform::write(&path, text.as_bytes()) {
                Ok(()) => format!(
                "DXF сохранён: {} · {} объектов · только просмотр: {}. Сохраните и сам проект FEM",
                path.display(), source_contours(self, scope).count(), warnings.len()
            ),
                Err(error) => format!("Внешний редактор: {error}"),
            };
    }

    fn pick_external_editor(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Внешний редактор FEM", &["dxf"])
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
                            return Err("DXF превышает 64 МиБ".into());
                        }
                        std::fs::read(&path)
                            .map_err(|e| e.to_string())
                            .and_then(|bytes| dxf::read(&bytes))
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
            wasm_bindgen_futures::spawn_local(async move {
                let result = if let Some(file) = ::rfd::AsyncFileDialog::new()
                    .add_filter("Внешний редактор FEM", &["dxf"])
                    .pick_file()
                    .await
                {
                    let bytes = file.read().await;
                    dxf::read(&bytes)
                } else {
                    Err("Выбор DXF отменён".into())
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
    }

    pub(crate) fn external_editor_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.external_editor.job {
            match rx.try_recv() {
                Ok(Ok(p)) => {
                    self.external_editor.prepared = Some(p);
                    self.external_editor.review = None;
                    self.external_editor.job = None;
                }
                Ok(Err(e)) => {
                    self.status = format!("Внешний редактор: {e}");
                    self.external_editor.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.status = "Чтение внешнего DXF прервано".into();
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
        egui::Window::new("Внешний редактор · изменения DXF").open(&mut open).resizable(true).default_width(620.).default_height(380.).show(ctx,|ui|{
            ui.label("Геометрия оставшихся объектов обновляется по ID. Свойства, этажи и параметры нагрузок сохраняются.");
            ui.separator();
            egui::ScrollArea::vertical().max_height(340.).show(ui,|ui|{
                match validation {
                    Ok(patch)=>{
                        ui.label(format!("Изменено объектов: {}",patch.replacements.len()));
                        if patch.skipped_deleted > 0 {
                            ui.label(format!("Удалённых в FEM объектов пропущено: {}",patch.skipped_deleted));
                        }
                        if patch.skipped_missing_dxf > 0 {
                            ui.label(format!("Пропущено объектов без совпавшего ID в DXF: {}",patch.skipped_missing_dxf));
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
                    self.status = format!("Из DXF обновлено объектов: {count}. Ctrl+Z — отменить");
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
