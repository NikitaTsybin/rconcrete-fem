//! Horizontal cut along the physical joints of the solved model.
use super::*;
use crate::plan_trace::{
    building_mesh::WELD_TOLERANCE_MM as EPS,
    fem::{self, shell::element_actions},
};
use element_actions::PhysicalElement;

pub(super) fn geometry(
    all: &[Contour],
    heights: &mut BTreeMap<u64, Vec<f64>>,
    z: f64,
) -> Result<Vec<Contour>, String> {
    let mut retained = Vec::new();
    let mut included = std::collections::BTreeSet::new();
    for c in all.iter().filter(|c| c.parent.is_none()) {
        let h = heights.get_mut(&c.id).ok_or("Нет отметки объекта")?;
        let low = h[0];
        let high = *h.last().unwrap();
        if low > z + EPS {
            continue;
        }
        if matches!(c.kind, Kind::Beam | Kind::Support | Kind::Column) && high > z + EPS {
            if low >= z - EPS {
                continue;
            }
            if c.kind == Kind::Beam {
                return Err(format!(
                    "Наклонная балка {} пересекает плоскость. Разделите её на отметке подрезки",
                    c.id
                ));
            }
            *h.last_mut().unwrap() = z;
        }
        included.insert(c.id);
    }
    retained.extend(
        all.iter()
            .filter(|c| included.contains(&c.parent.unwrap_or(c.id)))
            .cloned(),
    );
    Ok(retained)
}

fn node_sides(
    xyz: &[[f64; 3]],
    nodes: &[usize],
    z: f64,
    id: impl FnOnce() -> String,
) -> Result<bool, String> {
    let below = nodes.iter().any(|&n| xyz[n][2] < z - EPS);
    let above = nodes.iter().any(|&n| xyz[n][2] > z + EPS);
    if above && below {
        Err(format!(
            "{} пересекает плоскость подрезки внутри КЭ. Выберите отметку существующего стыка",
            id()
        ))
    } else {
        Ok(above)
    }
}

