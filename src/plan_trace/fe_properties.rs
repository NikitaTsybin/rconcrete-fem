//! Inspection of physical FEs; the small force viewer owns its camera and data.
use super::fem_ui::{analysis_load_controls, AnalysisLoadSource};
use super::*;
use crate::plan_trace::{
    fem::{
        self,
        shell::{
            self,
            element_actions::{self, NodalAction, PhysicalElement},
        },
    },
    load_combinations::Variant,
    loads::ForceUnits,
};
use std::collections::BTreeSet;

pub(super) struct State {
    pub open: bool,
    forces_open: bool,
    generation: Option<u64>,
    source: Option<AnalysisLoadSource>,
    variant: Variant,
    units: ForceUnits,
    focus: usize,
    lookup: Option<(Vec<u64>, Lookup)>,
    own_scene: std::cell::RefCell<Option<(Vec<u64>, shell::Scene)>>,
    snapshot: Option<(SnapshotKey, Result<Snapshot, String>)>,
    table: Option<(
        SnapshotKey,
        Vec<PhysicalElement>,
        Result<Vec<ForceRow>, String>,
    )>,
    beam_view: bool,
    components: [bool; 6],
    node_numbers: bool,
    camera: Camera3d,
}
impl Default for State {
    fn default() -> Self {
        Self {
            open: false,
            forces_open: false,
            generation: None,
            source: None,
            variant: Variant::Design,
            units: ForceUnits::KiloNewton,
            focus: 0,
            lookup: None,
            own_scene: Default::default(),
            snapshot: None,
            table: None,
            beam_view: false,
            components: [false, false, true, false, false, false],
            node_numbers: true,
            camera: Camera3d::default(),
        }
    }
}
#[derive(Default)]
struct Lookup {
    display: Vec<Option<usize>>,
    surfaces: usize,
    beams: usize,
}
impl Lookup {
    fn new(scene: &shell::Scene, display_count: usize) -> Self {
        let mut display = vec![None; display_count];
        for (i, surface) in scene.surfaces.iter().enumerate() {
            for &d in &surface.display {
                if let Some(slot) = display.get_mut(d) {
                    *slot = Some(i);
                }
            }
        }
        Self {
            display,
            surfaces: scene.surfaces.len(),
            beams: scene.beams.len(),
        }
    }
    fn selection(&self, items: &BTreeSet<(u8, usize)>) -> Vec<PhysicalElement> {
        items
            .iter()
            .filter_map(|&(kind, i)| match kind {
                0 => self.display.get(i).copied().flatten().map(|i| (0, i)),
                1 if i < self.beams => Some((1, i)),
                2 if i < self.surfaces => Some((0, i)),
                _ => None,
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|(kind, i)| {
                if kind == 0 {
                    PhysicalElement::Surface(i)
                } else {
                    PhysicalElement::Beam(i)
                }
            })
            .collect()
    }
    fn number(&self, element: PhysicalElement) -> usize {
        match element {
            PhysicalElement::Surface(i) => i + 1,
            PhysicalElement::Beam(i) => self.surfaces + i + 1,
        }
    }
}
#[derive(Clone, PartialEq)]
struct SnapshotKey {
    actions: bool,
    geometry: Vec<u64>,
    results: u64,
    analysis: usize,
    element: PhysicalElement,
    weights: Vec<(u64, f64)>,
    kind: fem::ElementType,
    theory: fem::beam::Theory,
    gravity: u64,
}
struct ForceRow {
    number: usize,
    section: Option<usize>,
    values: Vec<f64>,
}

#[cfg(test)]
#[test]
fn agreed_force_table_is_independent_of_element_in_plane_axes_and_normal_sign() {
    let mut force = shell::SurfaceForces {
        nodes: vec![0, 1, 2],
        support: None,
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        material: Default::default(),
        area: 1.,
        membrane: [10., 20., 3.],
        moments: [4., 8., 2.],
        shears: [5., 7.],
    };
    let expected = agreed_forces(&force);
    // Ninety-degree in-plane rotation of the same physical force tensors.
    force.axes = [[0., 1., 0.], [-1., 0., 0.], [0., 0., 1.]];
    force.membrane = [20., 10., -3.];
    force.moments = [8., 4., -2.];
    force.shears = [7., -5.];
    assert_eq!(agreed_forces(&force), expected);
    // Reversing the FE normal changes bending/shear signs in the local output.
    force.axes = [[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]];
    force.membrane = [10., 20., -3.];
    force.moments = [-4., -8., 2.];
    force.shears = [-5., 7.];
    assert_eq!(agreed_forces(&force), expected);
}

fn agreed_axes(local: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |a: [f64; 3]| {
        let norm = dot(a, a).sqrt();
        a.map(|v| v / norm)
    };
    let mut n = local[2];
    if n[2].abs() < 1e-7 {
        let y = [0., 0., 1.];
        let mut x = unit(cross(y, n));
        if x[0] < -1e-10 || x[0].abs() <= 1e-10 && x[1] < 0. {
            x = x.map(|v| -v);
            n = n.map(|v| -v);
        }
        [x, y, n]
    } else {
        if n[2] < 0. {
            n = n.map(|v| -v);
        }
        let x = unit([1. - n[0] * n[0], -n[0] * n[1], -n[0] * n[2]]);
        [x, cross(n, x), n]
    }
}

fn agreed_forces(force: &shell::SurfaceForces) -> [f64; 8] {
    let axes = agreed_axes(force.axes);
    let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let r: [[f64; 2]; 2] =
        std::array::from_fn(|i| std::array::from_fn(|j| dot(axes[i], force.axes[j])));
    let sign = dot(axes[2], force.axes[2]).signum();
    let tensor = |t: [f64; 3]| {
        let value = |a: usize, b: usize| {
            r[a][0] * r[b][0] * t[0]
                + r[a][1] * r[b][1] * t[1]
                + (r[a][0] * r[b][1] + r[a][1] * r[b][0]) * t[2]
        };
        [value(0, 0), value(1, 1), value(0, 1)]
    };
    let n = tensor(force.membrane);
    let m = tensor(force.moments).map(|v| sign * v);
    let q: [f64; 2] =
        std::array::from_fn(|i| sign * (r[i][0] * force.shears[0] + r[i][1] * force.shears[1]));
    [n[0], n[1], n[2], m[0], m[1], m[2], q[0], q[1]]
}
struct Snapshot {
    number: usize,
    label: String,
    source: String,
    section: String,
    material: String,
    dimensions: String,
    elastic: String,
    nodes: Vec<(usize, [f64; 3])>,
    values: Vec<(String, f64, bool)>, // label, value, moment (rather than force)
    axes: Option<[[f64; 3]; 3]>,
    actions: Option<Result<Vec<NodalAction>, String>>,
}
#[derive(Clone, Copy)]
struct Camera3d {
    yaw: f64,
    pitch: f64,
    zoom: f64,
    pan: egui::Vec2,
}
impl Default for Camera3d {
    fn default() -> Self {
        Self {
            yaw: -0.65,
            pitch: -0.65,
            zoom: 1.,
            pan: egui::Vec2::ZERO,
        }
    }
}
fn result_components<'a>(
    analysis: &'a fem::Results,
    weights: &[(u64, f64)],
) -> Result<Vec<(&'a fem::CaseResult, f64)>, String> {
    let mut out = Vec::new();
    let mut total = 0.;
    for &(id, weight) in weights {
        if !weight.is_finite() {
            return Err("Некорректный вес загружения".into());
        }
        if weight == 0. {
            continue;
        }
        let case = analysis
            .cases
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("Нет результатов загружения {id}; выполните расчёт"))?;
        total += weight;
        out.push((case, weight));
    }
    if let Some(base) = &analysis.nonlinear {
        if total != 1. {
            out.push((&base.offset, 1. - total));
        }
    }
    Ok(out)
}
impl State {
    fn generation(&mut self, generation: u64) {
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            self.lookup = None;
            self.own_scene.get_mut().take();
            self.snapshot = None;
            self.focus = 0;
        }
    }
}
pub(super) fn surface_area_m2(scene: &shell::Scene, surface: &shell::Surface) -> f64 {
    surface
        .nodes
        .get(1..)
        .unwrap_or(&[])
        .windows(2)
        .map(|pair| {
            let origin = scene.xyz[surface.nodes[0]];
            let a = scene.xyz[pair[0]];
            let b = scene.xyz[pair[1]];
            let u = std::array::from_fn::<_, 3, _>(|k| a[k] - origin[k]);
            let v = std::array::from_fn::<_, 3, _>(|k| b[k] - origin[k]);
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            0.5 * cross.iter().map(|v| v * v).sum::<f64>().sqrt()
        })
        .sum::<f64>()
        * 1e-6
}
pub(super) fn distance_mm(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
}

