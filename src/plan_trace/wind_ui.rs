use super::*;
impl App {
    pub(in super::super) fn wind_window(&mut self, ctx: &egui::Context) {
        if !self.wind.open {
            return;
        }
        let mut open = true;
        let mut settings = self.wind.data.settings.clone();
        let (mut calculate, mut apply, mut remove) = (false, false, false);
        let mut show_case = None;
        egui::Window::new("Ветровая нагрузка · средняя составляющая")
            .id(egui::Id::unique("wind_window")).order(egui::Order::Foreground).open(&mut open).default_width(850.).resizable(true).vscroll(true)
            .show(ctx,|ui| {
                ui.style_mut().wrap_mode=Some(egui::TextWrapMode::Wrap);
                ui.strong("СП 20.13330.2016, пп. 11.1.3–11.1.6 · изменения 1–6");
                ui.label("Только средняя составляющая. Пульсационная составляющая этим инструментом не назначается.");
                ui.label("Нагружаются только плиты с признаком «Воспринимает ветер» выше уровня земли, на всех этажах, независимо от видимости.");
                egui::Grid::new("wind_parameters").num_columns(4).spacing([12.,5.]).show(ui,|ui| {
                    ui.style_mut().wrap_mode=Some(egui::TextWrapMode::Extend);
                    ui.label("Ветровой район");
                    egui::ComboBox::from_id_salt("wind_region").width(90.).selected_text(norm::REGIONS.get(settings.region).map_or("?",|r|r.0)).show_ui(ui,|ui| {
                        for(i,(name,_))in norm::REGIONS.iter().enumerate(){ui.selectable_value(&mut settings.region,i,*name);}
                    });
                    ui.label("Местность");
                    egui::ComboBox::from_id_salt("wind_terrain").width(90.).selected_text(settings.terrain.label()).show_ui(ui,|ui| {
                        for t in [Terrain::A,Terrain::B,Terrain::C] {ui.selectable_value(&mut settings.terrain,t,t.label());}
                    }).response.on_hover_text("A — открытая местность; B — город/лес с препятствиями более 10 м; C — плотная застройка более 25 м. СП 20, 11.1.6.");ui.end_row();
                    ui.label("Тип сооружения");
                    egui::ComboBox::from_id_salt("wind_structure").width(120.).selected_text(if settings.structure==Structure::Building {"Здание"} else {"Башня"}).show_ui(ui,|ui| {
                        ui.selectable_value(&mut settings.structure,Structure::Building,"Здание");
                        ui.selectable_value(&mut settings.structure,Structure::Tower,"Башня");
                    });
                    ui.label("Уровень земли, мм");ui.add(mini_fem::numeric::drag(&mut settings.ground_mm).speed(50.).range(-1e9..=1e9));ui.end_row();
                    ui.label("Аэродинамический c");ui.add(mini_fem::numeric::drag(&mut settings.coefficient).speed(0.05).range(0.01..=10.))
                        .on_hover_text("Суммарный коэффициент сопротивления задаётся пользователем по СП. По умолчанию 1,3 = 0,8 + 0,5. Эквивалентная нагрузка целиком прикладывается к наветренному контуру, второй раз на подветренную сторону не добавляется.");
                    ui.label("γf");ui.add(mini_fem::numeric::drag(&mut settings.gamma_f).speed(0.05).range(0.01..=10.));ui.end_row();
                    ui.label("H здания, м");ui.add(mini_fem::numeric::drag(&mut settings.height_m).speed(0.5).range(0. ..=300.));
                    ui.label("w₀, кПа");ui.label(format!("{:.2}",norm::REGIONS[settings.region].1));ui.end_row();
                    ui.label("Lx, м");ui.add(mini_fem::numeric::drag(&mut settings.lx_m).speed(0.5).range(0. ..=10000.));
                    ui.label("Ly, м");ui.add(mini_fem::numeric::drag(&mut settings.ly_m).speed(0.5).range(0. ..=10000.));ui.end_row();
                });
                ui.small("H, Lx, Ly: 0 — по модели. H над землёй; габариты для ze — без стилобата, их можно уточнить вручную.");
                ui.horizontal(|ui|{ui.label("Направления:");for(a,label)in LABELS.iter().enumerate(){ui.checkbox(&mut settings.directions[a],*label);}});
                ui.small("qн = ∫ w₀ k(ze) c dz; qрасч = γf qн. Вертикальные полосы делятся посередине между воспринимающими плитами; первая начинается от земли, последняя заканчивается на H.");
                ui.small("Нагрузки идут по наветренной огибающей: соседние и совпадающие плиты не нагружаются повторно. На дугах используется текущая граница КЭ; после изменения геометрии, признаков плит или шага сетки обновите ветер.");
                ui.horizontal_wrapped(|ui| {
                    calculate=ui.button("Показать расчёт").clicked();
                    apply=ui.add_enabled(self.wind_ready(),egui::Button::new("Назначить / обновить")).clicked();
                    remove=ui.add_enabled(self.wind_ready() && (!self.wind.data.owned.is_empty() || self.contours.iter().any(|c|c.placement.automatic_wind)),egui::Button::new("Удалить созданный ветер")).clicked();
                });
                if !self.wind.data.owned.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Показать ветер");
                        for (axis, label) in LABELS.iter().enumerate() {
                            if self.wind.data.owned.iter().any(|o| o.axis == axis) && ui.button(*label).clicked() {
                                show_case = Some(axis);
                            }
                        }
                    });
                }
                ui.small("Обновление заменяет автоматические ветровые нагрузки, включая их копии и части. Ручные нагрузки сохраняются. Одно Ctrl+Z отменяет всё назначение вместе с созданием загружений.");
                if let Some(error)=&self.wind.error {ui.colored_label(egui::Color32::LIGHT_RED,error);}
                if let Some(plan)=&self.wind.preview {
                    ui.separator();
                    ui.label(format!("H = {:.3} м · Lx = {:.3} м · Ly = {:.3} м · уровней {} · участков {}",plan.height,plan.lx,plan.ly,plan.rows.len(),plan.items.len()));
                    ui.label(format!("Расчётные равнодействующие, кН: +X {:.3} · −X {:.3} · +Y {:.3} · −Y {:.3}",plan.forces[0],plan.forces[1],plan.forces[2],plan.forces[3]));
                    egui::ScrollArea::both().id_salt("wind_result_table").max_height(340.).show(ui,|ui| {
                        egui::Grid::new("wind_results").striped(true).show(ui,|ui| {
                            ui.style_mut().wrap_mode=Some(egui::TextWrapMode::Extend);
                            for title in ["z над землёй, м","Полоса, м","Плит","zex, м","zey, м","qнX, кН/м","qнY, кН/м","Fx, кН","Fy, кН"] {ui.strong(title);}ui.end_row();
                            for row in &plan.rows {
                                ui.label(format!("{:.3}",row.z));ui.label(format!("{:.3}…{:.3}",row.from,row.to));ui.label(row.slabs.to_string());
                                for v in [row.ze[0],row.ze[1],row.q[0],row.q[1],row.forces[0].abs().max(row.forces[1].abs()),row.forces[2].abs().max(row.forces[3].abs())] {ui.label(format!("{v:.4}"));}ui.end_row();
                            }
                        });
                    });
                    ui.small("Значения таблицы — в кН. На виде FEM единицы переводятся с учётом выбранного g проекта; сайт использует g=9,80665.");
                }
            });
        self.wind.open = open;
        if settings != self.wind.data.settings {
            self.wind.data.settings = settings;
            self.wind.preview = None;
            self.wind.error = None;
        }
        let result = if let Some(axis) = show_case {
            self.show_wind_case(axis).map(|()| self.wind.open = false)
        } else if remove {
            self.remove_wind()
        } else if apply {
            self.assign_wind()
        } else if calculate {
            self.sync_building_objects();
            self.wind_plan().map(|plan| {
                self.wind.preview = Some(plan);
            })
        } else {
            return;
        };
        match result {
            Ok(()) => self.wind.error = None,
            Err(e) => {
                self.status = e.clone();
                self.wind.error = Some(e);
            }
        }
    }
}
