//! Explicit, repeatable mean-wind assignment. Generated objects use ordinary line loads.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
#[path = "wind_norm.rs"]
mod norm;
#[cfg(test)]
#[path = "wind_tests.rs"]
mod tests;
#[path = "wind_ui.rs"]
mod ui;
use norm::{Structure, Terrain};
const LABELS: [&str; 4] = ["+X", "−X", "+Y", "−Y"];
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    region: usize,
    terrain: Terrain,
    structure: Structure,
    coefficient: f64,
    gamma_f: f64,
    ground_mm: f64,
    height_m: f64,
    lx_m: f64,
    ly_m: f64,
    directions: [bool; 4],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            region: 1,
            terrain: Terrain::B,
            structure: Structure::Building,
            coefficient: 1.3,
            gamma_f: 1.4,
            ground_mm: 0.,
            height_m: 0.,
            lx_m: 0.,
            ly_m: 0.,
            directions: [true; 4],
        }
    }
}
impl Settings {
    fn validate(&self) -> Result<(), String> {
        if self.region >= norm::REGIONS.len()
            || !self.ground_mm.is_finite()
            || self.ground_mm.abs() > 1e9
            || !self.height_m.is_finite()
            || !(0. ..=300.).contains(&self.height_m)
            || [self.lx_m, self.ly_m]
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=10000.).contains(v))
            || [self.coefficient, self.gamma_f]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || *v > 10.)
        {
            return Err("Некорректные параметры ветра: H до 300 м, габариты до 10000 м, положительные c и γf до 10".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Owned {
    id: u64,
    source: u64,
    axis: usize,
    part: usize,
    case: u64,
}
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Data {
    settings: Settings,
    cases: [Option<u64>; 4],
    owned: Vec<Owned>,
}
impl Data {
    pub fn validate(&self) -> Result<(), String> {
        self.settings.validate()?;
        let mut ids = BTreeSet::new();
        let mut keys = BTreeSet::new();
        if self.owned.len() > 100000
            || self.owned.iter().any(|o| {
                o.id == 0
                    || o.source == 0
                    || o.case == 0
                    || o.axis >= 4
                    || !ids.insert(o.id)
                    || !keys.insert((o.source, o.axis, o.part))
            })
        {
            return Err("Повреждён список автоматически созданных ветровых нагрузок".into());
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct State {
    pub open: bool,
    pub data: Data,
    preview: Option<Plan>,
    error: Option<String>,
}
impl State {
    pub fn restore(data: Data) -> Self {
        Self {
            data,
            ..Default::default()
        }
    }
}
#[derive(Clone)]
pub(super) struct UndoState {
    data: Data,
    cases: Vec<crate::plan_trace::loads::LoadCase>,
    next_load: u64,
    active_load: u64,
    by_combinations: bool,
    variant: crate::plan_trace::load_combinations::Variant,
    result_field: usize,
    direction: crate::plan_trace::loads::Direction,
    show_loads: bool,
    show_results: bool,
}
#[derive(Clone, Debug)]
struct Row {
    z: f64,
    from: f64,
    to: f64,
    slabs: usize,
    ze: [f64; 2],
    q: [f64; 2],
    forces: [f64; 4],
}
#[derive(Clone, Debug)]
struct Item {
    source: u64,
    axis: usize,
    part: usize,
    points: [Point; 2],
    q: f64,
}
#[derive(Clone, Debug)]
struct Plan {
    height: f64,
    lx: f64,
    ly: f64,
    rows: Vec<Row>,
    items: Vec<Item>,
    forces: [f64; 4],
}
#[derive(Clone)]
struct Edge {
    source: u64,
    index: usize,
    a: Point,
    b: Point,
}

pub(super) fn only_receiver_changed(a: &Contour, b: &Contour) -> bool {
    if a == b {
        true
    } else if a.placement.receives_wind == b.placement.receives_wind {
        false
    } else {
        let mut a = a.clone();
        a.placement.receives_wind = b.placement.receives_wind;
        a == *b
    }
}

/// Front envelope of the marked plates in a horizontal plane. Holes and rear/internal edges
/// cannot receive duplicate equivalent pressure. Split at every projected vertex.
fn front(edges: &[Edge], axis: usize) -> Vec<(Edge, [Point; 2])> {
    use rstar::{
        primitives::{GeomWithData, Rectangle},
        RTree, AABB,
    };
    let x = axis / 2;
    let y = 1 - x;
    let mut cuts = edges
        .iter()
        .flat_map(|e| [e.a[y], e.b[y]])
        .collect::<Vec<_>>();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    let tree = RTree::bulk_load(
        edges
            .iter()
            .enumerate()
            .filter(|(_, e)| (e.b[y] - e.a[y]).abs() > 1e-7)
            .map(|(i, e)| {
                GeomWithData::new(
                    Rectangle::from_aabb(AABB::from_corners(
                        [e.a[y].min(e.b[y]), 0.],
                        [e.a[y].max(e.b[y]), 0.],
                    )),
                    i,
                )
            })
            .collect(),
    );
    let mut out: Vec<(Edge, [Point; 2])> = vec![];
    for w in cuts.windows(2) {
        if w[1] - w[0] < 1e-7 {
            continue;
        }
        let mid = (w[0] + w[1]) / 2.;
        let at = |e: &Edge, t: f64| {
            let f = (t - e.a[y]) / (e.b[y] - e.a[y]);
            [
                e.a[0] + f * (e.b[0] - e.a[0]),
                e.a[1] + f * (e.b[1] - e.a[1]),
            ]
        };
        let chosen = tree
            .locate_in_envelope_intersecting(&AABB::from_point([mid, 0.]))
            .map(|e| &edges[e.data])
            .min_by(|a, b| {
                let sign = if axis % 2 == 0 { 1. } else { -1. };
                (sign * at(a, mid)[x])
                    .total_cmp(&(sign * at(b, mid)[x]))
                    .then(a.source.cmp(&b.source))
                    .then(a.index.cmp(&b.index))
            });
        if let Some(e) = chosen {
            let p = [at(e, w[0]), at(e, w[1])];
            if let Some((old, ends)) = out.last_mut() {
                if old.source == e.source
                    && old.index == e.index
                    && (ends[1][0] - p[0][0]).hypot(ends[1][1] - p[0][1]) < 1e-5
                {
                    ends[1] = p[1];
                    continue;
                }
            }
            out.push((e.clone(), p));
        }
    }
    out
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn smoke_wind(&mut self) {
        self.wind.open = true;
        match self.wind_plan() {
            Ok(plan) => self.wind.preview = Some(plan),
            Err(error) => self.wind.error = Some(error),
        }
    }
    pub(super) fn wind_plan(&self) -> Result<Plan, String> {
        let s = &self.wind.data.settings;
        s.validate()?;
        if !s.directions.iter().any(|v| *v) {
            return Err("Выберите хотя бы одно направление ветра".into());
        }
        let mut upper = s.ground_mm;
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        let mut targets = Vec::new();
        for c in &self.contours {
            if matches!(
                c.kind,
                Kind::Slab | Kind::Support | Kind::Column | Kind::Beam
            ) {
                for z in self.source_heights(c) {
                    upper = upper.max(z);
                }
                if c.kind == Kind::Beam {
                    for p in self.source_beam_path(c) {
                        upper = upper.max(p[2]);
                    }
                }
            }
            if c.kind != Kind::Slab {
                continue;
            }
            let z = self.source_heights(c)[0];
            if z > s.ground_mm + 0.1 {
                for p in &c.points {
                    bounds[0] = bounds[0].min(p[0]);
                    bounds[1] = bounds[1].min(p[1]);
                    bounds[2] = bounds[2].max(p[0]);
                    bounds[3] = bounds[3].max(p[1]);
                }
                if c.placement.receives_wind {
                    let points = c.mesh_boundary(c.mesh_step(self.mesh_size))?;
                    model::valid(&points).map_err(|e| format!("Плита {}: {e}", c.id))?;
                    targets.push((z, c.id, points));
                }
            }
        }
        let height = if s.height_m > 0. {
            s.height_m
        } else {
            (upper - s.ground_mm) / 1000.
        };
        if !height.is_finite() || height <= 0. || height > 300. {
            return Err("Высота над землёй должна быть от 0 до 300 м. Выше 300 м СП требует специальных рекомендаций".into());
        }
        let lx = if s.lx_m > 0. {
            s.lx_m
        } else {
            (bounds[2] - bounds[0]) / 1000.
        };
        let ly = if s.ly_m > 0. {
            s.ly_m
        } else {
            (bounds[3] - bounds[1]) / 1000.
        };
        if [lx, ly]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 10000.)
        {
            return Err("Не определены габариты здания Lx/Ly".into());
        }
        targets.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if targets.is_empty() {
            return Err("Отметьте «Воспринимает ветер» у плит выше уровня земли".into());
        }
        if targets.last().unwrap().0 > s.ground_mm + height * 1000. + 0.1 {
            return Err("Воспринимающая плита находится выше заданной высоты здания".into());
        }
        let mut levels: Vec<Vec<(f64, u64, Vec<Point>)>> = vec![];
        for item in targets {
            if levels.last().is_some_and(|g| item.0 - g[0].0 <= 0.1) {
                levels.last_mut().unwrap().push(item);
            } else {
                levels.push(vec![item]);
            }
        }
        let zs = levels
            .iter()
            .map(|g| (g[0].0 - s.ground_mm) / 1000.)
            .collect::<Vec<_>>();
        let mut plan = Plan {
            height,
            lx,
            ly,
            rows: vec![],
            items: vec![],
            forces: [0.; 4],
        };
        for (i, level) in levels.iter().enumerate() {
            let z = zs[i];
            let from = if i == 0 { 0. } else { (zs[i - 1] + z) / 2. };
            let to = if i + 1 == levels.len() {
                height
            } else {
                (z + zs[i + 1]) / 2.
            };
            let q = [
                norm::integral(s, height, ly, from, to),
                norm::integral(s, height, lx, from, to),
            ];
            let mut row = Row {
                z,
                from,
                to,
                slabs: level.len(),
                ze: [s.structure.ze(height, ly, z), s.structure.ze(height, lx, z)],
                q,
                forces: [0.; 4],
            };
            let mut edges = Vec::new();
            for (_, id, p) in level {
                for k in 0..p.len() {
                    edges.push(Edge {
                        source: *id,
                        index: k,
                        a: p[k],
                        b: p[(k + 1) % p.len()],
                    });
                }
            }
            for axis in 0..4 {
                if !s.directions[axis] {
                    continue;
                }
                let mut parts = BTreeMap::<u64, usize>::new();
                for (edge, p) in front(&edges, axis) {
                    let length = (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]);
                    if length < 1e-6 {
                        continue;
                    }
                    let projected = (p[1][1 - axis / 2] - p[0][1 - axis / 2]).abs();
                    let sign = if axis % 2 == 0 { 1. } else { -1. };
                    let value = q[axis / 2] * s.gamma_f * projected / length * sign;
                    row.forces[axis] += value * length / 1000.;
                    let part = parts.entry(edge.source).or_default();
                    plan.items.push(Item {
                        source: edge.source,
                        axis,
                        part: *part,
                        points: p,
                        q: value,
                    });
                    *part += 1;
                    if plan.items.len() > 100000 {
                        return Err(
                            "Слишком много ветровых участков; упростите границы плит".into()
                        );
                    }
                }
            }
            for a in 0..4 {
                plan.forces[a] += row.forces[a];
            }
            plan.rows.push(row);
        }
        Ok(plan)
    }

    pub(super) fn wind_snapshot(&self) -> UndoState {
        UndoState {
            data: self.wind.data.clone(),
            cases: self.load_cases.clone(),
            next_load: self.next_load,
            active_load: self.active_load,
            by_combinations: self.result_by_combinations,
            variant: self.combination_variant,
            result_field: self.result_field,
            direction: self.load_result_direction,
            show_loads: self.show_loads,
            show_results: self.show_results,
        }
    }
    pub(super) fn restore_wind(&mut self, s: UndoState) {
        self.wind.data = s.data;
        self.wind.preview = None;
        self.wind.error = None;
        self.load_cases = s.cases;
        self.next_load = s.next_load;
        self.active_load = s.active_load;
        self.result_by_combinations = s.by_combinations;
        self.combination_variant = s.variant;
        self.result_field = s.result_field;
        self.load_result_direction = s.direction;
        self.show_loads = s.show_loads;
        self.show_results = s.show_results;
    }

    fn show_wind_case(&mut self, axis: usize) -> Result<(), String> {
        use crate::plan_trace::{load_combinations::Variant, loads::Direction};
        let id = self.wind.data.cases[axis].ok_or("Сначала назначьте ветровую нагрузку")?;
        let floors = self
            .contours
            .iter()
            .filter(|c| {
                c.placement.automatic_wind && c.load.as_ref().is_some_and(|load| load.case_id == id)
            })
            .map(|c| self.building.owner(c.id))
            .collect::<BTreeSet<_>>();
        if floors.is_empty() {
            return Err("В этом направлении нет созданной ветровой нагрузки".into());
        }
        self.active_load = id;
        self.result_by_combinations = false;
        self.combination_variant = match self.combination_variant {
            Variant::DesignLong => Variant::Design,
            Variant::NormativeLong => Variant::Normative,
            current => current,
        };
        self.set_load_visibility(true);
        self.result_field = 8;
        self.show_results &= self.fe_mesh.is_some();
        self.load_result_direction = if axis < 2 { Direction::X } else { Direction::Y };
        if self.building.enabled && !self.spatial.enabled && !floors.contains(&self.building.active)
        {
            self.change_floor(*floors.first().unwrap());
        }
        self.invalidate_scene_buffers();
        self.status = format!("Ветер {} · средняя составляющая", LABELS[axis]);
        Ok(())
    }
    fn wind_old_ids(&self) -> BTreeSet<u64> {
        self.contours
            .iter()
            .filter(|c| c.kind == Kind::LoadLine && c.placement.automatic_wind)
            .map(|c| c.id)
            .collect()
    }
    fn wind_ready(&self) -> bool {
        !self.input_locked
            && !self.loads_locked
            && !self.is_kind_locked(Kind::LoadLine)
            && self.mesh_job.is_none()
            && self.analysis_job.is_none()
            && self.drag.is_none()
            && self.mode.is_none()
            && self.arc_placement.is_none()
            && self.scaling_op.is_none()
            && self.clipboard_op.is_none()
            && !self.measurements.active
    }
    fn assign_wind(&mut self) -> Result<(), String> {
        if !self.wind_ready() {
            return Err(
                "Завершите редактирование и снимите блокировку нагрузок/исходных данных".into(),
            );
        }
        self.sync_building_objects();
        let plan = self.wind_plan()?;
        let old = self.wind_old_ids();
        if self
            .contours
            .iter()
            .any(|c| old.contains(&c.id) && c.placement.movement_locked)
        {
            return Err("Созданная ветровая нагрузка заблокирована; обновление отменено".into());
        }
        let mut data = self.wind.data.clone();
        let mut cases = self.load_cases.clone();
        let mut next_case = self.next_load.max(
            cases
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        for a in 0..4 {
            if !data.settings.directions[a] {
                continue;
            }
            let case = data.cases[a].filter(|id| cases.iter().any(|c| c.id == *id));
            let id = if let Some(id) = case {
                id
            } else {
                let id = next_case;
                next_case = next_case.checked_add(1).ok_or("Исчерпаны ID загружений")?;
                cases.push(crate::plan_trace::loads::LoadCase {
                    id,
                    name: format!("Ветер {} · средняя", LABELS[a]),
                    kind: crate::plan_trace::loads::LoadType::Temporary,
                    gamma_f: data.settings.gamma_f,
                    gamma_l: 0.,
                });
                id
            };
            let case = cases.iter_mut().find(|c| c.id == id).unwrap();
            case.kind = crate::plan_trace::loads::LoadType::Temporary;
            case.gamma_f = data.settings.gamma_f;
            case.gamma_l = 0.;
            data.cases[a] = Some(id);
        }
        let mut candidate = self
            .contours
            .iter()
            .filter(|c| !old.contains(&c.id))
            .cloned()
            .collect::<Vec<_>>();
        let mut used = candidate.iter().map(|c| c.id).collect::<BTreeSet<_>>();
        let mut next = self.next_id.max(
            self.contours
                .iter()
                .map(|c| c.id)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        );
        let previous = data
            .owned
            .iter()
            .map(|o| ((o.source, o.axis, o.part), o.id))
            .collect::<BTreeMap<_, _>>();
        data.owned.clear();
        let mut owners = Vec::new();
        for item in &plan.items {
            let source = self
                .contours
                .iter()
                .find(|c| c.id == item.source)
                .ok_or("Плита удалена")?;
            let id = if let Some(&id) = previous
                .get(&(item.source, item.axis, item.part))
                .filter(|id| !used.contains(*id))
            {
                id
            } else {
                let id = next;
                next = next.checked_add(1).ok_or("Исчерпаны ID объектов")?;
                id
            };
            used.insert(id);
            let case = data.cases[item.axis].unwrap();
            let mut c:Contour=serde_json::from_value(serde_json::json!({"id":id,"kind":"LoadLine","points":item.points,"curves":[],"parent":null,"support_open":true,"load":null,"refinement":null})).map_err(|e|e.to_string())?;
            c.name = format!("Ветер {} · плита {}", LABELS[item.axis], source.id);
            c.placement.slab = source.placement.slab;
            c.placement.automatic_wind = true;
            c.load = Some(crate::plan_trace::loads::LoadData {
                direction: if item.axis < 2 {
                    crate::plan_trace::loads::Direction::X
                } else {
                    crate::plan_trace::loads::Direction::Y
                },
                moment: false,
                additive: false,
                name: c.name.clone(),
                mesh_constraint: true,
                case_id: case,
                magnitude: crate::plan_trace::loads::Magnitude {
                    value: item.q,
                    units: crate::plan_trace::loads::ForceUnits::KiloNewton,
                },
                closed: false,
            });
            c.rebuild()?;
            // JSON decoding can change a float by one ULP. Preserve the saved
            // object when only sub-nanometre coordinates/numerical load noise differ.
            // This prevents clearing a valid mesh on an unchanged refresh after load.
            if let Some(saved) = self.contours.iter().find(|saved| saved.id == id) {
                if saved.points.len() == c.points.len()
                    && saved
                        .points
                        .iter()
                        .zip(&c.points)
                        .all(|(a, b)| (a[0] - b[0]).abs() <= 1e-7 && (a[1] - b[1]).abs() <= 1e-7)
                    && saved
                        .load
                        .as_ref()
                        .zip(c.load.as_ref())
                        .is_some_and(|(a, b)| {
                            (a.magnitude.value - b.magnitude.value).abs()
                                <= 1e-12 * (1. + b.magnitude.value.abs())
                        })
                {
                    let mut same = c.clone();
                    same.points = saved.points.clone();
                    same.load.as_mut().unwrap().magnitude.value =
                        saved.load.as_ref().unwrap().magnitude.value;
                    if same == *saved {
                        c = saved.clone();
                    }
                }
            }
            owners.push((id, self.building.owner(source.id)));
            candidate.push(c);
            data.owned.push(Owned {
                id,
                source: item.source,
                axis: item.axis,
                part: item.part,
                case,
            });
        }
        for c in candidate
            .iter()
            .filter(|c| data.owned.iter().any(|o| o.id == c.id))
        {
            model::validate_candidate(&candidate, c)?;
        }
        let first_axis = plan
            .items
            .iter()
            .map(|item| item.axis)
            .min()
            .ok_or("Нет участков ветровой нагрузки")?;
        let show_axis = plan
            .items
            .iter()
            .find(|item| data.cases[item.axis] == Some(self.active_load))
            .map_or(first_axis, |item| item.axis);
        if candidate == self.contours
            && data == self.wind.data
            && cases
                .iter()
                .map(|c| (c.id, c.kind as u8, c.gamma_f, c.gamma_l))
                .eq(self
                    .load_cases
                    .iter()
                    .map(|c| (c.id, c.kind as u8, c.gamma_f, c.gamma_l)))
        {
            self.show_wind_case(show_axis)?;
            self.wind.preview = Some(plan);
            self.status = "Ветровые нагрузки уже соответствуют модели".into();
            return Ok(());
        }
        self.push_wind_undo();
        self.contours = candidate;
        self.load_cases = cases;
        self.next_load = next_case;
        self.next_id = next;
        self.building
            .contour_floors
            .retain(|id, _| !old.contains(id));
        for (id, floor) in owners {
            self.building.contour_floors.insert(id, floor);
        }
        self.wind.data = data;
        self.wind.preview = Some(plan);
        self.clear_mesh();
        self.rebuild_index();
        self.sync_building_objects();
        self.show_wind_case(show_axis)?;
        self.status=format!("Средняя составляющая ветра: создано/обновлено {} участков. Пульсация не включена. Ctrl+Z — отменить",self.wind.data.owned.len());
        Ok(())
    }
    fn remove_wind(&mut self) -> Result<(), String> {
        if !self.wind_ready() {
            return Err("Исходные данные или нагрузки заблокированы".into());
        }
        let old = self.wind_old_ids();
        if self
            .contours
            .iter()
            .any(|c| old.contains(&c.id) && c.placement.movement_locked)
        {
            return Err("Ветровая нагрузка заблокирована".into());
        }
        if old.is_empty() && self.wind.data.owned.is_empty() {
            return Ok(());
        }
        self.push_wind_undo();
        self.contours.retain(|c| !old.contains(&c.id));
        self.wind.data.owned.clear();
        self.wind.preview = None;
        self.building
            .contour_floors
            .retain(|id, _| !old.contains(id));
        self.clear_mesh();
        self.rebuild_index();
        self.prune_selection();
        self.status =
            "Автоматические ветровые нагрузки удалены; загружения сохранены. Ctrl+Z — отменить"
                .into();
        Ok(())
    }
}
