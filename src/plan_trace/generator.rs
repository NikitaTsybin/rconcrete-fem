//! Typed source-model graph. Evaluation is explicit; camera frames never regenerate FEM objects.
use super::*;
use crate::plan_trace::{
    fem::element::Material,
    model::{LevelAnchor, LevelRef, Placement},
    stiffness::Family,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const LIMIT: usize = 10_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum NodeKind {
    Grid,
    Levels,
    Slabs,
    Columns,
    Beams,
    Walls,
    Output,
}
impl NodeKind {
    fn label(self) -> &'static str {
        match self {
            Self::Grid => "Сетка",
            Self::Levels => "Этажи",
            Self::Slabs => "Плиты",
            Self::Columns => "Колонны",
            Self::Beams => "Балки",
            Self::Walls => "Стены по периметру",
            Self::Output => "Модель FEM",
        }
    }
    fn element(self) -> bool {
        matches!(
            self,
            Self::Slabs | Self::Columns | Self::Beams | Self::Walls
        )
    }
    fn output(self) -> u8 {
        match self {
            Self::Grid => 0,
            Self::Levels => 1,
            _ => 2,
        }
    }
    fn inputs(self) -> &'static [u8] {
        if self.element() {
            &[0, 1]
        } else if self == Self::Output {
            &[2]
        } else {
            &[]
        }
    }
    fn family(self) -> Family {
        match self {
            Self::Slabs => Family::Slab,
            Self::Columns => Family::Column,
            Self::Beams => Family::Beam,
            _ => Family::Wall,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Node {
    id: u64,
    kind: NodeKind,
    position: [f32; 2],
    nx: usize,
    ny: usize,
    dx: f64,
    dy: f64,
    origin: [f64; 2],
    above: usize,
    below: usize,
    height: f64,
    basement_height: f64,
    width: f64,
    depth: f64,
    e: f64,
    nu: f64,
}
impl Node {
    fn new(id: u64, kind: NodeKind, position: [f32; 2]) -> Self {
        Self {
            id,
            kind,
            position,
            nx: 3,
            ny: 2,
            dx: 6000.,
            dy: 6000.,
            origin: [0.; 2],
            above: 15,
            below: 2,
            height: 3000.,
            basement_height: 3000.,
            width: 400.,
            depth: if kind == NodeKind::Columns {
                400.
            } else if kind == NodeKind::Beams {
                500.
            } else {
                200.
            },
            e: 30000.,
            nu: 0.2,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Edge {
    from: u64,
    to: u64,
    input: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Data {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    #[serde(default)]
    owned: BTreeMap<String, u64>,
    #[serde(default)]
    floors: BTreeSet<u64>,
    #[serde(default)]
    sections: BTreeSet<u64>,
}
impl Default for Data {
    fn default() -> Self {
        Self {
            nodes: vec![
                Node::new(1, NodeKind::Grid, [25., 40.]),
                Node::new(2, NodeKind::Levels, [25., 215.]),
                Node::new(3, NodeKind::Slabs, [290., 40.]),
                Node::new(4, NodeKind::Columns, [290., 215.]),
                Node::new(5, NodeKind::Output, [555., 125.]),
            ],
            edges: vec![
                Edge {
                    from: 1,
                    to: 3,
                    input: 0,
                },
                Edge {
                    from: 2,
                    to: 3,
                    input: 1,
                },
                Edge {
                    from: 1,
                    to: 4,
                    input: 0,
                },
                Edge {
                    from: 2,
                    to: 4,
                    input: 1,
                },
                Edge {
                    from: 3,
                    to: 5,
                    input: 0,
                },
                Edge {
                    from: 4,
                    to: 5,
                    input: 0,
                },
            ],
            owned: Default::default(),
            floors: Default::default(),
            sections: Default::default(),
        }
    }
}
#[derive(Clone, Debug)]
struct Spec {
    key: String,
    node: u64,
    kind: Kind,
    points: Vec<Point>,
    z: f64,
    top: f64,
    depth: f64,
    width: f64,
    e: f64,
    nu: f64,
}
#[derive(Clone, Debug, Default)]
struct Draft {
    specs: Vec<Spec>,
    floors: Vec<f64>,
}
#[derive(Default)]
pub(super) struct State {
    pub data: Data,
    pub open: bool,
    selected: Option<u64>,
    pending: Option<u64>,
    pan: egui::Vec2,
    preview: Option<Result<Draft, String>>,
    message: String,
}
impl State {
    pub(super) fn restore(mut data: Data, contours: &[Contour]) -> Self {
        let ids = contours.iter().map(|c| c.id).collect::<BTreeSet<_>>();
        data.owned.retain(|_, id| ids.contains(id));
        Self {
            data,
            ..Default::default()
        }
    }
}
impl Data {
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.len() > 64 || self.edges.len() > 256 || self.owned.len() > LIMIT {
            return Err("Граф генератора слишком большой".into());
        }
        let mut ids = BTreeSet::new();
        for n in &self.nodes {
            if n.id == 0
                || n.id == u64::MAX
                || !ids.insert(n.id)
                || n.position.iter().any(|v| !v.is_finite() || v.abs() > 1e6)
            {
                return Err("Некорректные узлы генератора".into());
            }
            if n.nx == 0
                || n.nx > 30
                || n.ny == 0
                || n.ny > 30
                || n.above == 0
                || n.above > 100
                || n.below > 20
                || n.width > 10000.
                || [n.dx, n.dy, n.height, n.basement_height, n.width, n.depth]
                    .iter()
                    .any(|v| !v.is_finite() || !(100. ..=100_000.).contains(v))
                || n.origin.iter().any(|v| !v.is_finite() || v.abs() > 1e7)
                || !n.e.is_finite()
                || !(1. ..=1e7).contains(&n.e)
                || !n.nu.is_finite()
                || !(0. ..0.5).contains(&n.nu)
            {
                return Err(format!("Некорректные параметры узла {}", n.id));
            }
        }
        if self
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Output)
            .count()
            != 1
        {
            return Err("В графе нужен один узел «Модель FEM»".into());
        }
        let mut links = BTreeSet::new();
        for edge in &self.edges {
            let a = self.node(edge.from)?;
            let b = self.node(edge.to)?;
            if a.kind == NodeKind::Output
                || b.kind.inputs().get(edge.input) != Some(&a.kind.output())
                || !links.insert((edge.from, edge.to, edge.input))
            {
                return Err("Несовместимые или повторные связи генератора".into());
            }
            if b.kind != NodeKind::Output
                && self
                    .edges
                    .iter()
                    .filter(|e| e.to == edge.to && e.input == edge.input)
                    .count()
                    != 1
            {
                return Err("Вход принимает только одну связь".into());
            }
        }
        let owned = self.owned.values().copied().collect::<BTreeSet<_>>();
        if owned.len() != self.owned.len() || owned.contains(&0) || owned.contains(&u64::MAX) {
            return Err("Некорректная принадлежность элементов генератору".into());
        }
        Ok(())
    }
    fn node(&self, id: u64) -> Result<&Node, String> {
        self.nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or_else(|| format!("Не найден узел {id}"))
    }
    fn input(&self, id: u64, port: usize) -> Result<&Node, String> {
        self.edges
            .iter()
            .find(|e| e.to == id && e.input == port)
            .ok_or_else(|| {
                format!(
                    "Узел {id}: подключите {}",
                    if port == 0 {
                        "сетку"
                    } else {
                        "этажи"
                    }
                )
            })
            .and_then(|e| self.node(e.from))
    }
    fn connect(&mut self, from: u64, to: u64, input: usize) -> Result<(), String> {
        let a = self.node(from)?;
        let b = self.node(to)?;
        if a.kind == NodeKind::Output || b.kind.inputs().get(input) != Some(&a.kind.output()) {
            return Err("Несовместимые порты. Соедините порты одного цвета.".into());
        }
        if b.kind != NodeKind::Output {
            self.edges.retain(|e| e.to != to || e.input != input);
        }
        if !self
            .edges
            .iter()
            .any(|e| e.from == from && e.to == to && e.input == input)
        {
            self.edges.push(Edge { from, to, input });
        }
        Ok(())
    }
    fn evaluate(&self) -> Result<Draft, String> {
        self.validate()?;
        let out = self
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Output)
            .unwrap();
        let mut draft = Draft::default();
        let sources = self
            .edges
            .iter()
            .filter(|e| e.to == out.id)
            .map(|e| e.from)
            .collect::<BTreeSet<_>>();
        if sources.is_empty() {
            return Err("Подключите элементы к узлу «Модель FEM»".into());
        }
        for id in sources {
            let n = self.node(id)?;
            let grid = self.input(id, 0)?;
            let levels = self.input(id, 1)?;
            let x = |i: usize| grid.origin[0] + i as f64 * grid.dx;
            let y = |i: usize| grid.origin[1] + i as f64 * grid.dy;
            let mut zs = (0..levels.below)
                .map(|i| -((levels.below - i) as f64) * levels.basement_height)
                .collect::<Vec<_>>();
            zs.extend((0..=levels.above).map(|i| i as f64 * levels.height));
            draft.floors.extend(zs.iter().copied());
            let estimate = zs.len()
                * match n.kind {
                    NodeKind::Columns => (grid.nx + 1) * (grid.ny + 1),
                    NodeKind::Beams => grid.nx * (grid.ny + 1) + grid.ny * (grid.nx + 1),
                    NodeKind::Walls => 2 * (grid.nx + grid.ny),
                    _ => 1,
                };
            if draft.specs.len() + estimate > LIMIT {
                return Err(format!(
                    "Прототип ограничен {LIMIT} элементами. Уменьшите сетку или число этажей."
                ));
            }
            for (floor, &z) in zs.iter().enumerate() {
                let top = zs.get(floor + 1).copied().unwrap_or(z);
                let mut add = |part: String, kind, points| {
                    draft.specs.push(Spec {
                        key: format!("{id}:{}:{part}", floor as isize - levels.below as isize),
                        node: id,
                        kind,
                        points,
                        z,
                        top,
                        depth: n.depth,
                        width: n.width,
                        e: n.e,
                        nu: n.nu,
                    });
                };
                match n.kind {
                    NodeKind::Slabs => add(
                        "slab".into(),
                        Kind::Slab,
                        vec![
                            [x(0), y(0)],
                            [x(grid.nx), y(0)],
                            [x(grid.nx), y(grid.ny)],
                            [x(0), y(grid.ny)],
                        ],
                    ),
                    NodeKind::Columns if top > z => {
                        for i in 0..=grid.nx {
                            for j in 0..=grid.ny {
                                add(format!("{i}:{j}"), Kind::Column, vec![[x(i), y(j)]]);
                            }
                        }
                    }
                    NodeKind::Beams => {
                        for i in 0..grid.nx {
                            for j in 0..=grid.ny {
                                add(
                                    format!("x:{i}:{j}"),
                                    Kind::Beam,
                                    vec![[x(i), y(j)], [x(i + 1), y(j)]],
                                );
                            }
                        }
                        for j in 0..grid.ny {
                            for i in 0..=grid.nx {
                                add(
                                    format!("y:{i}:{j}"),
                                    Kind::Beam,
                                    vec![[x(i), y(j)], [x(i), y(j + 1)]],
                                );
                            }
                        }
                    }
                    NodeKind::Walls if top > z => {
                        for i in 0..grid.nx {
                            for (side, j) in [(0, 0), (1, grid.ny)] {
                                add(
                                    format!("x:{side}:{i}"),
                                    Kind::Support,
                                    vec![[x(i), y(j)], [x(i + 1), y(j)]],
                                );
                            }
                        }
                        for j in 0..grid.ny {
                            for (side, i) in [(0, 0), (1, grid.nx)] {
                                add(
                                    format!("y:{side}:{j}"),
                                    Kind::Support,
                                    vec![[x(i), y(j)], [x(i), y(j + 1)]],
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        draft.floors.sort_by(f64::total_cmp);
        draft.floors.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        if draft.floors.windows(2).any(|w| w[1] - w[0] < 100.) {
            return Err(
                "Этажные узлы задают несовместимые отметки: расстояние меньше 100 мм".into(),
            );
        }
        // Distinct graph branches must not silently create coincident structural members.
        let mut geometry = BTreeSet::new();
        for s in &draft.specs {
            let mut points = s
                .points
                .iter()
                .map(|p| (p[0].to_bits(), p[1].to_bits()))
                .collect::<Vec<_>>();
            if s.kind != Kind::Slab {
                points.sort();
            }
            let top = if matches!(s.kind, Kind::Support | Kind::Column) {
                s.top
            } else {
                s.z
            };
            if !geometry.insert((s.kind as usize, s.z.to_bits(), top.to_bits(), points)) {
                return Err(
                    "Ветви графа создают совпадающие элементы. Отключите повторную ветвь.".into(),
                );
            }
        }
        Ok(draft)
    }
}

fn contour(id: u64, s: &Spec, base: f64) -> Contour {
    Contour {
        auxiliary_style: None,
        name: format!("Генератор · {} · {id}", s.kind.label()),
        placement: Placement {
            slab: LevelRef {
                anchor: LevelAnchor::Bottom,
                offset_mm: s.z - base,
            },
            bottom: LevelRef {
                anchor: LevelAnchor::Bottom,
                offset_mm: s.z - base,
            },
            top: LevelRef {
                anchor: LevelAnchor::Bottom,
                offset_mm: s.top - base,
            },
            ..Default::default()
        },
        mesh_size_mm: 0.,
        column_angle: 0.,
        calculate_effective_length: false,
        restraint_mask: 4,
        use_foundation: false,
        foundation: None,
        grid: None,
        support_open: matches!(s.kind, Kind::Support | Kind::Beam),
        load: None,
        refinement: None,
        id,
        parent: None,
        kind: s.kind,
        points: s.points.clone(),
        curves: vec![],
    }
}
fn geometry_key(
    kind: Kind,
    points: &[Point],
    heights: &[f64],
) -> (usize, Vec<(i64, i64)>, Vec<i64>) {
    let quantize = |v: f64| (v * 1e6).round() as i64;
    let mut xy = points
        .iter()
        .map(|p| (quantize(p[0]), quantize(p[1])))
        .collect::<Vec<_>>();
    xy.sort();
    (
        kind as usize,
        xy,
        heights.iter().map(|v| quantize(*v)).collect(),
    )
}
impl App {
    pub(super) fn smoke_generator(&mut self) {
        self.contours.clear();
        self.drawing = None;
        self.underlays.clear();
        self.layers.clear();
        self.building = building::Building::default();
        self.stiffnesses = crate::plan_trace::stiffness::Library::default();
        self.generator = State::default();
        self.apply_generator().expect("generator smoke model");
        self.fit = true;
        self.generator.open = true;
        self.generator.selected = Some(1);
        self.generator.preview = Some(self.generator.data.evaluate());
    }
    /// Prepare the entire replacement before touching the app, then record one ordinary Undo.
    fn apply_generator(&mut self) -> Result<usize, String> {
        if self.load.is_some() || self.soil_editor_modified() {
            return Err("Сначала завершите текущую операцию".into());
        }
        let draft = self.generator.data.evaluate()?;
        let old_ids = self
            .generator
            .data
            .owned
            .values()
            .copied()
            .collect::<BTreeSet<_>>();
        let existing = self
            .contours
            .iter()
            .filter(|c| old_ids.contains(&c.id))
            .map(|c| (c.id, c.kind, c.placement.floor_group.is_some()))
            .collect::<Vec<_>>();
        for (id, kind, grouped) in existing {
            if self.kind_editing_blocked(kind) || self.movement_blocked(id) || grouped {
                return Err(format!(
                    "Элемент {} заблокирован или связан по этажам. Сначала снимите ограничение.",
                    id
                ));
            }
        }
        for c in &self.contours {
            if !old_ids.contains(&c.id)
                && (c.parent.is_some_and(|id| old_ids.contains(&id))
                    || c.placement
                        .rigid_link_targets
                        .is_some_and(|t| t.iter().any(|id| old_ids.contains(id))))
            {
                return Err(format!("Элемент {} зависит от генератора. Отсоедините зависимый элемент перед обновлением.",c.id));
            }
        }
        for s in &draft.specs {
            if self.kind_editing_blocked(s.kind) {
                return Err(format!("{}: редактирование заблокировано", s.kind.label()));
            }
        }
        let mut building = self.building.clone();
        building.enabled = true;
        let mut next_floor = building.floors.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let mut floor_ids = BTreeMap::new();
        let mut owned_floors = self.generator.data.floors.clone();
        for &z in &draft.floors {
            let id = if let Some(f) = building
                .floors
                .iter()
                .find(|f| (f.elevation_mm - z).abs() < 1e-6)
            {
                f.id
            } else {
                if building
                    .floors
                    .iter()
                    .any(|f| (f.elevation_mm - z).abs() < 100.)
                {
                    return Err(format!("Отметка {z} мм ближе 100 мм к существующему этажу"));
                }
                let id = next_floor;
                next_floor += 1;
                let h = draft
                    .floors
                    .iter()
                    .copied()
                    .find(|v| *v > z)
                    .map_or(3000., |top| top - z);
                building.floors.push(building::Floor {
                    id,
                    name: format!("Генератор · Z={z:.0}"),
                    elevation_mm: z,
                    height_mm: h,
                });
                owned_floors.insert(id);
                id
            };
            floor_ids.insert(z.to_bits(), id);
        }
        let mut library = self.stiffnesses.clone();
        let mut new_sections = BTreeSet::new();
        let mut section_for = BTreeMap::new();
        // Create fresh sections so parameters changed in the graph never alter a manual member sharing an old section.
        for s in &draft.specs {
            if section_for.contains_key(&s.node) {
                continue;
            }
            let n = self.generator.data.node(s.node)?;
            let section = library.add(
                n.kind.family(),
                Material {
                    e_mpa: s.e,
                    nu: s.nu,
                    thickness_mm: s.depth,
                    ..Default::default()
                },
            );
            let entry = library.entries.get_mut(&section).unwrap();
            entry.width_mm = s.width;
            entry.name = format!("Генератор · {} · узел {}", n.kind.label(), n.id);
            section_for.insert(s.node, section);
            new_sections.insert(section);
        }
        let mut next = self
            .next_id
            .max(self.contours.iter().map(|c| c.id).max().unwrap_or(0) + 1);
        let mut contours = self
            .contours
            .iter()
            .filter(|c| !old_ids.contains(&c.id))
            .cloned()
            .collect::<Vec<_>>();
        let manual_geometry = contours
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
                )
            })
            .map(|c| geometry_key(c.kind, &c.points, &self.source_heights(c)))
            .collect::<BTreeSet<_>>();
        let mut owned = BTreeMap::new();
        library.assignments.retain(|id, _| !old_ids.contains(id));
        library
            .contour_materials
            .retain(|id, _| !old_ids.contains(id));
        library
            .contour_designs
            .retain(|id, _| !old_ids.contains(id));
        building
            .contour_floors
            .retain(|id, _| !old_ids.contains(id));
        for s in &draft.specs {
            let id = if let Some(&id) = self.generator.data.owned.get(&s.key) {
                id
            } else {
                let id = next;
                next += 1;
                id
            };
            let floor = floor_ids[&s.z.to_bits()];
            let c = contour(id, s, building.floor(floor).elevation_mm);
            let heights = if matches!(s.kind, Kind::Support | Kind::Column) {
                vec![s.z, s.top]
            } else {
                vec![s.z]
            };
            if manual_geometry.contains(&geometry_key(c.kind, &c.points, &heights)) {
                return Err(format!(
                    "На этаже уже есть совпадающий элемент. Узел {} не применён.",
                    s.node
                ));
            }
            contours.push(c);
            owned.insert(s.key.clone(), id);
            building.contour_floors.insert(id, floor);
            library.assignments.insert(id, section_for[&s.node]);
        }
        let used_floors = building
            .contour_floors
            .values()
            .chain(building.underlay_floors.values())
            .copied()
            .chain(floor_ids.values().copied())
            .collect::<BTreeSet<_>>();
        building
            .floors
            .retain(|f| !owned_floors.contains(&f.id) || used_floors.contains(&f.id));
        owned_floors.retain(|id| building.floors.iter().any(|f| f.id == *id));
        if !building.floors.iter().any(|f| f.id == building.active) {
            building.active = building.floors[0].id;
        }
        building
            .hidden_floors
            .retain(|id| building.floors.iter().any(|f| f.id == *id));
        building
            .floors
            .sort_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm));
        building.validate()?;
        for id in &self.generator.data.sections {
            if !library.assignments.values().any(|v| v == id) {
                library.entries.remove(id);
                library.alternatives.remove(id);
                library.elastic_assignments.remove(id);
                library.design_assignments.remove(id);
                library.colors.remove(id);
            }
        }
        library.reconcile(&contours, &self.materials, &self.support_height.materials);
        library.split_legacy_entries();
        library.validate(&contours)?;
        self.push_generator_undo();
        self.contours = contours;
        self.building = building;
        self.stiffnesses = library;
        self.next_id = next;
        self.generator.data.owned = owned;
        self.generator.data.floors = owned_floors;
        self.generator.data.sections = new_sections;
        self.sync_building_objects();
        self.sync_stiffness_sources();
        self.select_only(None);
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        self.clear_mesh();
        self.status = format!(
            "Генератор: {} элементов. Для расчёта задайте опоры, нагрузки и постройте сетку.",
            draft.specs.len()
        );
        Ok(draft.specs.len())
    }
    pub(super) fn generator_window(&mut self, ctx: &egui::Context) {
        if !self.generator.open {
            return;
        }
        let mut state = std::mem::take(&mut self.generator);
        let mut open = true;
        let mut apply = false;
        egui::Window::new("Генератор · прототип").id(egui::Id::new("source_generator")).order(egui::Order::Foreground).open(&mut open).default_size([1120.,730.]).min_size([680.,500.]).resizable(true).show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.menu_button("Добавить узел",|ui|{for kind in [NodeKind::Grid,NodeKind::Levels,NodeKind::Slabs,NodeKind::Columns,NodeKind::Beams,NodeKind::Walls] {if ui.button(kind.label()).clicked() && state.data.nodes.len()<64 {let id=state.data.nodes.iter().map(|n|n.id).max().unwrap_or(0)+1;state.data.nodes.push(Node::new(id,kind,[80.-state.pan.x,80.-state.pan.y]));state.selected=Some(id);state.preview=None;ui.close_menu();}}});
                if ui.button("Предпросмотр").clicked() {state.preview=Some(state.data.evaluate());state.message.clear();}
                apply=ui.add_enabled(matches!(state.preview,Some(Ok(_))) && self.load.is_none(),egui::Button::new("Применить к модели")).clicked();
                if ui.button("Сбросить панораму").clicked() {state.pan=egui::Vec2::ZERO;}
            });
            ui.small("Тяните карточки · СКМ — панорама · щёлкните выход, затем вход того же цвета · ПКМ по входу — отсоединить");
            ui.separator();
            let height=(ui.available_height()-180.).max(240.);
            ui.horizontal_top(|ui|{
                let canvas_width=(ui.available_width()-235.).max(360.);
                let (rect,response)=ui.allocate_exact_size(egui::vec2(canvas_width,height),egui::Sense::click_and_drag());
                if response.dragged_by(egui::PointerButton::Middle) {state.pan+=response.drag_delta();}
                let painter=ui.painter().with_clip_rect(rect);painter.rect_filled(rect,4.,egui::Color32::from_rgb(20,25,31));
                let origin=rect.min+state.pan;
                let card=|n:&Node|egui::Rect::from_min_size(origin+egui::vec2(n.position[0],n.position[1]),egui::vec2(175.,112.));
                for edge in &state.data.edges {
                    let (Ok(a),Ok(b))=(state.data.node(edge.from),state.data.node(edge.to)) else {continue;};
                    let p=egui::pos2(card(a).right(),card(a).top()+55.);let q=egui::pos2(card(b).left(),card(b).top()+48.+edge.input as f32*27.);
                    wire(&painter,p,q,port_color(a.kind.output()));
                }
                if let Some(from)=state.pending.and_then(|id|state.data.node(id).ok()) {if let Some(p)=ctx.pointer_hover_pos().filter(|p|rect.contains(*p)) {wire(&painter,egui::pos2(card(from).right(),card(from).top()+55.),p,port_color(from.kind.output()));}}
                let mut connect=None;let mut disconnect=None;
                for n in &mut state.data.nodes {
                    let r=card(n);if !r.intersects(rect) {continue;}
                    let fill=if state.selected==Some(n.id) {egui::Color32::from_rgb(43,66,84)} else {egui::Color32::from_rgb(38,44,53)};
                    painter.rect_filled(r,6.,fill);painter.rect_stroke(r,6.,egui::Stroke::new(1.,port_color(n.kind.output())),egui::StrokeKind::Inside);
                    painter.text(r.min+egui::vec2(12.,15.),egui::Align2::LEFT_CENTER,format!("{} · {}",n.id,n.kind.label()),egui::FontId::proportional(14.),egui::Color32::WHITE);
                    let header=ui.interact(r.shrink2(egui::vec2(10.,0.)).intersect(egui::Rect::from_min_max(r.min,r.min+egui::vec2(r.width(),30.))).intersect(rect),egui::Id::new(("graph_node",n.id)),egui::Sense::click_and_drag());
                    if header.clicked() || header.drag_started() {state.selected=Some(n.id);}
                    if header.dragged_by(egui::PointerButton::Primary) {n.position[0]+=header.drag_delta().x;n.position[1]+=header.drag_delta().y;}
                    let desc=match n.kind {NodeKind::Grid=>format!("{} × {} пролёта\n{:.0} × {:.0} мм",n.nx,n.ny,n.dx,n.dy),NodeKind::Levels=>format!("{} надземных\n{} подземных",n.above,n.below),NodeKind::Output=>"Элементы в модель".into(),_=>format!("h = {:.0} мм",n.depth)};
                    painter.text(r.min+egui::vec2(20.,if n.kind.element() {100.} else {84.}),egui::Align2::LEFT_CENTER,desc,egui::FontId::proportional(12.),egui::Color32::LIGHT_GRAY);
                    for (input,&ty) in n.kind.inputs().iter().enumerate() {
                        let p=egui::pos2(r.left(),r.top()+48.+input as f32*27.);painter.circle_filled(p,5.,port_color(ty));
                        painter.text(p+egui::vec2(12.,0.),egui::Align2::LEFT_CENTER,port_label(ty),egui::FontId::proportional(11.),port_color(ty));
                        let resp=ui.interact(egui::Rect::from_center_size(p,egui::vec2(22.,22.)).intersect(rect),egui::Id::new(("graph_in",n.id,input)),egui::Sense::click());
                        if resp.clicked() {if let Some(from)=state.pending.take() {connect=Some((from,n.id,input));} else {state.selected=Some(n.id);}}
                        resp.on_hover_text(format!("Вход: {}",port_label(ty))).context_menu(|ui|{if ui.button("Отсоединить").clicked() {disconnect=Some((n.id,input));ui.close_menu();}});
                    }
                    if n.kind!=NodeKind::Output {
                        let p=egui::pos2(r.right(),r.top()+55.);painter.circle_filled(p,if state.pending==Some(n.id) {7.} else {5.},port_color(n.kind.output()));
                        if ui.interact(egui::Rect::from_center_size(p,egui::vec2(22.,22.)).intersect(rect),egui::Id::new(("graph_out",n.id)),egui::Sense::click()).on_hover_text(format!("Выход: {}",port_label(n.kind.output()))).clicked() {state.pending=if state.pending==Some(n.id) {None} else {Some(n.id)};}
                    }
                }
                if let Some((from,to,input))=connect {match state.data.connect(from,to,input) {Ok(())=>{state.preview=None;state.message.clear();},Err(e)=>state.message=e}}
                if let Some((to,input))=disconnect {state.data.edges.retain(|e|e.to!=to||e.input!=input);state.preview=None;}
                ui.vertical(|ui|{
                    ui.set_width(220.);egui::ScrollArea::vertical().max_height(height).show(ui,|ui|{
                        let mut changed=false;let mut remove=None;
                        if let Some(n)=state.selected.and_then(|id|state.data.nodes.iter_mut().find(|n|n.id==id)) {
                            ui.strong(format!("{} · {}",n.id,n.kind.label()));ui.separator();
                            match n.kind {
                                NodeKind::Grid=>{changed|=integer(ui,"Пролётов X",&mut n.nx,1..=30);changed|=integer(ui,"Пролётов Y",&mut n.ny,1..=30);changed|=number(ui,"Шаг X, мм",&mut n.dx,100.,100000.);changed|=number(ui,"Шаг Y, мм",&mut n.dy,100.,100000.);changed|=number(ui,"Начало X, мм",&mut n.origin[0],-1e7,1e7);changed|=number(ui,"Начало Y, мм",&mut n.origin[1],-1e7,1e7);},
                                NodeKind::Levels=>{changed|=integer(ui,"Надземных",&mut n.above,1..=100);changed|=integer(ui,"Подземных",&mut n.below,0..=20);changed|=number(ui,"Высота, мм",&mut n.height,100.,100000.);changed|=number(ui,"Подземный, мм",&mut n.basement_height,100.,100000.);ui.small("Плиты на всех границах этажей, включая нижнюю и кровлю.");},
                                NodeKind::Output=>{ui.label("Подключите выходы элементов. Вход принимает несколько ветвей.");},
                                _=>{changed|=number(ui,if n.kind==NodeKind::Slabs||n.kind==NodeKind::Walls {"Толщина, мм"} else {"Высота, мм"},&mut n.depth,100.,100000.);if matches!(n.kind,NodeKind::Columns|NodeKind::Beams) {changed|=number(ui,"Ширина, мм",&mut n.width,100.,10000.);}changed|=number(ui,"E, МПа",&mut n.e,1.,1e7);changed|=number(ui,"Пуассон",&mut n.nu,0.,0.49);ui.small("Плотность — из стандартного материала FEM. Опоры и нагрузки задаются после применения.");}
                            }
                            if n.kind!=NodeKind::Output && ui.button("Удалить узел").clicked() {remove=Some(n.id);}
                        } else {ui.label("Выберите заголовок узла для изменения параметров.");}
                        if let Some(id)=remove {state.data.nodes.retain(|n|n.id!=id);state.data.edges.retain(|e|e.from!=id&&e.to!=id);state.selected=None;state.pending=None;changed=true;}
                        if changed {state.preview=None;state.message.clear();}
                    });
                });
            });
            ui.separator();
            match &state.preview {
                Some(Ok(draft))=>{ui.horizontal(|ui|{preview(ui,draft);ui.vertical(|ui|{ui.strong(format!("{} элементов · {} отметок",draft.specs.len(),draft.floors.len()));for (kind,label) in [(Kind::Slab,"Плиты"),(Kind::Column,"Колонны"),(Kind::Beam,"Балки"),(Kind::Support,"Стены")] {let n=draft.specs.iter().filter(|s|s.kind==kind).count();if n>0 {ui.label(format!("{label}: {n}"));}}ui.small("Применение заменяет только элементы генератора. Ручные правки этих элементов будут заменены. Одно Ctrl+Z отменяет применение.");});});},
                Some(Err(e))=>{ui.colored_label(egui::Color32::LIGHT_RED,e);},
                None=>{ui.label("Нажмите «Предпросмотр», чтобы проверить граф. Исходная модель пока не изменяется.");}
            }
            if !state.message.is_empty() {ui.label(&state.message);}
        });
        state.open = open;
        self.generator = state;
        if apply {
            self.generator.message = match self.apply_generator() {
                Ok(n) => format!("Обновлено элементов: {n}"),
                Err(e) => e,
            };
        }
    }
}
fn port_label(t: u8) -> &'static str {
    match t {
        0 => "Сетка",
        1 => "Этажи",
        _ => "Элементы",
    }
}
fn port_color(t: u8) -> egui::Color32 {
    match t {
        0 => egui::Color32::from_rgb(77, 191, 234),
        1 => egui::Color32::from_rgb(214, 159, 79),
        _ => egui::Color32::from_rgb(116, 208, 148),
    }
}
fn wire(p: &egui::Painter, a: egui::Pos2, b: egui::Pos2, color: egui::Color32) {
    let bend = ((b.x - a.x).abs() * 0.5).max(35.);
    p.add(egui::epaint::CubicBezierShape::from_points_stroke(
        [a, a + egui::vec2(bend, 0.), b - egui::vec2(bend, 0.), b],
        false,
        egui::Color32::TRANSPARENT,
        egui::Stroke::new(2., color),
    ));
}
fn number(ui: &mut egui::Ui, label: &str, value: &mut f64, min: f64, max: f64) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(
            egui::DragValue::new(value)
                .range(min..=max)
                .speed(if max < 1. { 0.01 } else { 10. }),
        )
        .changed()
    })
    .inner
}
fn integer(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut usize,
    range: std::ops::RangeInclusive<usize>,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(value).range(range)).changed()
    })
    .inner
}
fn preview(ui: &mut egui::Ui, draft: &Draft) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(250., 135.), egui::Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    let project = |xy: Point, z: f64| {
        egui::pos2(
            (xy[0] - xy[1] * 0.65) as f32,
            ((xy[0] + xy[1]) * 0.22 - z * 0.8) as f32,
        )
    };
    let mut lines = vec![];
    for s in &draft.specs {
        if s.kind == Kind::Column {
            lines.push((project(s.points[0], s.z), project(s.points[0], s.top), 1));
        } else {
            for pair in s.points.windows(2) {
                lines.push((project(pair[0], s.z), project(pair[1], s.z), 0));
            }
            if s.kind == Kind::Slab {
                lines.push((
                    project(*s.points.last().unwrap(), s.z),
                    project(s.points[0], s.z),
                    0,
                ));
            }
            if s.kind == Kind::Support {
                for &pt in &s.points {
                    lines.push((project(pt, s.z), project(pt, s.top), 1));
                }
                lines.push((project(s.points[0], s.top), project(s.points[1], s.top), 0));
            }
        }
    }
    let mut bounds = egui::Rect::NOTHING;
    for &(a, b, _) in &lines {
        bounds.extend_with(a);
        bounds.extend_with(b);
    }
    if !bounds.is_finite() {
        return;
    }
    let scale = ((rect.width() - 16.) / bounds.width().max(1.))
        .min((rect.height() - 16.) / bounds.height().max(1.));
    let map = |pt: egui::Pos2| rect.center() + (pt - bounds.center()) * scale;
    for (a, b, t) in lines {
        p.line_segment(
            [map(a), map(b)],
            egui::Stroke::new(1., port_color(if t == 0 { 0 } else { 2 })),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generator_beams_walls_roundtrip_and_overlapping_branches() {
        let mut app = App::default();
        let data = &mut app.generator.data;
        data.nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Grid)
            .map(|n| {
                n.nx = 1;
                n.ny = 1;
            });
        data.nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Levels)
            .map(|n| {
                n.above = 1;
                n.below = 0;
            });
        for (id, kind) in [(6, NodeKind::Beams), (7, NodeKind::Walls)] {
            data.nodes.push(Node::new(id, kind, [0., 0.]));
            data.connect(1, id, 0).unwrap();
            data.connect(2, id, 1).unwrap();
            data.connect(id, 5, 0).unwrap();
        }
        assert_eq!(app.apply_generator().unwrap(), 18);
        assert_eq!(
            app.contours.iter().filter(|c| c.kind == Kind::Beam).count(),
            8
        );
        assert_eq!(
            app.contours
                .iter()
                .filter(|c| c.kind == Kind::Support)
                .count(),
            4
        );
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "graph-all.slab.zip".into(),
            )
            .unwrap();
        assert_eq!(restored.contours, app.contours);
        let data = &mut app.generator.data;
        let mut levels = Node::new(8, NodeKind::Levels, [0., 0.]);
        levels.above = 1;
        levels.below = 0;
        levels.height = 4000.;
        data.nodes.push(levels);
        data.nodes.push(Node::new(9, NodeKind::Slabs, [0., 0.]));
        data.connect(1, 9, 0).unwrap();
        data.connect(8, 9, 1).unwrap();
        data.connect(9, 5, 0).unwrap();
        assert!(data.evaluate().unwrap_err().contains("совпадающие"));
    }
    #[test]
    fn generator_typed_graph_evaluates_basements_and_rejects_bad_connections() {
        let mut data = Data::default();
        let draft = data.evaluate().unwrap();
        assert_eq!(draft.floors.len(), 18);
        assert_eq!(draft.floors[0], -6000.);
        assert_eq!(*draft.floors.last().unwrap(), 45000.);
        assert_eq!(
            draft
                .specs
                .iter()
                .filter(|s| s.kind == Kind::Column)
                .count(),
            204
        );
        assert_eq!(
            draft.specs.iter().filter(|s| s.kind == Kind::Slab).count(),
            18
        );
        assert!(data.connect(3, 1, 0).is_err());
        assert!(data.connect(1, 3, 1).is_err());
        data.edges.retain(|e| e.from != 2);
        assert!(data.evaluate().unwrap_err().contains("этажи"));
    }
    #[test]
    fn generator_apply_reapply_persistence_and_undo_preserve_identity() {
        let mut app = App::default();
        app.apply_generator().unwrap();
        let first = app.generator.data.owned.clone();
        let count = app.contours.len();
        let first_sections = app.stiffnesses.entries.len();
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, first);
        assert_eq!(app.contours.len(), count);
        assert_eq!(app.stiffnesses.entries.len(), first_sections);
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&bytes).unwrap(),
                "generator.slab.zip".into(),
            )
            .unwrap();
        restored.apply_generator().unwrap();
        assert_eq!(restored.generator.data.owned, first);
        assert_eq!(restored.contours.len(), count);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Grid)
            .unwrap()
            .dx = 5000.;
        let before = app.contours.clone();
        app.apply_generator().unwrap();
        assert_ne!(app.contours, before);
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours, before);
        assert_eq!(app.generator.data.owned, first);
    }
    #[test]
    fn generator_failed_apply_is_atomic_and_manual_elements_survive() {
        let mut app = App::default();
        app.apply_generator().unwrap();
        let mut manual = app.contours[0].clone();
        manual.id = app.next_id;
        app.next_id += 1;
        manual.points.iter_mut().for_each(|p| p[0] += 100000.);
        app.building
            .contour_floors
            .insert(manual.id, app.building.active);
        app.contours.push(manual.clone());
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::Levels)
            .unwrap()
            .above = 2;
        app.apply_generator().unwrap();
        assert!(app.contours.contains(&manual));
        assert_eq!(app.generator.data.owned.len(), 53);
        let id = *app.generator.data.owned.values().next().unwrap();
        app.contours
            .iter_mut()
            .find(|c| c.id == id)
            .unwrap()
            .placement
            .movement_locked = true;
        let bytes = serde_json::to_vec(&app.project_snapshot()).unwrap();
        assert!(app.apply_generator().is_err());
        assert_eq!(bytes, serde_json::to_vec(&app.project_snapshot()).unwrap());
    }
}
