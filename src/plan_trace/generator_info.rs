//! Read-only inspection of graph payloads. Never applies physical objects.
use super::*;
pub(super) struct Inspection {
    pub summary: String,
    headers: Vec<&'static str>,
    rows: Vec<Vec<String>>,
    total: usize,
}
impl Data {
    pub(super) fn inspect_input(
        &self,
        id: u64,
        underlays: &[underlay::Underlay],
        building: &building::Building,
    ) -> Result<Inspection, String> {
        let resolved = self.resolved_parameters(underlays)?;
        if resolved != *self {
            return resolved.inspect_input(id, underlays, building);
        }
        let n = self
            .input(id, 0)
            .map_err(|_| "Подключите выход любого узла к входу «Данные»".to_owned())?;
        let edge = self
            .edges
            .iter()
            .find(|e| e.to == id && e.input == 0)
            .ok_or("Подключите данные")?;
        if !matches!(
            self.output_type(n.id, edge.output),
            Some(DataType::Elements | DataType::WallElements | DataType::Grid | DataType::Levels)
        ) && !matches!(n.kind, NodeKind::DxfImport | NodeKind::LayerFilter)
        {
            let v = self.payload(n.id, edge.output, underlays)?;
            if let Value::Lines(paths) = v {
                return Ok(lines_inspection(paths));
            }
            return Ok(Inspection {
                summary: v.summary(),
                headers: vec!["Индекс", "Значение"],
                rows: v.rows(),
                total: v.len(),
            });
        }
        let mut rows = vec![];
        let headers;
        let total;
        let summary;
        match n.kind {
            NodeKind::Grid => {
                headers = vec!["№", "X, мм", "Y, мм"];
                total = (n.nx + 1) * (n.ny + 1);
                for j in 0..=n.ny {
                    for i in 0..=n.nx {
                        if rows.len() < 200 {
                            rows.push(vec![
                                (j * (n.nx + 1) + i + 1).to_string(),
                                format!("{:.3}", n.origin[0] + i as f64 * n.dx),
                                format!("{:.3}", n.origin[1] + j as f64 * n.dy),
                            ]);
                        }
                    }
                }
                summary = format!("Сетка\nУзлов: {total} · ячеек: {}", n.nx * n.ny);
            }
            NodeKind::Levels => {
                headers = vec!["Уровень", "Z, мм"];
                let levels = (0..n.below)
                    .rev()
                    .map(|i| (-(i as isize) - 1, -(i as f64 + 1.) * n.basement_height))
                    .chain((0..=n.above).map(|i| (i as isize, i as f64 * n.height)));
                for (level, z) in levels {
                    rows.push(vec![level.to_string(), format!("{z:.3}")]);
                }
                total = rows.len();
                summary = format!("Этажи\nОтметок: {total}");
            }
            NodeKind::DxfImport | NodeKind::LayerFilter => {
                let paths = self.dxf_geometry(n.id, underlays)?;
                total = paths.len();
                let layers = paths
                    .iter()
                    .map(|p| &p.layer)
                    .collect::<BTreeSet<_>>()
                    .len();
                headers = vec!["Индекс", "Слой", "Вершин", "Замкнуто", "Первая точка, мм"];
                for (i, p) in paths.iter().take(200).enumerate() {
                    rows.push(vec![
                        i.to_string(),
                        p.layer.clone(),
                        p.points.len().to_string(),
                        if p.closed { "Да" } else { "Нет" }.into(),
                        format!("{:.3}; {:.3}", p.points[0][0], p.points[0][1]),
                    ]);
                }
                summary = format!("Геометрия\nЛиний: {total} · слоёв: {layers}");
            }
            NodeKind::InfoPanel => {
                return Err("Информационная панель не создаёт выходных данных".into())
            }
            _ => {
                let mut graph = self.clone();
                if n.kind != NodeKind::Output {
                    let output = graph
                        .nodes
                        .iter()
                        .find(|n| n.kind == NodeKind::Output)
                        .ok_or("Нет узла модели")?
                        .id;
                    graph.edges.retain(|e| e.to != output);
                    graph.edges.push(Edge {
                        output: 0,
                        from: n.id,
                        to: output,
                        input: 0,
                    });
                }
                let draft = graph.evaluate_with(underlays, building)?;
                total = draft.specs.len();
                headers = vec![
                    "№",
                    "Тип",
                    "Узел",
                    "Отметка, мм",
                    "Вершин",
                    "Сечение, мм",
                    "Угол, град",
                ];
                for (i, s) in draft.specs.iter().enumerate().take(200) {
                    rows.push(vec![
                        (i + 1).to_string(),
                        s.kind.label().into(),
                        s.node.to_string(),
                        format!("{:.3}", s.z),
                        s.points.len().to_string(),
                        s.section_shape.as_ref().map_or("—".into(), |shape| {
                            let (w, h) = shape.dimensions();
                            format!("Прямоугольник {w:.3} × {h:.3}")
                        }),
                        if s.kind == Kind::Column {
                            format!("{:.3}", s.angle.to_degrees())
                        } else {
                            "—".into()
                        },
                    ]);
                }
                summary = format!(
                    "Элементы\nОбъектов: {total} · отметок: {}",
                    draft.floors.len()
                );
            }
        }
        Ok(Inspection {
            summary,
            headers,
            rows,
            total,
        })
    }
}
pub(super) fn show(ui: &mut egui::Ui, result: &Result<Inspection, String>) {
    match result {
        Err(e) => {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
        Ok(data) => {
            ui.label(&data.summary);
            if data.rows.len() < data.total {
                ui.small(format!(
                    "Первые {} из {} строк",
                    data.rows.len(),
                    data.total
                ));
            }
            egui::ScrollArea::both().max_height(420.).show(ui, |ui| {
                egui::Grid::new("generator_info_table")
                    .striped(true)
                    .show(ui, |ui| {
                        for h in &data.headers {
                            ui.strong(*h);
                        }
                        ui.end_row();
                        for row in &data.rows {
                            for value in row {
                                ui.label(value);
                            }
                            ui.end_row();
                        }
                    });
            });
        }
    }
}

fn lines_inspection(paths: Vec<DxfGeometry>) -> Inspection {
    Inspection {
        summary: format!("Геометрия\nЛиний: {}", paths.len()),
        headers: vec!["Индекс", "Слой", "Вершин", "Замкнуто"],
        total: paths.len(),
        rows: paths
            .iter()
            .take(200)
            .enumerate()
            .map(|(i, p)| {
                vec![
                    i.to_string(),
                    p.layer.clone(),
                    p.points.len().to_string(),
                    if p.closed { "Да" } else { "Нет" }.into(),
                ]
            })
            .collect(),
    }
}