impl App {
    pub(super) fn plaxis_cut_controls(&mut self, ui: &mut egui::Ui) {
        if !self.building.enabled || self.building.floors.len() < 2 {
            self.plaxis_cut_floor = None;
            return;
        }
        let label = |floor: &super::super::building::Floor| {
            format!("{} · {:.3} м", floor.name, floor.elevation_mm / 1000.)
        };
        let selected = self
            .plaxis_cut_floor
            .and_then(|id| self.building.floors.iter().find(|f| f.id == id));
        if selected.is_none() {
            self.plaxis_cut_floor = None;
        }
        ui.label("Подрезка PLAXIS по отметке этажа");
        egui::ComboBox::from_id_salt("plaxis_cut_level")
            .selected_text(selected.map_or_else(|| "Весь каркас".into(), label))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.plaxis_cut_floor, None, "Весь каркас");
                let mut floors = self.building.floors.iter().collect::<Vec<_>>();
                floors.sort_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm));
                for floor in floors {
                    ui.selectable_value(&mut self.plaxis_cut_floor, Some(floor.id), label(floor));
                }
            });
        if self.plaxis_cut_floor.is_some() {
            ui.weak("Перекрытие на отметке включается. Усилия верхней части берутся из расчёта для выбранных нагрузок.");
            if ui.button("Проверить подрезку").clicked() {
                self.status = match self.plaxis_cut_level().and_then(|z| {
                    let z = z.ok_or("Выберите отметку подрезки")?;
                    let actions = self.plaxis_cut_actions(z, &self.view_weights()?)?;
                    Ok(caption(z, &actions))
                }) {
                    Ok(message) | Err(message) => message,
                };
            }
        }
    }

    pub(super) fn plaxis_cut_level(&self) -> Result<Option<f64>, String> {
        self.plaxis_cut_floor
            .map(|id| {
                self.building
                    .floors
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| f.elevation_mm)
                    .filter(|z| self.building.enabled && z.is_finite())
                    .ok_or_else(|| "Не найдена отметка подрезки PLAXIS".into())
            })
            .transpose()
    }

    pub(super) fn plaxis_static_solution(
        &self,
        weights: &[(u64, f64)],
    ) -> Result<(&crate::plan_trace::meshing::Mesh, &fem::Results), String> {
        let mesh = self
            .fe_mesh
            .as_ref()
            .ok_or("Постройте КЭ-сетку всего каркаса")?;
        if self.mesh_scope.is_some() || mesh.building.is_none() {
            return Err("Для переноса усилий нужна пространственная сетка всего каркаса".into());
        }
        let analysis = self
            .analysis
            .as_ref()
            .ok_or("Выполните расчёт всего каркаса")?;
        let key = self.analysis_key();
        if self.mesh_job.is_some()
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
            || !self
                .analysis_input
                .as_ref()
                .is_some_and(|input| input.same_static_input(&key))
        {
            return Err(
                "Для переноса усилий нужны актуальные результаты расчёта всего каркаса".into(),
            );
        }
        if analysis.nonlinear.is_some() {
            return Err("Для переноса усилий выполните линейный расчёт".into());
        }
        for &(id, weight) in weights {
            if weight != 0.
                && !analysis
                    .cases
                    .iter()
                    .any(|c| c.id == id && c.shell.is_some())
            {
                return Err(format!("Нет пространственных результатов загружения {id}"));
            }
        }
        Ok((mesh, analysis))
    }

    pub(super) fn plaxis_cut_actions(
        &self,
        z: f64,
        weights: &[(u64, f64)],
    ) -> Result<BTreeMap<[i64; 3], PointAction>, String> {
        let (mesh, analysis) = self.plaxis_static_solution(weights)?;
        let sources = mesh.calculation_sources(&self.contours)?;
        let data = mesh.building.as_ref().unwrap();
        for station in &data.rigid_links {
            let elevations = std::iter::once(&station.master)
                .chain(&station.slaves)
                .map(|a| a.xyz[2]);
            if elevations.clone().any(|v| v <= z + EPS)
                && elevations.into_iter().any(|v| v >= z - EPS)
            {
                return Err(format!(
                    "Ручная жёсткая связь {} проходит через подрезку PLAXIS",
                    station.contour
                ));
            }
        }
        self.with_numbering_scene(|scene| {
            let mut retained = vec![false; scene.xyz.len()];
            let mut upper = Vec::new();
            for (index, surface) in scene.surfaces.iter().enumerate() {
                if node_sides(&scene.xyz, &surface.nodes, z, || {
                    surface.support.map_or_else(
                        || format!("Пластина КЭ {}", index + 1),
                        |id| format!("Стена {id}"),
                    )
                })? {
                    upper.push((PhysicalElement::Surface(index), surface.nodes.as_slice()));
                } else {
                    for &n in &surface.nodes {
                        retained[n] = true;
                    }
                }
            }
            for (index, beam) in scene.beams.iter().enumerate() {
                if node_sides(&scene.xyz, &beam.nodes, z, || {
                    format!("Стержень {}", beam.id)
                })? {
                    upper.push((PhysicalElement::Beam(index), beam.nodes.as_slice()));
                } else {
                    for n in beam.nodes {
                        retained[n] = true;
                    }
                }
            }
            if upper.is_empty() {
                return Err("Выше выбранной отметки нет расчётных элементов".into());
            }
            let at_plane = |n: usize| (scene.xyz[n][2] - z).abs() <= EPS;
            // Auto-generated rigid bodies are horizontal. The direct export
            // keeps the full body's geometry at the interface.
            if (self.support_height.rigid_columns
                || sources.iter().any(|c| c.placement.wall_rigid_zones))
                && upper
                    .iter()
                    .any(|(_, ns)| ns.iter().any(|&n| at_plane(n) && !retained[n]))
            {
                let bodies =
                    crate::plan_trace::columns::rigid(&sources, &self.support_height, mesh, scene);
                let mut connected = true;
                while connected {
                    connected = false;
                    for body in bodies.iter().filter(|b| at_plane(b.master)) {
                        if retained[body.master] || body.nodes.iter().any(|&n| retained[n]) {
                            for n in std::iter::once(body.master).chain(body.nodes.iter().copied())
                            {
                                connected |= !retained[n];
                                retained[n] = true;
                            }
                        }
                    }
                }
            }
            let mut points = BTreeMap::new();
            let mut has_joint = false;
            for (element, nodes) in upper {
                let shared = |n| at_plane(n) && retained[n];
                if !nodes.iter().copied().any(shared) {
                    continue;
                }
                has_joint = true;
                for action in element_actions::nodal_actions(
                    mesh,
                    scene,
                    &sources,
                    &self.load_cases,
                    &self.materials,
                    self.element_type,
                    &self.support_height,
                    self.gravity,
                    self.mesh_built_size,
                    &analysis.cases,
                    None,
                    weights,
                    element,
                )? {
                    if shared(action.node) {
                        // The recovered element vector acts ON the removed
                        // part. Its opposite acts on the retained part.
                        add_point_action(
                            &mut points,
                            scene.xyz[action.node],
                            action.force_kn.map(|v| -v),
                            action.moment_knm.map(|v| -v),
                        )?;
                    }
                }
            }
            if !has_joint {
                return Err("На выбранной отметке нет общих узлов верхней и нижней частей".into());
            }
            points.retain(|_, p| nonzero(p.force) || nonzero(p.moment));
            Ok(points)
        })?
    }
}

pub(super) fn caption(z: f64, actions: &BTreeMap<[i64; 3], PointAction>) -> String {
    let mut f = [0.; 3];
    let mut m = [0.; 3];
    for p in actions.values() {
        let [x, y, h] = p.xyz.map(|v| v / 1000.);
        let [fx, fy, fz] = p.force;
        let arm = [y * fz - h * fy, h * fx - x * fz, x * fy - y * fx];
        for i in 0..3 {
            f[i] += p.force[i];
            m[i] += p.moment[i] + arm[i];
        }
    }
    let [fx, fy, fz] = f;
    let [mx, my, mz] = m;
    format!(
        "Подрезка Z={:.3} м · {} точек · F=({fx:.2}; {fy:.2}; {fz:.2}) кН · M₀=({mx:.2}; {my:.2}; {mz:.2}) кН·м",
        z / 1000., actions.len()
    )
}
