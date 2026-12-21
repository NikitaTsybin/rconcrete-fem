use super::boolean_ops::BooleanOp;
use super::*;

fn boolean_button(ui: &mut egui::Ui, index: usize, enabled: bool) -> egui::Response {
    static ICONS: std::sync::OnceLock<Vec<Vec<[Point; 3]>>> = std::sync::OnceLock::new();
    let icons = ICONS.get_or_init(|| {
        use mini_fem::geo::{LineString, MultiPolygon, Polygon};
        let circle = |x: f64| {
            MultiPolygon(vec![Polygon::new(
                LineString::from(
                    (0..=48)
                        .map(|i| {
                            let a = i as f64 * std::f64::consts::TAU / 48.;
                            [x + 9. * a.cos(), 9. * a.sin()]
                        })
                        .collect::<Vec<_>>(),
                ),
                vec![],
            )])
        };
        let a = circle(-5.);
        let b = circle(5.);
        [
            BooleanOp::Union,
            BooleanOp::Intersection,
            BooleanOp::Difference,
            BooleanOp::Xor,
        ]
        .into_iter()
        .map(|op| {
            op.apply(&a, &b)
                .0
                .iter()
                .flat_map(model::polygon_triangles)
                .collect()
        })
        .collect()
    });
    let r = ui.add_enabled(
        enabled,
        egui::Button::new("").min_size(egui::Vec2::splat(ICON_BUTTON_SIZE)),
    );
    let p = ui.painter_at(r.rect);
    let color = if enabled {
        Color32::from_rgb(255, 175, 65)
    } else {
        ui.visuals().weak_text_color()
    };
    // One mesh avoids antialiasing each internal diagonal of the triangulation.
    let mut mesh = egui::Mesh::default();
    for triangle in &icons[index] {
        let base = mesh.vertices.len() as u32;
        for v in triangle {
            mesh.colored_vertex(
                r.rect.center() + egui::vec2(v[0] as f32, v[1] as f32),
                color.gamma_multiply(0.65),
            );
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    p.add(egui::Shape::mesh(mesh));
    for x in [-5., 5.] {
        p.circle_stroke(
            r.rect.center() + egui::vec2(x, 0.),
            9.,
            Stroke::new(
                1.2_f32,
                if enabled {
                    Color32::from_rgb(80, 205, 235)
                } else {
                    color
                },
            ),
        );
    }
    r
}

fn button(ui: &mut egui::Ui, kind: usize, enabled: bool, selected: bool) -> egui::Response {
    let r = ui.add_enabled(
        enabled,
        egui::Button::new("")
            .min_size(egui::Vec2::splat(ICON_BUTTON_SIZE))
            .selected(selected),
    );
    let p = ui.painter_at(r.rect);
    let at = |x: f32, y: f32| r.rect.center() + egui::vec2(x, y);
    let ink = if enabled {
        Color32::from_rgb(80, 205, 235)
    } else {
        ui.visuals().weak_text_color()
    };
    let accent = if enabled {
        Color32::from_rgb(255, 175, 65)
    } else {
        ink
    };
    let line = Stroke::new(2.0_f32, ink);
    let hot = Stroke::new(2.0_f32, accent);
    match kind {
        0 => {
            p.line_segment([at(-12., 7.), at(0., -5.)], line);
            p.line_segment([at(0., -5.), at(12., 7.)], hot);
            p.circle_filled(at(0., -5.), 3., accent);
        }
        1 => {
            p.line_segment([at(-12., 8.), at(-2., -5.)], line);
            p.line_segment([at(4., -5.), at(13., 8.)], hot);
            for x in [-1., 3.] {
                p.circle_filled(at(x, -5.), 2., Color32::WHITE);
            }
        }
        2 => {
            p.line_segment([at(-12., 10.), at(-12., 0.)], line);
            p.line_segment([at(-2., -10.), at(12., -10.)], line);
            let q = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI + i as f32 * std::f32::consts::FRAC_PI_2 / 16.;
                    at(-2. + 10. * a.cos(), 10. * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(q, hot));
        }
        3 => {
            for (y, s) in [(5., line), (-6., hot)] {
                p.line_segment([at(-12., y + 4.), at(0., y - 3.)], s);
                p.line_segment([at(0., y - 3.), at(12., y + 4.)], s);
            }
            p.line_segment([at(4., 7.), at(4., -3.)], hot);
            p.line_segment([at(4., -3.), at(1., 0.)], hot);
            p.line_segment([at(4., -3.), at(7., 0.)], hot);
        }
        4 => {
            for (a, b) in [(at(-13., 0.), at(13., 0.)), (at(0., -13.), at(0., 13.))] {
                p.line_segment([a, b], line);
            }
            for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                p.line_segment(
                    [at(x * 8. - y * 4., y * 8. + x * 4.), at(x * 13., y * 13.)],
                    hot,
                );
                p.line_segment(
                    [at(x * 8. + y * 4., y * 8. - x * 4.), at(x * 13., y * 13.)],
                    hot,
                );
            }
        }
        5 => {
            for (x, y, color) in [(-12., -12., ink), (-5., -5., accent)] {
                p.rect_stroke(
                    Rect::from_min_size(at(x, y), Vec2::splat(16.)),
                    1.,
                    Stroke::new(1.8_f32, color),
                    egui::StrokeKind::Inside,
                );
            }
        }
        7 => {
            p.line_segment([at(-12., 7.), at(-4., -5.)], line);
            p.line_segment([at(4., -5.), at(12., 7.)], line);
            p.line_segment([at(-4., -9.), at(4., -1.)], hot);
            p.line_segment([at(-4., -1.), at(4., -9.)], hot);
        }
        _ => {
            p.rect_filled(Rect::from_two_pos(at(-13., -10.), at(3., -3.)), 2., ink);
            p.line_segment([at(3., -7.), at(9., -7.)], line);
            p.line_segment([at(9., -7.), at(9., 0.)], line);
            p.line_segment([at(9., 0.), at(-3., 0.)], line);
            p.line_segment([at(-3., 0.), at(-3., 10.)], hot);
            p.circle_filled(at(-3., 11.), 2.4, accent);
        }
    }
    r
}
impl App {
    pub(in super::super) fn cad_edit_controls(&mut self, ui: &mut egui::Ui) {
        let ready = self.cad_ready();
        let ids = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected)
            .collect::<std::collections::BTreeSet<_>>();
        ui.horizontal_wrapped(|ui|{
            if crate::plan_trace::app::load_table::elements_button(ui, self.element_table.open) {
                self.element_table.open = true;
            }
            let transform_ready = self.command_ready();
            for (index, command) in [command_line::Command::Move, command_line::Command::Copy].into_iter().enumerate() {
                ui.allocate_ui_with_layout(egui::vec2(104., 92.), egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.set_width(104.);
                    if button(ui, 4 + index, transform_ready, self.command_active(command))
                        .on_hover_text("Выберите объекты, укажите базовую точку и точку назначения. Можно щёлкать на схеме и вводить координаты в командной строке.")
                        .clicked() {
                        self.request_edit_command(command);
                    }
                    ui.label(command.label());
                });
            }
            ui.allocate_ui_with_layout(egui::vec2(123., 92.), egui::Layout::top_down(egui::Align::Center), |ui| {
                ui.set_width(123.);
                if button(ui, 6, transform_ready, self.property_copy.is_some())
                    .on_hover_text("Щёлкните по источнику, затем по объекту того же типа. Этаж и геометрия назначения сохраняются.")
                    .clicked() {
                    self.begin_copy_properties();
                }
                ui.label("Копировать свойства");
            });
            ui.separator();
            for index in 0..4 {
                ui.allocate_ui_with_layout(egui::vec2(110.,92.),egui::Layout::top_down(egui::Align::Center),|ui|{
                    ui.set_width(110.);
                    let active=matches!((index,self.cad_tool()),(2,Some(Tool::Fillet))|(3,Some(Tool::Offset)));
                    let enabled=ready && (index>1 || if index==0{ids.len()>=2}else{!ids.is_empty()});
                    let hint=match index{
                        0=>"Соединить два или больше незамкнутых объектов одного типа и сечения в цепочку по общим конечным вершинам. Сохраняются свойства и связь этажей.",
                        1=>"Разбить выделенные линейные объекты на отдельные сегменты. Дуги сохраняются дугами. Один Ctrl+Z отменяет всю операцию.",
                        2=>"Сопряжение (FILLET): выберите две соседние прямые стороны или прямые участки по обе стороны существующей дуги. R = 0 — дотянуть/подрезать до острого угла, убрав эту дугу; R > 0 — скруглить или заменить её радиус. Также соединяются крайние сегменты двух разных открытых объектов: щелчок задаёт сохраняемую сторону.",
                        _=>"Параллельное смещение (OFFSET): выберите объект, затем щёлкните с нужной стороны. «Копия» сохраняет исходный объект. Enter/Esc — завершить.",
                    };
                    if button(ui,index,enabled,active).on_hover_text(hint).on_disabled_hover_text("Завершите текущую операцию, снимите блокировку исходных данных и выделите нужные объекты").clicked(){
                        match index {
                            0=>self.run_cad_command(command_line::Command::Join),
                            1=>self.run_cad_command(command_line::Command::Split),
                            2=>self.cad_begin(Tool::Fillet),
                            _=>self.cad_begin(Tool::Offset),
                        }
                    }
                    ui.label(["Объединить","Разбить","Фаска","Смещение"][index]);
                    if index==2 {
                        ui.add(mini_fem::numeric::drag(&mut self.cad_edit.radius).range(0. ..=1e6).speed(10.).prefix("R ").suffix(" мм")).on_hover_text("R = 0 — острый угол. R > 0 — радиус новой дуги, в том числе вместо существующего скругления.");
                    }else if index==3{
                        ui.add(mini_fem::numeric::drag(&mut self.cad_edit.distance).range(0.1..=1e6).speed(10.).suffix(" мм")).on_hover_text("Расстояние по нормали к исходной линии");
                        ui.checkbox(&mut self.cad_edit.copy,"Копия");
                    }
                });
            }
            ui.allocate_ui_with_layout(egui::vec2(116.,92.),egui::Layout::top_down(egui::Align::Center),|ui| {
                ui.set_width(116.);
                let enabled = ready && !ids.is_empty() && self.cad_can_remove_vertices();
                if button(ui, 7, enabled, self.cad_tool() == Some(Tool::RemoveVertices))
                    .on_hover_text("Щёлкайте по вершинам выделенных контуров. Enter/Esc — завершить.")
                    .on_disabled_hover_text("Выделите контуры с вершинами, которые можно удалить")
                    .clicked()
                {
                    self.cad_begin(Tool::RemoveVertices);
                }
                ui.label("Удалить вершины");
            });
            ui.separator();
            let areas = ids.len() >= 2 && ids.iter().all(|id| self.contours.iter().any(|c| c.id == *id && matches!(c.kind, Kind::Slab | Kind::LoadArea)));
            let pair = areas && ids.len() == 2;
            let load_trim = ids.len() == 2 && self.cad_load_slab_pair(&[*ids.first().unwrap(), *ids.last().unwrap()]).is_some();
            if !self.cad_edit.boolean_base.is_some_and(|id| ids.contains(&id)) {
                self.cad_edit.boolean_base = ids.first().copied();
            }
            for (index, op) in [BooleanOp::Union, BooleanOp::Intersection, BooleanOp::Difference, BooleanOp::Xor].into_iter().enumerate() {
                ui.allocate_ui_with_layout(egui::vec2(110.,92.),egui::Layout::top_down(egui::Align::Center),|ui|{
                    ui.set_width(110.);
                    let hint = ["Общая площадь всех выделенных областей", "Общая часть A ∩ B", "Из области A вырезается область B", "Части A и B без их пересечения"][index];
                    let enough = if load_trim { op == BooleanOp::Intersection } else if op == BooleanOp::Union { areas } else { pair };
                    let count = if op == BooleanOp::Union { "минимум две" } else { "ровно две" };
                    let hint = if op == BooleanOp::Intersection {
                        format!("{hint}. Для подрезки выделите плиту и площадную или линейную нагрузку. Используется наружная граница плиты. Ctrl+Z — отменить.")
                    } else {
                        format!("{hint}. Выделите {count} области одного типа и уровня: плиты или площадные нагрузки. Сохраняются свойства A, отверстия учитываются в геометрии. Кроме разности, свойства должны совпадать. Ctrl+Z — отменить. Дуги результата аппроксимируются отрезками.")
                    };
                    if boolean_button(ui,index,ready && enough).on_hover_text(&hint).on_disabled_hover_text(&hint).clicked() {
                        self.run_cad_command(command_line::Command::Area(op));
                    }
                    ui.label(["Объединение","Пересечение","Разность A−B","Исключение"][index]);
                    if index==2 {
                        ui.add_enabled_ui(pair && !load_trim,|ui|{
                            egui::ComboBox::from_id_salt("boolean_base").width(96.).selected_text(self.cad_edit.boolean_base.map_or_else(||"A: —".into(),|id|format!("A: №{id}"))).show_ui(ui,|ui|{
                                for id in &ids {
                                    let name=self.contours.iter().find(|c|c.id==*id).map(|c|c.name.as_str()).unwrap_or("");
                                    ui.selectable_value(&mut self.cad_edit.boolean_base,Some(*id),format!("№{id} {name}"));
                                }
                            }).response.on_hover_text("Область A сохраняет свои свойства и ID. B используется как вырезающий объект. Оба оригинала заменяются результатом.");
                        });
                    }
                });
            }
        });
    }
    fn cad_pick(
        &self,
        p: Pos2,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
        tool: Tool,
    ) -> Option<Hit> {
        let mut best = None::<(f32, f64, Hit)>;
        let locked = self.movement_locked_contours();
        for c in self.contours.iter().filter(|c| self.selectable(c)) {
            if !self.cad_shape_editable(c) || locked.contains(&c.id) {
                continue;
            }
            let curves = geometry_ops::path(c);
            let beam_path = c.is_free_beam().then(|| self.source_beam_path(c));
            let levels = if beam_path.is_some() {
                vec![0.]
            } else {
                self.source_heights(c)
            };
            for (index, curve) in curves.iter().enumerate() {
                if tool == Tool::Fillet
                    && (!matches!(curve, Curve::Line(..))
                        || self
                            .cad_edit
                            .operation
                            .as_ref()
                            .and_then(|o| o.first)
                            .is_some_and(|h| h.id == c.id && h.segment == index))
                {
                    continue;
                }
                let Ok(mut points) = curve.sample() else {
                    continue;
                };
                if matches!(
                    curve,
                    Curve::Ellipse(_) | Curve::Spline { closed: true, .. }
                ) {
                    if let Some(&first) = points.first() {
                        points.push(first);
                    }
                }
                for &z in &levels {
                    for edge in points.windows(2) {
                        let ends = if let Some(path) = &beam_path {
                            [path[index], path[index + 1]]
                        } else {
                            [edge[0], edge[1]].map(|p| [p[0], p[1], z])
                        };
                        let ends = if self.spatial.enabled {
                            let Some([lo, hi]) = self.sections.segment_interval(ends) else {
                                continue;
                            };
                            [lo, hi].map(|t| {
                                std::array::from_fn(|i| ends[0][i] + (ends[1][i] - ends[0][i]) * t)
                            })
                        } else {
                            ends
                        };
                        let [(a, da), (b, db)] = ends.map(project);
                        let v = b - a;
                        let t = if v.length_sq() > 1e-10 {
                            ((p - a).dot(v) / v.length_sq()).clamp(0., 1.)
                        } else {
                            0.
                        };
                        let at = a + v * t;
                        let distance = at.distance(p);
                        let depth = da + (db - da) * f64::from(t);
                        if distance > 9.
                            || !rect.contains(at)
                            || occlusion.is_some_and(|o| !o.visible(at, depth))
                        {
                            continue;
                        }
                        let point: [f64; 3] = std::array::from_fn(|i| {
                            ends[0][i] + (ends[1][i] - ends[0][i]) * f64::from(t)
                        });
                        let hit = Hit {
                            id: c.id,
                            segment: index,
                            point: [point[0], point[1]],
                            z: point[2],
                        };
                        if best.as_ref().is_none_or(|(d, z, _)| {
                            distance < *d - 0.5 || ((distance - *d).abs() <= 0.5 && depth < *z)
                        }) {
                            best = Some((distance, depth, hit));
                        }
                    }
                }
            }
        }
        best.map(|(_, _, hit)| hit)
    }
    fn cad_draw_preview(
        &self,
        painter: &egui::Painter,
        c: &Contour,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        ink: Color32,
    ) {
        let mut path = if c.kind == Kind::Beam {
            self.source_beam_path(c)
        } else {
            let z = self.source_heights(c)[0];
            c.points.iter().map(|p| [p[0], p[1], z]).collect()
        };
        if c.closed() && !path.is_empty() {
            path.push(path[0]);
        }
        for edge in path.windows(2) {
            let ends = [edge[0], edge[1]];
            let ends = if self.spatial.enabled {
                let Some([lo, hi]) = self.sections.segment_interval(ends) else {
                    continue;
                };
                [lo, hi]
                    .map(|t| std::array::from_fn(|i| ends[0][i] + (ends[1][i] - ends[0][i]) * t))
            } else {
                ends
            };
            painter.line_segment(
                [project(ends[0]).0, project(ends[1]).0],
                Stroke::new(2.5_f32, ink),
            );
        }
    }
    pub(super) fn cad_vertex_target(
        &self,
        pointer: Pos2,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
        mut mark: impl FnMut(Pos2),
    ) -> Option<(u64, usize, Pos2)> {
        let locked = self.movement_locked_contours();
        let mut best = None::<(f32, f64, u64, usize, Pos2)>;
        for c in self.cad_vertex_contours(&locked) {
            let points = c.handles();
            let beam = (self.spatial.enabled && c.is_free_beam()).then(|| self.source_beam_path(c));
            let levels = if self.spatial.enabled && beam.is_none() {
                self.source_heights(c)
            } else {
                vec![0.]
            };
            for (index, [x, y]) in points.into_iter().enumerate() {
                if !c.can_remove(index) {
                    continue;
                }
                for &z in &levels {
                    let xyz = beam
                        .as_ref()
                        .and_then(|path| path.get(index).copied())
                        .unwrap_or([x, y, z]);
                    if self.spatial.enabled && !self.sections.contains(xyz) {
                        continue;
                    }
                    let (pos, depth) = project(xyz);
                    if !rect.contains(pos) || occlusion.is_some_and(|o| !o.visible(pos, depth)) {
                        continue;
                    }
                    mark(pos);
                    let distance = pos.distance(pointer);
                    if distance <= 9.
                        && best.is_none_or(|(d, z, ..)| {
                            distance < d - 0.5 || ((distance - d).abs() <= 0.5 && depth > z)
                        })
                    {
                        best = Some((distance, depth, c.id, index, pos));
                    }
                }
            }
        }
        best.map(|(_, _, id, index, pos)| (id, index, pos))
    }

    pub(in super::super) fn cad_canvas(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        rect: Rect,
        pointer: Option<Pos2>,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        world: &impl Fn(Pos2, f64) -> Option<Point>,
        occlusion: Option<&spatial_results::Occlusion>,
    ) {
        let Some(op) = self.cad_edit.operation.clone() else {
            return;
        };
        response.context_menu(|ui| {
            if ui.button("Завершить операцию").clicked() {
                self.command_log("Команда завершена");
                self.cad_edit.operation = None;
                ui.close();
            }
        });
        if self.cad_edit.operation.is_none() {
            return;
        }
        let Some(pointer) = pointer.filter(|p| rect.contains(*p)) else {
            return;
        };
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        let painter = ui.painter().with_clip_rect(rect);
        if op.tool == Tool::RemoveVertices {
            let color = Color32::from_rgb(255, 175, 65);
            let hit = self.cad_vertex_target(pointer, rect, project, occlusion, |pos| {
                painter.rect_stroke(
                    Rect::from_center_size(pos, Vec2::splat(8.)),
                    0.,
                    Stroke::new(1.5_f32, color),
                    egui::StrokeKind::Inside,
                );
            });
            if let Some((id, index, pos)) = hit {
                painter.circle_stroke(pos, 8., Stroke::new(2_f32, color));
                if response.clicked_by(egui::PointerButton::Primary) {
                    if let Err(error) = self.cad_remove_vertex(id, index) {
                        self.status = error;
                    }
                    self.command_log(self.status.clone());
                }
            }
            return;
        }
        let hover = self.cad_pick(pointer, rect, project, occlusion, op.tool);
        let mut message = match (op.tool, op.first) {
            (Tool::Fillet, None) => "Выберите первый прямой сегмент",
            (Tool::Fillet, Some(_)) => "Выберите второй прямой сегмент",
            (Tool::Offset, None) => "Выберите объект",
            (Tool::Offset, Some(_)) => "Укажите сторону смещения",
            (Tool::RemoveVertices, _) => unreachable!(),
        }
        .to_string();
        let mut offset = None;
        if let Some(first) = op.first {
            if let Some(source) = self.contours.iter().find(|c| c.id == first.id) {
                self.cad_draw_preview(&painter, source, project, Color32::from_rgb(255, 190, 70));
                if op.tool == Tool::Offset {
                    if let Some(p) = world(pointer, first.z) {
                        let curves = geometry_ops::path(source);
                        if let Some(curve) = curves.get(first.segment) {
                            if let Ok(mut points) = curve.sample() {
                                if matches!(
                                    curve,
                                    Curve::Ellipse(_) | Curve::Spline { closed: true, .. }
                                ) {
                                    if let Some(&first) = points.first() {
                                        points.push(first);
                                    }
                                }
                                let mut edges = points.windows(2).collect::<Vec<_>>();
                                edges.sort_by(|a, b| {
                                    let d = |s: &[Point]| {
                                        (first.point[0] - (s[0][0] + s[1][0]) * 0.5)
                                            .hypot(first.point[1] - (s[0][1] + s[1][1]) * 0.5)
                                    };
                                    d(a).total_cmp(&d(b))
                                });
                                if let Some(e) = edges.first() {
                                    let cross = (e[1][0] - e[0][0]) * (p[1] - first.point[1])
                                        - (e[1][1] - e[0][1]) * (p[0] - first.point[0]);
                                    if cross.abs() > 1e-6 {
                                        offset = Some(self.cad_edit.distance * cross.signum());
                                    }
                                }
                            }
                        }
                        if let Some(d) = offset {
                            match geometry_ops::offset(source, d) {
                                Ok(preview) => self.cad_draw_preview(
                                    &painter,
                                    &preview,
                                    project,
                                    Color32::from_rgb(75, 240, 210),
                                ),
                                Err(e) => message = e,
                            }
                        }
                    }
                } else if let Some(second) =
                    hover.filter(|h| h.id != first.id || h.segment != first.segment)
                {
                    match self.cad_fillet_pair(first, second) {
                        Ok(changes) => {
                            if let Some((_, _, c)) =
                                changes.iter().find(|(id, _, _)| *id == first.id)
                            {
                                self.cad_draw_preview(
                                    &painter,
                                    c,
                                    project,
                                    Color32::from_rgb(75, 240, 210),
                                );
                            }
                        }
                        Err(e) => message = e,
                    }
                }
            } else {
                message = "Исходный объект удалён. Esc — отмена".into();
            }
        }
        if let Some(hit) = hover {
            if let Some(c) = self.contours.iter().find(|c| c.id == hit.id) {
                self.cad_draw_preview(&painter, c, project, Color32::from_rgb(90, 195, 255));
            }
        }
        painter.text(
            pointer + egui::vec2(15., 18.),
            egui::Align2::LEFT_TOP,
            &message,
            egui::FontId::proportional(13.),
            Color32::from_rgb(255, 205, 110),
        );
        if response.clicked_by(egui::PointerButton::Primary) {
            if let Some(first) = op.first {
                let result = match op.tool {
                    Tool::Fillet => hover
                        .ok_or_else(|| "Выберите второй объект".to_string())
                        .and_then(|h| self.cad_apply_fillet(first, h)),
                    Tool::Offset => offset
                        .ok_or_else(|| "Укажите сторону смещения".to_string())
                        .and_then(|d| self.cad_apply_offset(first, d)),
                    Tool::RemoveVertices => unreachable!(),
                };
                match result {
                    Ok(()) => {
                        self.command_log(self.status.clone());
                        if op.tool == Tool::Offset {
                            self.cad_edit.operation = Some(Operation {
                                tool: Tool::Offset,
                                first: None,
                            });
                            self.status =
                                "Смещение: выберите следующий объект или нажмите Enter".into();
                        } else {
                            self.cad_edit.operation = None;
                        }
                    }
                    Err(e) => {
                        self.command_log(&e);
                        self.status = e;
                    }
                }
            } else if let Some(hit) = hover {
                self.select_only(Some(hit.id));
                if let Some(op) = &mut self.cad_edit.operation {
                    op.first = Some(hit);
                }
                self.status = match op.tool {
                    Tool::Fillet => "Фаска: выберите второй прямой сегмент",
                    Tool::Offset => "Смещение: укажите сторону",
                    Tool::RemoveVertices => unreachable!(),
                }
                .into();
                self.command_log(self.status.clone());
            }
        }
    }
}