impl App {
    pub(super) fn properties_window_active(&self) -> bool {
        self.properties.open || self.fe_properties.open
    }
    pub(super) fn open_properties_window(&mut self) {
        self.properties.follow_selection();
        self.fe_selection.refresh(self.mesh_generation);
        if !self.fe_selection.items.is_empty() {
            if !self.fe_properties.open {
                self.fe_properties.units = self.load_units;
            }
            self.properties.open = false;
            self.fe_properties.open = true;
        } else {
            self.properties.open = true;
        }
    }
    pub(super) fn toggle_properties_window(&mut self) {
        self.properties.follow_selection();
        if self.properties.open {
            self.properties.open = false;
            return;
        }
        self.fe_selection.refresh(self.mesh_generation);
        if !self.fe_selection.items.is_empty() {
            if self.fe_properties.open {
                self.fe_properties.open = false;
            } else {
                self.open_properties_window();
            }
        } else {
            self.properties.open = true;
        }
    }
    pub(super) fn fe_scene_key(&self) -> Vec<u64> {
        let s = &self.support_height;
        vec![
            self.mesh_generation,
            self.stiffness_sources.revision,
            self.building_sync.revision,
            s.enabled as u64,
            s.direction as u64,
            s.height_mm.to_bits(),
            s.rigid_columns as u64,
            s.automatic_building_bottom as u64,
            s.automatic_building_top as u64,
            s.building_bottom_mask as u64,
            s.building_top_mask as u64,
        ]
    }
    fn with_fe_scene<T>(
        &self,
        state: &State,
        key: &[u64],
        use_scene: impl FnOnce(&shell::Scene) -> T,
    ) -> Result<T, String> {
        let mesh = self.fe_mesh.as_ref().ok_or("Постройте КЭ-сетку")?;
        if let Some((generation, settings, contours, true, scene)) = &self.spatial.cache {
            if *generation == self.mesh_generation
                && settings == &self.support_height
                && contours == &self.contours
            {
                state.own_scene.borrow_mut().take();
                return Ok(use_scene(scene));
            }
        }
        let mut cached = state.own_scene.borrow_mut();
        if cached.as_ref().is_none_or(|(old, _)| old != key) {
            let cells = fem::prepare_cells(
                mesh,
                &self.contours,
                &self.materials,
                self.mesh_built_size,
                self.gravity,
            )?;
            let materials = cells.iter().map(|c| c.material).collect::<Vec<_>>();
            let scene = shell::scene(
                mesh,
                &materials,
                &self.support_height,
                self.mesh_built_size,
                &self.meshed_contours(),
            )?;
            *cached = Some((key.to_vec(), scene));
        }
        Ok(use_scene(&cached.as_ref().unwrap().1))
    }
    pub(super) fn with_numbering_scene<T>(
        &self,
        use_scene: impl FnOnce(&shell::Scene) -> T,
    ) -> Result<T, String> {
        self.with_fe_scene(&self.fe_properties, &self.fe_scene_key(), use_scene)
    }
    pub(super) fn clear_fe_scene_cache(&mut self) {
        self.fe_properties.own_scene.get_mut().take();
    }
    fn fe_snapshot(
        &self,
        scene: &shell::Scene,
        element: PhysicalElement,
        weights: &[(u64, f64)],
        include_actions: bool,
    ) -> Result<Snapshot, String> {
        let mesh = self.fe_mesh.as_ref().ok_or("Постройте КЭ-сетку")?;
        let (number, label, owner, ids, dimensions, fallback) = match element {
            PhysicalElement::Surface(i) => {
                let surface = scene.surfaces.get(i).ok_or("КЭ больше нет в сетке")?;
                let owner = surface
                    .support
                    .or_else(|| {
                        mesh.building.as_ref().and_then(|data| {
                            surface
                                .display
                                .first()
                                .and_then(|&d| data.element_slabs.get(d))
                                .copied()
                        })
                    })
                    .or_else(|| {
                        use mini_fem::geo::{Area, Contains};
                        let center = mini_fem::geo::Point::new(
                            surface.nodes.iter().map(|&n| scene.xyz[n][0]).sum::<f64>()
                                / surface.nodes.len().max(1) as f64,
                            surface.nodes.iter().map(|&n| scene.xyz[n][1]).sum::<f64>()
                                / surface.nodes.len().max(1) as f64,
                        );
                        self.contours
                            .iter()
                            .filter(|c| c.kind == Kind::Slab)
                            .filter_map(|c| {
                                let area = model::slab_material(
                                    c,
                                    self.contours
                                        .iter()
                                        .filter(|h| h.active_hole() && h.parent == Some(c.id)),
                                );
                                area.contains(&center)
                                    .then_some((c.id, area.unsigned_area()))
                            })
                            .min_by(|(a, area_a), (b, area_b)| {
                                area_a.total_cmp(area_b).then_with(|| b.cmp(a))
                            })
                            .map(|(id, _)| id)
                    });
                let area = surface_area_m2(scene, surface);
                let formulation = match (self.element_type, surface.nodes.len()) {
                    (fem::ElementType::Kirchhoff, 4) => "DKQ",
                    (fem::ElementType::Kirchhoff, _) => "DKT",
                    (fem::ElementType::MindlinCr, _) => "Mindlin P2/CR",
                    (_, 4) => "MITC4",
                    _ => "MITC3",
                };
                (
                    i + 1,
                    format!("Оболочка · {formulation} · {} узла", surface.nodes.len()),
                    owner,
                    surface.nodes.clone(),
                    format!("Площадь: {area:.6} м²"),
                    surface.material,
                )
            }
            PhysicalElement::Beam(i) => {
                let beam = scene.beams.get(i).ok_or("КЭ больше нет в сетке")?;
                let [a, b] = beam.nodes.map(|n| scene.xyz[n]);
                let length = distance_mm(a, b) / 1000.;
                (
                    scene.surfaces.len() + i + 1,
                    format!("Стержень · {}", self.support_height.beam_theory.label()),
                    Some(beam.id),
                    beam.nodes.to_vec(),
                    format!("Длина: {length:.6} м"),
                    beam.section.material,
                )
            }
        };
        let entry = owner.and_then(|id| {
            self.stiffnesses
                .resolved_entry_for(id, self.stiffness_variant)
        });
        let material = entry.as_ref().map_or(fallback, |entry| entry.material);
        let source = owner.map_or_else(
            || "Не определён".into(),
            |id| {
                self.contours.iter().find(|c| c.id == id).map_or_else(
                    || format!("ID {id}"),
                    |c| format!("{} · ID {id}", c.display_name()),
                )
            },
        );
        let section = owner
            .and_then(|id| self.stiffnesses.assignments.get(&id))
            .map_or_else(
                || "—".into(),
                |id| {
                    format!(
                        "{} · ID {id}",
                        entry.as_ref().map_or("", |e| e.name.as_str())
                    )
                },
            );
        let named_material = owner
            .and_then(|id| self.stiffnesses.material_id(id))
            .map_or_else(
                || "—".into(),
                |id| {
                    format!(
                        "{} · ID {id}",
                        self.stiffnesses
                            .elastic
                            .get(&id)
                            .map_or("", |e| e.name.as_str())
                    )
                },
            );
        let section_dimensions = match element {
            PhysicalElement::Surface(_) => format!("Толщина: {:.1} мм", material.thickness_mm),
            PhysicalElement::Beam(i) => format!(
                "Сечение: {:.1} × {:.1} мм; площадь сечения: {:.6} м²",
                scene.beams[i].section.width_mm,
                material.thickness_mm,
                scene.beams[i].section.width_mm * material.thickness_mm * 1e-6
            ),
        };
        let mut values = Vec::new();
        let axes = if let PhysicalElement::Surface(i) = element {
            self.analysis
                .as_ref()
                .and_then(|a| a.cases.first())
                .map(|case| {
                    case.shell
                        .as_ref()
                        .and_then(|s| s.surface_forces.get(i))
                        .map_or([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], |force| {
                            agreed_axes(force.axes)
                        })
                })
        } else {
            None
        };
        let actions = if let Some(analysis) = &self.analysis {
            let components = result_components(analysis, weights)?;
            match element {
                PhysicalElement::Surface(i) => {
                    let labels = ["Nx", "Ny", "Nxy", "Mx", "My", "Mxy", "Qx", "Qy"];
                    let mut result = [0.; 8];
                    for (case, weight) in &components {
                        let values = if let Some(shell) = &case.shell {
                            let force = shell
                                .surface_forces
                                .get(i)
                                .ok_or("Нет результатов оболочечного КЭ")?;
                            agreed_forces(force).to_vec()
                        } else {
                            let display = *scene.surfaces[i]
                                .display
                                .first()
                                .ok_or("Нет плоского результата этого КЭ")?;
                            let moments = *case
                                .moments
                                .get(display)
                                .ok_or("Нет изгибающих моментов КЭ")?;
                            let shears =
                                *case.shears.get(display).ok_or("Нет поперечных сил КЭ")?;
                            [f64::NAN; 3]
                                .into_iter()
                                .chain(moments)
                                .chain(shears)
                                .collect()
                        };
                        for (sum, value) in result.iter_mut().zip(values) {
                            *sum += weight * value;
                        }
                    }
                    values.extend(labels.into_iter().zip(result).enumerate().map(
                        |(i, (label, value))| (format!("{label} / м"), value, (3..6).contains(&i)),
                    ));
                }
                PhysicalElement::Beam(i) => {
                    let labels = ["N", "Mx", "My", "Mz", "Qy", "Qz"];
                    for section in 0..3 {
                        let mut result = [0.; 6];
                        for (case, weight) in &components {
                            let force = case
                                .shell
                                .as_ref()
                                .and_then(|s| s.beam_forces.get(i))
                                .ok_or("Нет результатов стержневого КЭ")?;
                            for (sum, value) in
                                result.iter_mut().zip(force.at(section as f64 * 0.5))
                            {
                                *sum += weight * value;
                            }
                        }
                        values.extend(labels.iter().zip(result).enumerate().map(
                            |(i, (label, value))| {
                                (
                                    format!("{label} · сечение {}", section + 1),
                                    value,
                                    (1..4).contains(&i),
                                )
                            },
                        ));
                    }
                }
            }
            if include_actions {
                Some(element_actions::nodal_actions(
                    mesh,
                    scene,
                    &self.contours,
                    &self.load_cases,
                    &self.materials,
                    self.element_type,
                    &self.support_height,
                    self.gravity,
                    self.mesh_built_size,
                    &analysis.cases,
                    analysis.nonlinear.as_ref(),
                    weights,
                    element,
                ))
            } else {
                None
            }
        } else {
            Some(Err("Выполните расчёт для просмотра усилий".into()))
        };
        Ok(Snapshot {
            number,
            label,
            source,
            section,
            material: named_material,
            dimensions: format!("{dimensions}; {section_dimensions}"),
            elastic: format!("E = {:.1} МПа; ν = {:.3}", material.e_mpa, material.nu),
            nodes: ids.iter().map(|&n| (n, scene.xyz[n])).collect(),
            values,
            axes,
            actions,
        })
    }
    fn refresh_fe_snapshot(
        &self,
        state: &mut State,
        geometry: &[u64],
        element: PhysicalElement,
        weights: &[(u64, f64)],
    ) {
        let key = SnapshotKey {
            actions: state.forces_open,
            geometry: geometry.to_vec(),
            results: self.result_generation,
            analysis: self.analysis.as_ref().map_or(0, |a| a as *const _ as usize),
            element,
            weights: weights.to_vec(),
            kind: self.element_type,
            theory: self.support_height.beam_theory,
            gravity: self.gravity.to_bits(),
        };
        if state.snapshot.as_ref().is_none_or(|(old, _)| *old != key) {
            let include_actions = state.forces_open;
            let result = self
                .with_fe_scene(state, geometry, |scene| {
                    self.fe_snapshot(scene, element, weights, include_actions)
                })
                .and_then(|v| v);
            state.snapshot = Some((key, result));
        }
    }
    pub(super) fn fe_properties_windows(&mut self, ctx: &egui::Context) {
        let mut state = std::mem::take(&mut self.fe_properties);
        if !state.open && !state.forces_open {
            self.fe_properties = state;
            return;
        }
        self.fe_selection.refresh(self.mesh_generation);
        state.generation(self.mesh_generation);
        let geometry = self.fe_scene_key();
        let mut error = None;
        if self.fe_mesh.is_some()
            && !self.fe_selection.items.is_empty()
            && state
                .lookup
                .as_ref()
                .is_none_or(|(key, _)| key != &geometry)
        {
            match self.with_fe_scene(&mut state, &geometry, |scene| {
                Lookup::new(scene, self.fe_mesh.as_ref().unwrap().elements.len())
            }) {
                Ok(lookup) => state.lookup = Some((geometry.clone(), lookup)),
                Err(e) => error = Some(e),
            }
        }
        let all_selected = state.lookup.as_ref().map_or_else(Vec::new, |(_, lookup)| {
            lookup.selection(&self.fe_selection.items)
        });
        let has_beams = all_selected
            .iter()
            .any(|e| matches!(e, PhysicalElement::Beam(_)));
        let has_surfaces = all_selected
            .iter()
            .any(|e| matches!(e, PhysicalElement::Surface(_)));
        if !has_beams {
            state.beam_view = false;
        } else if !has_surfaces {
            state.beam_view = true;
        }
        let selected = all_selected
            .into_iter()
            .filter(|e| matches!(e, PhysicalElement::Beam(_)) == state.beam_view)
            .collect::<Vec<_>>();
        if self.fe_mesh.is_none() {
            state.snapshot = None;
            error = Some("Постройте КЭ-сетку и выделите КЭ".into());
        } else if selected.is_empty() {
            state.snapshot = None;
            error.get_or_insert_with(|| "Выделите КЭ на основном виде".into());
        }
        state.focus = state.focus.min(selected.len().saturating_sub(1));
        let mut source = state.source.unwrap_or(if self.result_by_combinations {
            AnalysisLoadSource::Combination(self.active_combination)
        } else {
            AnalysisLoadSource::LoadCase(self.active_load)
        });
        for force_view in [false, true] {
            let mut open = if force_view {
                state.forces_open
            } else {
                state.open
            };
            if !open {
                continue;
            }
            egui::Window::new(if force_view {"Узловые реакции КЭ · 3D"} else {"Свойства КЭ"})
                .id(egui::Id::unique(if force_view {"fe_force_window"} else {"fe_properties_window"}))
                .open(&mut open).resizable(true).default_width(if force_view {760.} else {500.})
                .default_height(if force_view {650.} else {520.}).show(ctx, |ui| {
                    if let Some(error) = &error { ui.label(error); return; }
                    if has_beams && has_surfaces {
                        egui::ComboBox::from_id_salt(("fe_family", force_view))
                            .selected_text(if state.beam_view { "Стержни" } else { "Оболочки" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut state.beam_view, true, "Стержни");
                                ui.selectable_value(&mut state.beam_view, false, "Оболочки");
                            });
                    }
                    let lookup = &state.lookup.as_ref().unwrap().1;
                    egui::ComboBox::from_id_salt(("physical_fe", force_view))
                        .selected_text(format!("КЭ {} · выделено {}", lookup.number(selected[state.focus]), selected.len()))
                        .show_ui(ui, |ui| { for (i, &element) in selected.iter().enumerate() {
                            ui.selectable_value(&mut state.focus, i, format!("КЭ {}", lookup.number(element)));
                        }});
                    analysis_load_controls(ui, if force_view {"fe_forces"} else {"fe_properties"}, &mut source,
                        &mut state.variant, &self.load_cases, &self.combinations);
                    ui.horizontal(|ui| { ui.label("Единицы");
                        for units in [ForceUnits::KiloNewton, ForceUnits::TonForce] { ui.selectable_value(&mut state.units, units, units.label()); }
                    });
                    let (weights, caption) = match source.resolve(&self.load_cases, &self.combinations, state.variant) {
                        Ok(value) => value, Err(e) => { ui.colored_label(Color32::LIGHT_RED, e); return; }
                    };
                    let element = selected[state.focus];
                    self.refresh_fe_snapshot(&mut state, &geometry, element, &weights);
                    if !force_view {
                        let key = state.snapshot.as_ref().unwrap().0.clone();
                        if state.table.as_ref().is_none_or(|(old, elements, _)| old != &key || elements != &selected) {
                            let rows = self.with_fe_scene(&mut state, &geometry, |scene| {
                                let mut rows = Vec::new();
                                for &element in &selected {
                                    let snapshot = self.fe_snapshot(scene, element, &weights, false)?;
                                    let beam = matches!(element, PhysicalElement::Beam(_));
                                    for (section, values) in snapshot.values.chunks(if beam {6} else {8}).enumerate() {
                                        rows.push(ForceRow {number: snapshot.number, section: beam.then_some(section+1), values: values.iter().map(|v|v.1).collect()});
                                    }
                                }
                                Ok::<_,String>(rows)
                            }).and_then(|v|v);
                            state.table = Some((key, selected.clone(), rows));
                        }
                    }
                    ui.label(caption);
                    let Some((_, result)) = &state.snapshot else { return; };
                    let snapshot = match result { Ok(value) => value, Err(e) => { ui.colored_label(Color32::LIGHT_RED, e); return; } };
                    let factor = if state.units == ForceUnits::TonForce {1./self.gravity} else {1.};
                    if force_view {
                        ui.label("Глобальные оси: +X, +Y, +Z вверх. Силы и моменты — со знаком.");
                        ui.small(format!("Силы: {}; моменты: {}·м", state.units.label(), state.units.label()));
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut state.node_numbers, "Номера узлов");
                            for (enabled, label) in state.components.iter_mut().zip(["Fx","Fy","Fz","Mx","My","Mz"]) { ui.checkbox(enabled, label); }
                            if ui.button("Вписать").clicked() { state.camera = Camera3d::default(); }
                        });
                        if let Some(Err(e)) = &snapshot.actions { ui.colored_label(Color32::LIGHT_RED, e); }
                        ui.small("Узловые усилия K·u − fэкв. Положительные направления — по глобальным осям; внешние узловые нагрузки учитываются отдельно.");
                        ui.small("Длина стрелок ограничена 18–90 точками экрана и нормирована отдельно по каждой компоненте. Моменты показаны дуговыми стрелками по правилу правой руки.");
                        force_canvas(ui, snapshot, &mut state.camera, state.components, state.node_numbers, factor);
                    } else {
                        ui.heading(format!("КЭ {}", snapshot.number)); ui.label(&snapshot.label);
                        egui::Grid::new("fe_metadata").num_columns(2).show(ui, |ui| {
                            for (label,value) in [("Исходный элемент",&snapshot.source),("Материал",&snapshot.material)] { ui.label(label); ui.label(value); ui.end_row(); }
                            if snapshot.section!="—"{ui.label("Сечение");ui.label(&snapshot.section);ui.end_row();}
                        });
                        ui.label(&snapshot.dimensions); ui.label(&snapshot.elastic);
                        egui::ScrollArea::vertical().max_height(180.).show(ui, |ui| {
                            egui::Grid::new("fe_global_nodes").striped(true).show(ui, |ui| {
                                for label in ["Узел","X, мм","Y, мм","Z, мм"] {ui.strong(label);} ui.end_row();
                                for (node, xyz) in &snapshot.nodes { ui.label((node+1).to_string()); for value in xyz {ui.label(format!("{value:.3}"));} ui.end_row(); }
                            });
                        });
                        ui.separator();
                        let beam = matches!(element, PhysicalElement::Beam(_));
                        ui.strong(if beam {"Усилия в местных осях стержня"} else {"Усилия в согласованных осях"});
                        ui.small(if beam {"Сечения: 1 — начало, 2 — середина, 3 — конец."} else {"Для плит X/Y согласованы с глобальными осями; для стен Y направлена вверх, X — вдоль стены."});
                        ui.small(format!("Силы: {}{}; моменты: {}·м{}", state.units.label(), if beam {""} else {"/м"}, state.units.label(), if beam {""} else {"/м"}));
                        if let Some((_,_,rows)) = &state.table {
                            match rows {
                                Err(error) => { ui.colored_label(Color32::LIGHT_RED, error); },
                                Ok(rows) => { egui::ScrollArea::both().max_height(260.).show(ui, |ui| {
                                    egui::Grid::new("fe_result_table").striped(true).spacing([14.,6.]).show(ui, |ui| {
                                        if selected.len()>1 { ui.strong("№КЭ"); }
                                        if beam { ui.strong("№ сечения"); }
                                        let labels: &[&str] = if beam { &["N","Mx","My","Mz","Qy","Qz"] } else { &["Nx","Ny","Nxy","Mx","My","Mxy","Qx","Qy"] };
                                        for label in labels { ui.strong(*label); } ui.end_row();
                                        for row in rows {
                                            if selected.len()>1 { ui.label(row.number.to_string()); }
                                            if let Some(section) = row.section { ui.label(section.to_string()); }
                                            for value in &row.values { ui.label(if value.is_finite() { format!("{:.6}", value*factor) } else { "—".into() }); } ui.end_row();
                                        }
                                    });
                                }); }
                            }
                        }

                        if ui.button("Показать узловые реакции").clicked() { state.forces_open = true; }
                        if let Some(Err(e)) = &snapshot.actions {ui.small(e);}
                    }
                });
            if force_view {
                state.forces_open = open;
            } else {
                state.open = open;
            }
        }
        state.source = Some(source);
        self.fe_properties = state;
    }
}
fn force_canvas(
    ui: &mut egui::Ui,
    data: &Snapshot,
    camera: &mut Camera3d,
    components: [bool; 6],
    numbers: bool,
    factor: f64,
) {
    let size = egui::vec2(
        ui.available_width().max(150.),
        ui.available_height().max(260.),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    if response.dragged_by(egui::PointerButton::Secondary) {
        let d = ui.input(|i| i.pointer.delta());
        camera.yaw += f64::from(d.x) * 0.007;
        camera.pitch += f64::from(d.y) * 0.007;
    }
    if response.dragged_by(egui::PointerButton::Middle) {
        camera.pan += ui.input(|i| i.pointer.delta());
    }
    if response.hovered() {
        camera.zoom = (camera.zoom * (ui.input(|i| i.smooth_scroll_delta.y) as f64 * 0.002).exp())
            .clamp(0.02, 100.);
    }
    if data.nodes.is_empty() {
        return;
    }
    let lo = std::array::from_fn::<_, 3, _>(|k| {
        data.nodes
            .iter()
            .map(|(_, p)| p[k])
            .fold(f64::INFINITY, f64::min)
    });
    let hi = std::array::from_fn::<_, 3, _>(|k| {
        data.nodes
            .iter()
            .map(|(_, p)| p[k])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let center = std::array::from_fn::<_, 3, _>(|k| (lo[k] + hi[k]) * 0.5);
    let extent = (0..3)
        .map(|k| (hi[k] - lo[k]).powi(2))
        .sum::<f64>()
        .sqrt()
        .max(1.);
    let scale = f64::from(rect.width().min(rect.height())) * 0.58 * camera.zoom / extent;
    let (sy, cy) = camera.yaw.sin_cos();
    let (sp, cp) = camera.pitch.sin_cos();
    let project = |p: [f64; 3]| {
        let [x, y, z] = std::array::from_fn(|k| p[k] - center[k]);
        let a = cy * x - sy * y;
        let b = sy * x + cy * y;
        rect.center()
            + camera.pan
            + egui::vec2((a * scale) as f32, (-(cp * b - sp * z) * scale) as f32)
    };
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 4., Color32::from_rgb(27, 32, 40));
    let polygon = data
        .nodes
        .iter()
        .map(|(_, p)| project(*p))
        .collect::<Vec<_>>();
    if polygon.len() > 2 {
        painter.add(egui::Shape::convex_polygon(
            polygon.clone(),
            Color32::from_rgba_unmultiplied(70, 145, 185, 75),
            Stroke::new(1.5_f32, Color32::LIGHT_BLUE),
        ));
    } else if polygon.len() == 2 {
        painter.line_segment(
            [polygon[0], polygon[1]],
            Stroke::new(3_f32, Color32::LIGHT_BLUE),
        );
    }
    let actions = data
        .actions
        .as_ref()
        .and_then(|result| result.as_ref().ok());
    let colors = [
        Color32::from_rgb(250, 100, 95),
        Color32::from_rgb(100, 220, 140),
        Color32::from_rgb(100, 175, 255),
    ];
    for (node, xyz) in &data.nodes {
        let at = project(*xyz);
        painter.circle_filled(at, 4., Color32::WHITE);
        if numbers {
            painter.text(
                at + egui::vec2(7., 7.),
                egui::Align2::LEFT_TOP,
                format!("№{}", node + 1),
                egui::FontId::proportional(12.),
                Color32::WHITE,
            );
        }
        let Some(action) = actions.and_then(|a| a.iter().find(|a| a.node == *node)) else {
            continue;
        };
        for component in 0..6 {
            if !components[component] {
                continue;
            }
            let value = if component < 3 {
                action.force_kn[component]
            } else {
                action.moment_knm[component - 3]
            };
            let axis = component % 3;
            let max = actions
                .unwrap()
                .iter()
                .map(|a| {
                    if component < 3 {
                        a.force_kn[axis].abs()
                    } else {
                        a.moment_knm[axis].abs()
                    }
                })
                .fold(0_f64, f64::max);
            if max <= 1e-12 || value.abs() < max * 1e-8 {
                continue;
            }
            let mut tip = *xyz;
            tip[axis] += extent * 0.27 * value / max;
            let delta = project(tip) - at;
            let projected_length = delta.length();
            let maximum_length = (rect.width().min(rect.height()) * 0.25).clamp(18., 90.);
            let delta = if projected_length > 1e-4 {
                delta * (projected_length.clamp(18., maximum_length) / projected_length)
            } else {
                delta
            };
            let to = at + delta;
            let color = colors[axis];
            if component < 3 {
                painter.arrow(at, to - at, Stroke::new(2_f32, color));
            } else {
                let radius = projected_length.clamp(18., maximum_length) as f64 * 0.5 / scale;
                let mut mesh = egui::Mesh::default();
                spatial_loads::arrow([0.; 3], axis, -value.signum(), true, |triangle| {
                    let points = triangle
                        .map(|p| project(std::array::from_fn(|k| xyz[k] + p[k] * radius / 180.)));
                    let start = mesh.vertices.len() as u32;
                    for pos in points {
                        mesh.colored_vertex(pos, color);
                    }
                    mesh.add_triangle(start, start + 1, start + 2);
                });
                painter.add(egui::Shape::mesh(mesh));
            }
            let label = ["Fx", "Fy", "Fz", "Mx", "My", "Mz"][component];
            painter.text(
                to + egui::vec2(5., (component / 3) as f32 * 15. - 8.),
                egui::Align2::LEFT_CENTER,
                format!("{label}={:+.4}", value * factor),
                egui::FontId::proportional(12.),
                color,
            );
        }
    }
    let axes_origin = rect.left_bottom() + egui::vec2(42., -40.);
    for axis in 0..3 {
        let mut tip = center;
        tip[axis] += extent;
        let direction = project(tip) - project(center);
        if direction.length_sq() < 1e-10 {
            continue;
        }
        let delta = direction.normalized() * 25.;
        painter.arrow(axes_origin, delta, Stroke::new(1.5_f32, colors[axis]));
        painter.text(
            axes_origin + delta * 1.3,
            egui::Align2::CENTER_CENTER,
            ["X", "Y", "Z"][axis],
            egui::FontId::proportional(11.),
            colors[axis],
        );
    }
    painter.text(
        rect.left_top() + egui::vec2(8., 8.),
        egui::Align2::LEFT_TOP,
        "ПКМ — вращение · колесо — масштаб · СКМ — панорама",
        egui::FontId::proportional(11.),
        Color32::GRAY,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_element_windows_render_solved_fixture_and_reuse_actions_when_rotating() {
        let mut request: serde_json::Value =
            serde_json::from_str(include_str!("../../fem_web/building_solver_fixture.json"))
                .unwrap();
        // The legacy fixture predates explicit automatic end restraints, as in
        // the existing effective-length and membrane regressions using it.
        request["first"]["support_height"]["automatic_building_bottom"] = true.into();
        request["first"]["support_height"]["automatic_building_top"] = true.into();
        request["first"]["support_height"]["building_bottom_mask"] = 7.into();
        request["first"]["support_height"]["building_top_mask"] = 3.into();
        let mesh: crate::plan_trace::meshing::Mesh =
            serde_json::from_value(request["mesh"].clone()).unwrap();
        let input: fem_ui::Input = serde_json::from_value(request["first"].clone()).unwrap();
        let cases: Vec<crate::plan_trace::loads::LoadCase> =
            serde_json::from_value(request["cases"].clone()).unwrap();
        let solved = fem_ui::solve_snapshot(&mesh, &input, &cases).unwrap();
        let mut app = App::default();
        app.contours = serde_json::from_value(request["first"]["contours"].clone()).unwrap();
        app.materials = serde_json::from_value(request["first"]["materials"].clone()).unwrap();
        app.support_height =
            serde_json::from_value(request["first"]["support_height"].clone()).unwrap();
        app.mesh_built_size = request["first"]["step"].as_f64().unwrap();
        app.gravity = request["first"]["g"].as_f64().unwrap();
        app.load_cases = cases;
        app.sync_stiffness_sources();
        let cells = fem::prepare_cells(
            &mesh,
            &app.contours,
            &app.materials,
            app.mesh_built_size,
            app.gravity,
        )
        .unwrap();
        let scene = shell::scene(
            &mesh,
            &cells.iter().map(|c| c.material).collect::<Vec<_>>(),
            &app.support_height,
            app.mesh_built_size,
            &app.contours,
        )
        .unwrap();
        let display = *scene
            .surfaces
            .iter()
            .find(|s| !s.display.is_empty())
            .unwrap()
            .display
            .first()
            .unwrap();
        app.fe_mesh = Some(mesh);
        app.mesh_generation = 1;
        app.analysis = Some(solved);
        app.spatial.cache = Some((
            1,
            app.support_height.clone(),
            app.contours.clone(),
            true,
            scene,
        ));
        app.fe_selection.enabled = [true, true];
        app.fe_selection.refresh(1);
        app.fe_selection.items.insert((0, display));
        app.open_properties_window();
        assert!(app.fe_properties.open && !app.properties.open);
        app.fe_properties.forces_open = true;
        app.fe_properties.source = Some(AnalysisLoadSource::LoadCase(1));
        let ctx = egui::Context::default();
        let frame = |app: &mut App| {
            crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1400., 1000.))),
                    ..Default::default()
                },
                |ctx| app.fe_properties_windows(ctx),
            )
        };
        frame(&mut app);
        let output = frame(&mut app);
        let texts = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" ");
        assert!(texts.contains("Исходный элемент") && texts.contains("Узловые реакции КЭ"));
        assert!(texts.contains("Fx") && texts.contains("Fz") && texts.contains("Номера узлов"));
        let saved = &app
            .fe_properties
            .snapshot
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap();
        assert!(!saved.nodes.is_empty());
        let actions = saved.actions.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(actions.len(), saved.nodes.len());
        let pointer = actions.as_ptr();
        let main_pitch = app.spatial.pitch;
        app.fe_properties.camera.yaw += 0.3;
        frame(&mut app);
        let saved = &app
            .fe_properties
            .snapshot
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap();
        assert_eq!(
            saved.actions.as_ref().unwrap().as_ref().unwrap().as_ptr(),
            pointer
        );
        assert_eq!(app.spatial.pitch, main_pitch);
        app.fe_properties.source = Some(AnalysisLoadSource::LoadCase(2));
        frame(&mut app);
        assert_eq!(
            app.fe_properties.snapshot.as_ref().unwrap().0.weights,
            [(2, 1.)]
        );
        let saved = &app
            .fe_properties
            .snapshot
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap();
        assert!(saved.actions.as_ref().unwrap().is_ok());
    }

    #[test]
    fn physical_selection_merges_both_display_triangles_and_invalidates_on_generation() {
        let scene = shell::Scene {
            surfaces: vec![shell::Surface {
                nodes: vec![0, 1, 2, 3],
                display: vec![0, 1],
                support: None,
                rigid_z_mm: 0.,
                material: Default::default(),
            }],
            ..Default::default()
        };
        let lookup = Lookup::new(&scene, 2);
        assert_eq!(
            lookup.selection(&BTreeSet::from([(0, 0), (0, 1), (2, 0)])),
            [PhysicalElement::Surface(0)]
        );
        assert_eq!(lookup.number(PhysicalElement::Beam(0)), 2);
        let mut state = State::default();
        state.generation(1);
        state.lookup = Some((vec![], lookup));
        state.focus = 5;
        state.generation(1);
        assert!(state.lookup.is_some());
        state.generation(2);
        assert!(state.lookup.is_none());
        assert_eq!(state.focus, 0);
    }
    #[test]
    fn independent_source_weights_keep_nonlinear_offset_like_main_results() {
        let make = |id| fem::CaseResult {
            id,
            punching: Default::default(),
            shell: None,
            w_mm: vec![],
            rotations_rad: vec![],
            moments: vec![],
            shears: vec![],
            reaction_kn: vec![],
            loads_xy_kn_m2: vec![],
            loads_kn_m2: vec![],
            foundation_pressure_kn_m2: vec![],
            applied_kn: 0.,
            balance_kn: 0.,
            balance_m_knm: [0.; 2],
            relative_residual: 0.,
        };
        let results = fem::Results {
            buckling: None,
            lengths: None,
            modal: None,
            free_dofs: 0,
            cases: vec![make(1), make(2)],
            nonlinear: Some(fem::NonlinearResult {
                caption: String::new(),
                weights: vec![],
                steps: 1,
                iterations: 1,
                offset: Box::new(make(99)),
            }),
        };
        let mut load_cases = vec![
            crate::plan_trace::loads::LoadCase::new(1),
            crate::plan_trace::loads::LoadCase::new(2),
        ];
        load_cases[0].gamma_f = 2.;
        let combination = crate::plan_trace::load_combinations::Combination {
            id: 5,
            name: "Проверочное".into(),
            coefficients: BTreeMap::from([(1, 0.5), (2, 0.5)]),
            fixed_variant: None,
        };
        let (weights, _) = AnalysisLoadSource::Combination(5)
            .resolve(&load_cases, &[combination], Variant::Normative)
            .unwrap();
        assert_eq!(weights, [(1, 0.25), (2, 0.5)]);
        let cases = result_components(&results, &weights).unwrap();
        assert_eq!(
            cases.iter().map(|(c, w)| (c.id, *w)).collect::<Vec<_>>(),
            [(1, 0.25), (2, 0.5), (99, 0.25)]
        );
        assert_eq!(result_components(&results, &[(1, 1.)]).unwrap().len(), 1);
        assert!(result_components(&results, &[(7, 1.)]).is_err());
    }
}
