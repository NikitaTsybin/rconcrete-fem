//! Typed source-model graph. Applied graphs update after edits, never from camera frames.
use super::*;
use crate::plan_trace::{
    fem::element::Material,
    model::{LevelAnchor, LevelRef, Placement},
    stiffness::Family,
    underlay,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[path = "generator_collection.rs"]
mod collection;
#[path = "generator_editor.rs"]
mod editor;
#[path = "generator_info.rs"]
mod info;
#[path = "generator_slabs.rs"]
mod slab_input;
pub(super) use collection::Collection;
#[path = "generator_binding.rs"]
mod binding;
#[path = "generator_parameters.rs"]
mod parameter;
#[path = "generator_profiles.rs"]
mod profiles;
#[path = "generator_values.rs"]
mod values;
#[path = "generator_wall_axes.rs"]
mod wall_axes;
use parameter::ParameterKey;
use values::{DataType, Value};
#[cfg(test)]
#[path = "generator_recognition_qa.rs"]
mod recognition_qa;
#[path = "generator_wall_join.rs"]
mod wall_join;

const LIMIT: usize = 10_000;
const MAX_NODES: usize = 384;
const MAX_EDGES: usize = 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum NodeKind {
    InfoPanel,
    ParameterAccess,
    DxfImport,
    LayerFilter,
    DxfWalls,
    Grid,
    Levels,
    Slabs,
    Columns,
    Beams,
    Walls,
    Output,
    Integer,
    Float,
    Boolean,
    Text,
    List,
    Point,
    Vector,
    Components,
    Move,
    Rotate,
    Reverse,
    Explode,
    Merge,
    Select,
    GeometryFilter,
    Length,
    ExtendWalls,
    TrimWalls,
}
impl NodeKind {
    fn label(self) -> &'static str {
        match self {
            Self::InfoPanel => "Информационная панель",
            Self::ParameterAccess => "Доступ к параметру",
            Self::DxfImport => "Импорт DXF/DWG",
            Self::LayerFilter => "Фильтр слоя",
            Self::DxfWalls => "Стены",
            Self::Grid => "Сетка",
            Self::Levels => "Этажи",
            Self::Slabs => "Плиты",
            Self::Columns => "Колонны",
            Self::Beams => "Балки",
            Self::Walls => "Стены по периметру",
            Self::Output => "Модель FEM",
            Self::Integer => "Целое число",
            Self::Float => "Вещественное число",
            Self::Boolean => "Логическое значение",
            Self::Text => "Строка",
            Self::List => "Список",
            Self::Point => "Точка XYZ",
            Self::Vector => "Вектор XYZ",
            Self::Components => "Компоненты XYZ",
            Self::Move => "Перенос",
            Self::Rotate => "Поворот",
            Self::Reverse => "Реверс линии",
            Self::Explode => "Разобрать полилинию",
            Self::Merge => "Объединить списки",
            Self::Select => "Выбор по индексам",
            Self::GeometryFilter => "Фильтр геометрии",
            Self::Length => "Длина линии",
            Self::ExtendWalls => "Дотягивание",
            Self::TrimWalls => "Подрезка",
        }
    }
    fn element(self) -> bool {
        matches!(
            self,
            Self::Slabs | Self::Columns | Self::Beams | Self::Walls | Self::DxfWalls
        )
    }
    fn output(self) -> DataType {
        self.outputs().first().copied().unwrap_or(DataType::Any)
    }
    fn transforms_elements(self) -> bool {
        matches!(self, Self::Move | Self::ExtendWalls | Self::TrimWalls)
    }
    fn outputs(self) -> &'static [DataType] {
        use DataType::*;
        match self {
            Self::InfoPanel => &[],
            Self::ParameterAccess => &[Parameter],
            Self::DxfImport
            | Self::LayerFilter
            | Self::Rotate
            | Self::Reverse
            | Self::Explode
            | Self::GeometryFilter => &[Lines],
            Self::Move => &[Movable],
            Self::Grid => &[Grid],
            Self::Levels => &[Levels],
            Self::Integer => &[Int],
            Self::Float => &[Float],
            Self::Boolean => &[Bool],
            Self::Text => &[Text],
            Self::List => &[List],
            Self::Merge | Self::Select => &[Any],
            Self::Point => &[Points],
            Self::Vector => &[Vectors],
            Self::Components => &[Float, Float, Float],
            Self::Length => &[List],
            Self::Slabs => &[Elements, Lines],
            Self::Walls | Self::DxfWalls | Self::ExtendWalls | Self::TrimWalls => &[WallElements],
            _ => &[Elements],
        }
    }
    fn output_label(self, output: usize) -> &'static str {
        match (self, output) {
            (Self::Slabs, 0) => "Элементы",
            (Self::Slabs, 1) => "Внешние контуры",
            (Self::Components, 0) => "X",
            (Self::Components, 1) => "Y",
            (Self::Components, 2) => "Z",
            _ => self.outputs().get(output).map_or("Данные", |ty| ty.label()),
        }
    }
    // Legacy slot IDs remain stable for lossless project migration and internal evaluation.
    fn inputs(self) -> &'static [DataType] {
        use DataType::*;
        match self {
            Self::ParameterAccess => &[Any],
            Self::InfoPanel => &[Any],
            Self::Slabs => &[Grid, Levels, Lines, Lines, Float, Parameter],
            Self::DxfWalls => &[Lines, Float, Float, Parameter],
            Self::Columns => &[ColumnGeometry, Levels, Float, Float, Parameter],
            Self::Beams => &[Grid, Levels, Float, Float, Parameter],
            Self::Walls => &[Grid, Levels, Float, Parameter],
            Self::Grid => &[Float, Float, Int, Int, Parameter],
            Self::Levels => &[Float, Int, Int, Parameter],
            Self::Point | Self::Vector => &[Float, Float, Float, Parameter],
            Self::Move => &[Movable, Vectors, Parameter],
            Self::ExtendWalls | Self::TrimWalls => &[WallElements, Parameter],
            Self::Rotate => &[Lines, Float, Points, Parameter],
            Self::LayerFilter | Self::GeometryFilter => &[Lines, Parameter],
            Self::Select => &[Any, Parameter],
            Self::DxfImport
            | Self::Integer
            | Self::Float
            | Self::Boolean
            | Self::Text
            | Self::List => &[Parameter],
            Self::Reverse | Self::Explode | Self::Length => &[Lines],
            Self::Merge | Self::Components => &[Any],
            Self::Output => &[Elements],
        }
    }
    fn visible_inputs(self) -> Vec<usize> {
        (0..self.inputs().len())
            .filter(|i| parameter::legacy_key(self, *i).is_none())
            .collect()
    }
    fn parameter_port(self) -> Option<usize> {
        self.inputs().iter().position(|t| *t == DataType::Parameter)
    }
    fn input_label(self, input: usize) -> &'static str {
        match (self, input) {
            (Self::ParameterAccess, 0) => "Значение",
            (Self::Columns, 0) => "Точки / сечения",
            (Self::Point | Self::Vector, 0) => "X",
            (Self::Point | Self::Vector, 1) => "Y",
            (Self::Point | Self::Vector, 2) => "Z",
            (Self::Grid, 0) => "Шаг X, мм",
            (Self::Grid, 1) => "Шаг Y, мм",
            (Self::Grid, 2) => "Пролётов X",
            (Self::Grid, 3) => "Пролётов Y",
            (Self::Levels, 0) => "Высота, мм",
            (Self::Levels, 1) => "Надземных",
            (Self::Levels, 2) => "Подземных",
            (Self::Rotate, 1) => "Угол, град",
            (Self::Rotate, 2) => "Центр",
            (Self::Slabs, 2) => "Контуры",
            (Self::Slabs, 3) => "Отверстия",
            (Self::Slabs, 4) | (Self::DxfWalls, 2) | (Self::Walls, 2) => "Толщина, мм",
            (Self::DxfWalls, 1) => "Высота, мм",
            (Self::Columns | Self::Beams, 2) => "Ширина, мм",
            (Self::Columns | Self::Beams, 3) => "Сечение h, мм",
            _ => self.inputs().get(input).map_or("Данные", |t| t.label()),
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
    #[serde(default = "enabled_by_default")]
    enabled: bool,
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
    #[serde(default)]
    underlay: Option<u64>,
    #[serde(default, skip_serializing_if = "no_coordinate_rounding")]
    coordinate_step_mm: f64,
    /// None selects every layer; an empty set selects none.
    #[serde(default)]
    layers: Option<BTreeSet<String>>,
    #[serde(default)]
    target_floors: BTreeSet<u64>,
    #[serde(default)]
    z_offset: f64,
    #[serde(default)]
    value: values::Parameters,
    #[serde(default)]
    parameter: Option<ParameterKey>,
    #[serde(skip)]
    level_source: Option<u64>,
}
impl Node {
    fn new(id: u64, kind: NodeKind, position: [f32; 2]) -> Self {
        Self {
            id,
            enabled: true,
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
            underlay: None,
            coordinate_step_mm: 0.,
            layers: None,
            target_floors: BTreeSet::new(),
            z_offset: 0.,
            value: values::Parameters::default(),
            parameter: None,
            level_source: None,
        }
    }
}
fn no_coordinate_rounding(step: &f64) -> bool {
    *step == 0.
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Edge {
    from: u64,
    to: u64,
    input: usize,
    #[serde(default)]
    output: usize,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Data {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    #[serde(default)]
    owned: BTreeMap<String, u64>,
    #[serde(default)]
    applied: bool,
    #[serde(default)]
    applied_revision: u64,
    #[serde(default)]
    applied_graph: Option<editor::Snapshot>,
    #[serde(default)]
    reserved: BTreeMap<String, u64>,
    #[serde(default)]
    floors: BTreeSet<u64>,
    #[serde(default)]
    sections: BTreeSet<u64>,
    #[serde(skip)]
    resolved: bool,
}
impl Default for Data {
    fn default() -> Self {
        Self {
            nodes: vec![
                Node::new(1, NodeKind::Grid, [25., 40.]),
                Node::new(2, NodeKind::Levels, [25., 280.]),
                Node::new(3, NodeKind::Slabs, [290., 40.]),
                Node::new(4, NodeKind::Columns, [290., 280.]),
                Node::new(5, NodeKind::Output, [555., 125.]),
            ],
            edges: vec![
                Edge {
                    output: 0,
                    from: 1,
                    to: 3,
                    input: 0,
                },
                Edge {
                    output: 0,
                    from: 2,
                    to: 3,
                    input: 1,
                },
                Edge {
                    output: 0,
                    from: 1,
                    to: 4,
                    input: 0,
                },
                Edge {
                    output: 0,
                    from: 2,
                    to: 4,
                    input: 1,
                },
                Edge {
                    output: 0,
                    from: 3,
                    to: 5,
                    input: 0,
                },
                Edge {
                    output: 0,
                    from: 4,
                    to: 5,
                    input: 0,
                },
            ],
            owned: Default::default(),
            applied: false,
            applied_revision: 0,
            applied_graph: None,
            reserved: Default::default(),
            floors: Default::default(),
            sections: Default::default(),
            resolved: false,
        }
    }
}
#[derive(Clone, Debug)]
struct Spec {
    receives_wind: bool,
    key: String,
    parent_key: Option<String>,
    node: u64,
    kind: Kind,
    points: Vec<Point>,
    curves: Vec<model::Curve>,
    closed: bool,
    floor_z: f64,
    z: f64,
    top: f64,
    depth: f64,
    width: f64,
    e: f64,
    nu: f64,
    angle: f64,
    section_shape: Option<profiles::SectionShape>,
}
impl Spec {
    fn translate(&mut self, [dx, dy, dz]: [f64; 3]) -> Result<(), String> {
        let shift = |p: &mut Point| {
            p[0] += dx;
            p[1] += dy;
        };
        self.points.iter_mut().for_each(shift);
        for curve in &mut self.curves {
            curve.map(shift);
        }
        self.z += dz;
        self.top += dz;
        if self
            .points
            .iter()
            .flatten()
            .copied()
            .chain([self.z, self.top])
            .any(|v| !v.is_finite() || v.abs() > 1e8)
        {
            return Err("Координаты результата переноса вне допустимого диапазона".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default)]
struct Draft {
    specs: Vec<Spec>,
    floors: Vec<f64>,
    source_layers: usize,
    notes: Vec<String>,
}
#[derive(Clone, Debug)]
struct DxfGeometry {
    block_instance: Option<usize>,
    source: u64,
    index: usize,
    token: String,
    layer: String,
    points: Vec<Point>,
    curves: Vec<model::Curve>,
    closed: bool,
}
#[derive(Default)]
pub(super) struct State {
    pub data: Data,
    pub open: bool,
    active_id: u64,
    name: String,
    stored: Vec<collection::Named>,
    category: values::Category,
    selected: Option<u64>,
    editor: editor::Editor,
    preview: Option<Result<Draft, String>>,
    message: String,
    source_preview: Option<Result<Draft, String>>,
    inspections: BTreeMap<u64, Result<info::Inspection, String>>,
    inspection_sources: Vec<(u64, [u64; 5], usize)>,
    layer_cache: BTreeMap<u64, BTreeSet<String>>,
    binding: binding::Binding,
}
fn enabled_by_default() -> bool {
    true
}
impl State {
    pub(super) fn max_underlay_reference(&self) -> u64 {
        self.data
            .max_underlay_reference()
            .max(self.editor.max_underlay_reference())
            .max(
                self.stored
                    .iter()
                    .map(|e| e.graph.max_underlay_reference())
                    .max()
                    .unwrap_or(0),
            )
    }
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
    pub(super) fn max_underlay_reference(&self) -> u64 {
        self.nodes
            .iter()
            .filter_map(|n| n.underlay)
            .max()
            .unwrap_or(0)
    }
    fn dxf_template(&mut self, source: Option<u64>, floor: u64) {
        let mut import = Node::new(1, NodeKind::DxfImport, [25., 60.]);
        import.underlay = source;
        let mut walls = Node::new(3, NodeKind::DxfWalls, [455., 60.]);
        walls.target_floors.insert(floor);
        self.nodes = vec![
            import,
            Node::new(2, NodeKind::LayerFilter, [240., 60.]),
            walls,
            Node::new(4, NodeKind::Output, [670., 60.]),
        ];
        self.edges = vec![
            Edge {
                output: 0,
                from: 1,
                to: 2,
                input: 0,
            },
            Edge {
                output: 0,
                from: 2,
                to: 3,
                input: 0,
            },
            Edge {
                output: 0,
                from: 3,
                to: 4,
                input: 0,
            },
        ];
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.len() > MAX_NODES || self.edges.len() > MAX_EDGES || self.owned.len() > LIMIT
        {
            return Err("Граф генератора слишком большой".into());
        }
        let mut ids = BTreeSet::new();
        for n in &self.nodes {
            if n.id == 0
                || n.id == u64::MAX
                || !n.enabled && !n.kind.element()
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
                || !n.z_offset.is_finite()
                || n.z_offset.abs() > 1e7
                || n.target_floors.len() > 500
                || n.underlay.is_some_and(|id| id == 0 || id == u64::MAX)
                || !(0. ..=1000.).contains(&n.coordinate_step_mm)
                || !n.value.valid()
                || n.layers.as_ref().is_some_and(|layers| {
                    layers.len() > 10000 || layers.iter().any(|l| l.len() > 4096)
                })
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
            if a.kind == NodeKind::InfoPanel
                || (a.kind == NodeKind::Output && b.kind != NodeKind::InfoPanel)
                || !self.ports_match(a.id, edge.output, b.id, edge.input)
                || !links.insert((edge.from, edge.output, edge.to, edge.input))
            {
                return Err("Несовместимые или повторные связи генератора".into());
            }
            if !matches!(b.kind, NodeKind::Output | NodeKind::Merge)
                && b.kind.parameter_port() != Some(edge.input)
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
        for n in &self.nodes {
            let mut queue = vec![n.id];
            let mut visited = BTreeSet::new();
            while let Some(id) = queue.pop() {
                for e in self.edges.iter().filter(|e| e.from == id) {
                    if e.to == n.id {
                        return Err("Цикл в графе генератора".into());
                    }
                    if visited.insert(e.to) {
                        queue.push(e.to);
                    }
                }
            }
        }
        self.validate_parameter_bindings()?;
        self.validate_binding()?;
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
    fn input_edge(&self, id: u64, port: usize) -> Option<&Edge> {
        self.edges.iter().find(|e| e.to == id && e.input == port)
    }
    fn input(&self, id: u64, port: usize) -> Result<&Node, String> {
        self.input_edge(id, port)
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
    fn output_type(&self, mut id: u64, mut port: usize) -> Option<DataType> {
        for _ in 0..self.nodes.len() {
            let ty = *self.node(id).ok()?.kind.outputs().get(port)?;
            if ty != DataType::Movable {
                return Some(ty);
            }
            let Some(edge) = self.input_edge(id, 0) else {
                break;
            };
            (id, port) = (edge.from, edge.output);
        }
        Some(DataType::Movable)
    }
    fn connect(&mut self, from: u64, to: u64, input: usize) -> Result<(), String> {
        self.connect_at(from, 0, to, input)
    }
    fn connect_at(
        &mut self,
        from: u64,
        output: usize,
        to: u64,
        input: usize,
    ) -> Result<(), String> {
        let before = self.clone();
        let result = (|| {
            let a = self.node(from)?;
            let b = self.node(to)?;
            if a.kind == NodeKind::InfoPanel
                || (a.kind == NodeKind::Output && b.kind != NodeKind::InfoPanel)
                || !self.ports_match(from, output, to, input)
            {
                return Err("Несовместимые типы портов".into());
            }
            if !matches!(b.kind, NodeKind::Output | NodeKind::Merge)
                && b.kind.parameter_port() != Some(input)
            {
                self.edges.retain(|e| e.to != to || e.input != input);
            }
            if !self
                .edges
                .iter()
                .any(|e| e.from == from && e.output == output && e.to == to && e.input == input)
            {
                self.edges.push(Edge {
                    from,
                    to,
                    input,
                    output,
                });
            }
            self.default_parameter_choice(from)?;
            self.validate()
        })();
        if result.is_err() {
            *self = before;
        }
        result
    }
    fn evaluate(&self) -> Result<Draft, String> {
        self.evaluate_with(&[], &building::Building::default())
    }
    fn evaluate_with(
        &self,
        underlays: &[underlay::Underlay],
        building: &building::Building,
    ) -> Result<Draft, String> {
        self.validate()?;
        let resolved = self.resolved_parameters(underlays)?;
        if resolved != *self {
            return resolved.evaluate_with(underlays, building);
        }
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
        if sources.is_empty() && !self.applied && self.owned.is_empty() {
            return Err("Подключите элементы к узлу «Модель FEM»".into());
        }
        let mut routes = BTreeMap::<u64, Vec<(u64, Vec<&Node>)>>::new();
        for terminal in sources {
            let mut source = self.node(terminal)?;
            let mut transforms = Vec::new();
            while source.kind.transforms_elements() {
                transforms.push(source);
                source = self.input(source.id, 0).map_err(|_| {
                    format!(
                        "Узел «{}»: подключите вход {}",
                        source.kind.label(),
                        source.kind.input_label(0)
                    )
                })?;
            }
            if !source.kind.element() {
                return Err("К узлу «Модель FEM» подключаются элементы".into());
            }
            routes
                .entry(source.id)
                .or_default()
                .push((terminal, transforms));
        }
        for (id, mut branches) in routes {
            let source = self.node(id)?;
            if !source.enabled {
                continue;
            }
            branches.sort_by_key(|(terminal, _)| (*terminal != id, *terminal));
            for (index, (terminal, transforms)) in branches.into_iter().enumerate() {
                let start = draft.specs.len();
                self.append_elements(source, underlays, building, &mut draft)?;
                for transform in transforms.into_iter().rev() {
                    let elements = &mut draft.specs[start..];
                    if transform.kind == NodeKind::Move {
                        for spec in elements {
                            spec.translate(transform.value.xyz)?;
                        }
                    } else {
                        let count = wall_join::edit_ends(
                            elements,
                            transform.kind == NodeKind::ExtendWalls,
                            transform.value.wall_end_tolerance_mm,
                        );
                        draft.notes.push(format!(
                            "{} · изменено концов стен: {count}",
                            transform.kind.label()
                        ));
                    }
                }
                for spec in &mut draft.specs[start..] {
                    if index > 0 {
                        let suffix = format!(":move:{terminal}");
                        spec.key.push_str(&suffix);
                        if let Some(parent) = &mut spec.parent_key {
                            parent.push_str(&suffix);
                        }
                    }
                }
            }
        }
        if draft.specs.len() > LIMIT {
            return Err(format!("Генератор ограничен {LIMIT} элементами"));
        }
        for s in &mut draft.specs {
            if s.kind == Kind::Column && s.section_shape.is_none() {
                let (shape, angle) = profiles::canonical_rectangle(s.width, s.depth, s.angle);
                let (w, h) = shape.dimensions();
                s.width = w;
                s.depth = h;
                s.angle = angle;
                s.section_shape = Some(shape);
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

    fn append_elements(
        &self,
        n: &Node,
        underlays: &[underlay::Underlay],
        building: &building::Building,
        draft: &mut Draft,
    ) -> Result<(), String> {
        let id = n.id;
        if n.kind == NodeKind::Columns && self.input(id, 0)?.kind.output() != DataType::Grid {
            let part = self.columns_from_geometry(n, underlays, building)?;
            draft.specs.extend(part.specs);
            draft.floors.extend(part.floors);
            draft.notes.extend(part.notes);
            return Ok(());
        }
        if n.kind == NodeKind::DxfWalls {
            let part = self.walls_from_geometry(n, underlays, building)?;
            draft.specs.extend(part.specs);
            draft.floors.extend(part.floors);
            draft.notes.extend(part.notes);
            if draft.specs.len() > LIMIT {
                return Err(format!("Генератор ограничен {LIMIT} элементами"));
            }
            return Ok(());
        }
        if n.kind == NodeKind::Slabs && self.slab_uses_contours(id) {
            let part = self.slabs_from_contours(n, underlays, building)?;
            draft.specs.extend(part.specs);
            draft.floors.extend(part.floors);
            if draft.specs.len() > LIMIT {
                return Err(format!("Генератор ограничен {LIMIT} элементами"));
            }
            return Ok(());
        }
        let grid = self.input(id, 0)?;
        let x = |i: usize| grid.origin[0] + i as f64 * grid.dx;
        let y = |i: usize| grid.origin[1] + i as f64 * grid.dy;
        let floors = self.floor_levels(n, building)?;
        draft.floors.extend(floors.iter().map(|(_, z, _)| *z));
        let estimate = floors.len()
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
        for (floor_key, base, top_base) in floors {
            let z = base + n.z_offset;
            let top = top_base + n.z_offset;
            let mut add = |part: String, kind, points| {
                draft.specs.push(Spec {
                    receives_wind: kind == Kind::Slab && n.value.receives_wind,
                    key: format!("{id}:{floor_key}:{part}"),
                    parent_key: None,
                    node: id,
                    kind,
                    points,
                    curves: vec![],
                    closed: kind == Kind::Slab,
                    floor_z: base,
                    z,
                    top,
                    depth: n.depth,
                    width: n.width,
                    e: n.e,
                    nu: n.nu,
                    angle: if kind == Kind::Column {
                        n.value.column_angle_deg.to_radians()
                    } else {
                        0.
                    },
                    section_shape: None,
                });
            };
            match n.kind {
                NodeKind::Slabs => add("slab".into(), Kind::Slab, grid_slab_outline(grid)),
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
        Ok(())
    }
    /// Resolve references on explicit evaluation only. Display flags never change graph input.
    fn raw_dxf_geometry(
        &self,
        id: u64,
        underlays: &[underlay::Underlay],
    ) -> Result<Vec<DxfGeometry>, String> {
        let mut current = self.node(id)?;
        let mut seen = BTreeSet::new();
        let mut filters = Vec::new();
        loop {
            if !seen.insert(current.id) {
                return Err("Цикл в графе генератора".into());
            }
            match current.kind {
                NodeKind::LayerFilter => {
                    if let Some(layers) = &current.layers {
                        filters.push(layers);
                    }
                    current = self.input(current.id, 0)?;
                }
                NodeKind::DxfImport => break,
                _ => return Err("Фильтру слоя нужны линии из «Импорт DXF/DWG»".into()),
            }
        }
        let source = current
            .underlay
            .and_then(|id| underlays.iter().find(|u| u.id == id))
            .ok_or_else(|| {
                format!(
                    "Узел {}: выберите существующую подложку DXF/DWG из проекта",
                    current.id
                )
            })?;
        let underlay::Data::Dxf(drawing) = &source.data else {
            return Err("Выбранная подложка не является DXF/DWG".into());
        };
        let recovered_blocks = if drawing.path_blocks.is_none() {
            drawing.recover_path_blocks()
        } else {
            None
        };
        let blocks = drawing.path_blocks.as_ref().or(recovered_blocks.as_ref());
        let step = current.coordinate_step_mm;
        let coordinate = |q| {
            let p = source.point(q);
            if step > 0. {
                p.map(|v| (v / step).round() * step)
            } else {
                p
            }
        };
        let mut result = Vec::new();
        let mut vertices = 0usize;
        for (index, p) in drawing.paths.iter().enumerate() {
            if !filters.iter().all(|layers| layers.contains(&p.layer)) || p.points.len() < 2 {
                continue;
            }
            if p.closed && p.points.len() < 3 {
                return Err(format!(
                    "DXF/DWG, слой {}: у замкнутой полилинии меньше трёх вершин",
                    p.layer
                ));
            }
            vertices = vertices
                .saturating_add(p.points.len())
                .saturating_add(p.curves.iter().map(|c| c.controls().len()).sum::<usize>());
            if result.len() >= LIMIT || vertices > 200_000 {
                return Err("Слишком много линий DXF/DWG: сузьте фильтр слоёв".into());
            }
            let mut curves = p.curves.clone();
            // A nonuniform scale turns circles into ellipses; retain the DXF's sampled path.
            if source.scale != source.scale_y.unwrap_or(source.scale)
                && curves.iter().any(|c| matches!(c, model::Curve::Arc(_)))
            {
                curves.clear();
            }
            for curve in &mut curves {
                curve.map(|q| *q = coordinate(*q));
            }
            let mut points = p.points.iter().copied().map(coordinate).collect::<Vec<_>>();
            if points
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1e8)
            {
                return Err("Некорректные координаты линий DXF/DWG".into());
            }
            if step > 0. {
                points.dedup();
                if p.closed && points.first() == points.last() {
                    points.pop();
                }
                if points.len() < if p.closed { 3 } else { 2 }
                    || curves.iter().any(|c| {
                        matches!(c, model::Curve::Line(a, b) if a == b)
                            || matches!(c, model::Curve::Arc(_) if c.arc_dimensions().is_none())
                    })
                {
                    return Err(format!(
                        "DXF/DWG, слой {}, линия {}: уменьшите шаг округления, чтобы сохранить геометрию",
                        p.layer, index + 1
                    ));
                }
            }
            if points
                .windows(2)
                .any(|w| (w[0][0] - w[1][0]).hypot(w[0][1] - w[1][1]) < 1e-6)
            {
                return Err(format!(
                    "DXF/DWG, слой {}: совпадающие соседние вершины линии {}",
                    p.layer,
                    index + 1
                ));
            }
            result.push(DxfGeometry {
                block_instance: blocks.and_then(|m| m.get(&index)).copied(),
                source: source.id,
                index,
                token: format!("{}:{}", source.id, index),
                layer: p.layer.clone(),
                points,
                curves,
                closed: p.closed,
            });
        }
        Ok(result)
    }
    fn dxf_layers(&self, id: u64, underlays: &[underlay::Underlay]) -> BTreeSet<String> {
        let Ok(node) = self.node(id) else {
            return BTreeSet::new();
        };
        let geometry = if node.kind == NodeKind::DxfImport {
            self.dxf_geometry(id, underlays)
        } else {
            self.geometry_input(id, 0, underlays)
        };
        geometry
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.layer)
            .collect()
    }
}

fn grid_slab_outline(grid: &Node) -> Vec<Point> {
    let [x0, y0] = grid.origin;
    let x1 = x0 + grid.nx as f64 * grid.dx;
    let y1 = y0 + grid.ny as f64 * grid.dy;
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

fn contour(id: u64, s: &Spec, base: f64) -> Contour {
    Contour {
        auxiliary_style: None,
        name: format!("Генератор · {} · {id}", s.kind.label()),
        placement: Placement {
            receives_wind: s.receives_wind,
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
        column_angle: s.angle,
        calculate_effective_length: false,
        restraint_mask: 4,
        use_foundation: false,
        foundation: None,
        grid: None,
        support_open: matches!(s.kind, Kind::Support | Kind::Beam) && !s.closed,
        load: None,
        refinement: None,
        id,
        parent: None,
        kind: s.kind,
        points: s.points.clone(),
        curves: s.curves.clone(),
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
        for (id, kind) in [
            (6, NodeKind::DxfImport),
            (7, NodeKind::LayerFilter),
            (8, NodeKind::DxfWalls),
            (9, NodeKind::Beams),
            (10, NodeKind::Walls),
            (11, NodeKind::InfoPanel),
        ] {
            let mut node = Node::new(id, kind, [0., 0.]);
            if kind == NodeKind::DxfWalls {
                node.target_floors.insert(self.building.active);
            }
            self.generator.data.nodes.push(node);
        }
        for (i, id) in [1, 2, 3, 4, 6, 7, 8, 9, 10, 5, 11].into_iter().enumerate() {
            self.generator
                .data
                .nodes
                .iter_mut()
                .find(|n| n.id == id)
                .unwrap()
                .position = [25. + 235. * (i % 4) as f32, 40. + 210. * (i / 4) as f32];
        }
        self.generator.editor.zoom = 0.8;
        self.fit = true;
        self.generator.open = true;
        self.generator.data.connect(1, 11, 0).unwrap();
        self.generator.selected = Some(11);
        self.generator.preview = Some(self.generator.data.evaluate());
        if let Ok(mode) = std::env::var("FEM_GENERATOR_SMOKE") {
            if mode == "off" || mode == "source" {
                self.generator.set_node_enabled(4, false);
                self.update_live_generator()
                    .expect("generator disabled-branch smoke");
                if mode == "source" {
                    self.generator.open = false;
                    self.properties.open = true;
                    self.select_only(
                        self.contours
                            .iter()
                            .find(|c| self.building.owner(c.id) == self.building.active)
                            .map(|c| c.id),
                    );
                }
            }
        }
    }
    /// Prepare the entire replacement before touching the app, then record one ordinary Undo.
    fn apply_generator(&mut self) -> Result<usize, String> {
        self.generator.ensure_active();
        if self.input_locked
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
            || self.mesh_job.is_some()
            || self.drag.is_some()
            || self.mode.is_some()
            || self.arc_placement.is_some()
            || self.scaling_op.is_some()
            || self.underlay_drag.is_some()
            || self.load.is_some()
            || self.soil_editor_modified()
        {
            return Err("Сначала завершите текущую операцию".into());
        }
        let effective = self.generator.data.resolved_parameters(&self.underlays)?;
        let draft = effective.evaluate_with(&self.underlays, &self.building)?;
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
        let user_locked = self.user_movement_locked_contours();
        for (id, kind, grouped) in existing {
            if self.kind_editing_blocked(kind) || user_locked.contains(&id) || grouped {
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
        let mut section_for = Vec::with_capacity(draft.specs.len());
        let mut section_cache = BTreeMap::new();
        let mut plain_sections = BTreeMap::new();
        for s in &draft.specs {
            let n = effective.node(s.node)?;
            if let Some(shape) = &s.section_shape {
                let key = (s.node, s.width.to_bits(), s.depth.to_bits());
                let record = if let Some(record) = section_cache.get(&key) {
                    *record
                } else {
                    let matched = library
                        .entries
                        .iter()
                        .filter_map(|(&id, e)| {
                            shape
                                .compatible(e, n.value.section_tolerance_mm)
                                .map(|delta| (id, delta))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
                    let (section, delta) = if let Some(found) = matched {
                        found
                    } else {
                        let id = library.add(
                            Family::Column,
                            Material {
                                e_mpa: s.e,
                                nu: s.nu,
                                thickness_mm: s.depth,
                                ..Default::default()
                            },
                        );
                        let e = library.entries.get_mut(&id).unwrap();
                        e.width_mm = s.width;
                        let dimension = |value| {
                            format!("{value:.3}")
                                .trim_end_matches('0')
                                .trim_end_matches('.')
                                .to_owned()
                        };
                        e.name = format!(
                            "Прямоугольник {} × {} мм",
                            dimension(s.width),
                            dimension(s.depth)
                        );
                        new_sections.insert(id);
                        (id, 0.)
                    };
                    if self.generator.data.sections.contains(&section) {
                        new_sections.insert(section);
                    }
                    let physical = crate::plan_trace::stiffness::ElasticMaterial {
                        e_mpa: s.e,
                        nu: s.nu,
                        rho: Material::default().weight,
                    };
                    let material = library
                        .elastic
                        .iter()
                        .find(|(_, m)| m.primary == physical && m.alternative == physical)
                        .map(|(&id, _)| id)
                        .unwrap_or_else(|| {
                            library.import_named_material(
                                crate::plan_trace::stiffness::NamedMaterial {
                                    name: format!("Генератор E={} ν={}", s.e, s.nu),
                                    primary: physical,
                                    alternative: physical,
                                    concrete: None,
                                },
                                None,
                            )
                        });
                    let record = (section, delta, Some(material));
                    section_cache.insert(key, record);
                    record
                };
                section_for.push(record);
            } else if matches!(s.kind, Kind::Slab | Kind::Support) {
                let mat = library.plate_material(Material {
                    e_mpa: s.e,
                    nu: s.nu,
                    thickness_mm: s.depth,
                    ..Default::default()
                });
                section_for.push((0, 0., Some(mat)));
            } else {
                let section = if let Some(&id) = plain_sections.get(&(s.node, s.depth.to_bits())) {
                    id
                } else {
                    let id = library.add(
                        n.kind.family(),
                        Material {
                            e_mpa: s.e,
                            nu: s.nu,
                            thickness_mm: s.depth,
                            ..Default::default()
                        },
                    );
                    let entry = library.entries.get_mut(&id).unwrap();
                    entry.width_mm = s.width;
                    entry.name = format!("Генератор · {} · узел {}", n.kind.label(), n.id);
                    new_sections.insert(id);
                    plain_sections.insert((s.node, s.depth.to_bits()), id);
                    id
                };
                section_for.push((section, 0., None));
            }
        }
        let mut next = self
            .next_id
            .max(self.generator.max_reserved_id().saturating_add(1))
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
            .plate_thickness_mm
            .retain(|id, _| !old_ids.contains(id));
        library
            .contour_materials
            .retain(|id, _| !old_ids.contains(id));
        library
            .contour_designs
            .retain(|id, _| !old_ids.contains(id));
        building
            .contour_floors
            .retain(|id, _| !old_ids.contains(id));
        for (spec_index, s) in draft.specs.iter().enumerate() {
            let id = if let Some(&id) = self
                .generator
                .data
                .owned
                .get(&s.key)
                .or_else(|| self.generator.data.reserved.get(&s.key))
            {
                id
            } else {
                let id = next;
                next += 1;
                id
            };
            let floor = floor_ids[&s.floor_z.to_bits()];
            if self
                .contours
                .iter()
                .any(|c| c.id == id && !old_ids.contains(&id))
            {
                return Err(format!(
                    "ID {id}, сохранённый генератором, занят другим элементом"
                ));
            }
            let mut c = contour(id, s, building.floor(floor).elevation_mm);
            c.column_angle = (s.angle + section_for[spec_index].1).rem_euclid(std::f64::consts::PI);
            c.parent =
                s.parent_key
                    .as_ref()
                    .map(|key| {
                        owned.get(key).copied().ok_or_else(|| {
                            format!("Узел {}: не найдена родительская плита", s.node)
                        })
                    })
                    .transpose()?;
            c.rebuild().map_err(|e| format!("Узел {}: {e}", s.node))?;
            model::validate_candidate(&contours, &c)
                .map_err(|e| format!("Узел {}: {e}", s.node))?;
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
            if s.kind != Kind::Hole {
                if matches!(s.kind, Kind::Slab | Kind::Support) {
                    library.plate_thickness_mm.insert(id, s.depth);
                } else {
                    library.assignments.insert(id, section_for[spec_index].0);
                }
                if let Some(material) = section_for[spec_index].2 {
                    library.contour_materials.insert(id, material);
                }
            }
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
        let mut reserved = self.generator.data.reserved.clone();
        reserved.extend(self.generator.data.owned.clone());
        reserved.extend(owned.clone());
        let nodes = self
            .generator
            .data
            .nodes
            .iter()
            .map(|n| n.id)
            .collect::<BTreeSet<_>>();
        reserved.retain(|key, _| binding::source_node(key).is_some_and(|id| nodes.contains(&id)));
        if reserved.len() > LIMIT * 4 {
            return Err("Слишком много сохранённых связей элементов генератора".into());
        }
        self.push_generator_undo();
        self.contours = contours;
        self.building = building;
        self.stiffnesses = library;
        self.next_id = next;
        self.generator.data.owned = owned;
        self.generator.data.reserved = reserved;
        self.generator.data.applied = true;
        self.generator.data.applied_revision = self.generator.data.graph_signature();
        self.generator.data.applied_graph = Some(editor::Snapshot::new(&self.generator.data));
        self.generator.data.floors = owned_floors;
        self.generator.data.sections = new_sections;
        self.generator.remember_applied();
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
            self.generator_live_tick(ctx);
            return;
        }
        self.generator.ensure_active();
        if let Err(e) = self.generator.data.upgrade_parameter_ports() {
            self.generator.message = e;
        }
        let mut state = std::mem::take(&mut self.generator);
        let sources = self
            .underlays
            .iter()
            .map(|u| {
                (
                    u.id,
                    [
                        u.scale.to_bits(),
                        u.scale_y.unwrap_or(u.scale).to_bits(),
                        u.angle_rad.to_bits(),
                        u.origin[0].to_bits(),
                        u.origin[1].to_bits(),
                    ],
                    match &u.data {
                        underlay::Data::Dxf(d) => d.paths.len(),
                        _ => 0,
                    },
                )
            })
            .collect::<Vec<_>>();
        if state.inspection_sources != sources {
            state.inspections.clear();
            state.layer_cache.clear();
            state.inspection_sources = sources;
        }
        for node in state
            .data
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::InfoPanel)
        {
            if !state.inspections.contains_key(&node.id) {
                state.inspections.insert(
                    node.id,
                    state
                        .data
                        .inspect_input(node.id, &self.underlays, &self.building),
                );
            }
        }

        let mut open = true;
        let mut apply = false;
        let response=egui::Window::new(format!("Генератор · {}",state.name)).id(egui::Id::unique("source_generator")).order(egui::Order::Foreground).open(&mut open).default_size([1120.,730.]).min_size([680.,500.]).resizable(true).show(ctx,|ui|{
            ui.set_min_size(ui.available_size());
            values::ribbon(ui,&mut state,&self.underlays,self.building.active);
            ui.horizontal_wrapped(|ui|{
                ui.menu_button("Шаблоны",|ui|{if ui.button("Стены из DXF/DWG").on_hover_text("Заменить граф цепочкой: импорт DXF/DWG, фильтр слоя, стены, модель FEM. Модель изменится только после применения.").clicked() {
                    state.checkpoint();
                    let source=self.underlays.iter().find(|u|matches!(u.data,underlay::Data::Dxf(_))).map(|u|u.id);
                    state.data.dxf_template(source,self.building.active);state.select_node(1,egui::Modifiers::NONE);state.editor.cancel_link();state.editor.placement=None;state.editor.reset_view();state.changed();ui.close();
                }});
                if ui.button("Предпросмотр").clicked() {state.source_preview=None;state.preview=Some(state.data.evaluate_with(&self.underlays,&self.building));state.message.clear();}
                let selected_source=state.selected.and_then(|id| {
                    let node=state.data.node(id).ok()?;
                    (0..node.kind.outputs().len()).find(|&port|matches!(state.data.output_type(id,port),Some(DataType::Lines|DataType::Any))).map(|port|(id,port))
                });
                if ui.add_enabled(selected_source.is_some(),egui::Button::new("Выход узла")).clicked() {
                    let (id,port)=selected_source.unwrap();
                    state.preview=None;state.source_preview=Some(state.data.geometry_output(id,port,&self.underlays).map(source_draft));state.message.clear();
                }
                apply=ui.add_enabled(matches!(state.preview,Some(Ok(_))) && self.load.is_none(),egui::Button::new("Применить к модели")).clicked();
                editor::toolbar(ui,&mut state);
            });
            if let Some(node) = &state.editor.placement {
                ui.small(format!("{} · ЛКМ — разместить на холсте · Esc или ПКМ — отменить", node.kind.label()));
            } else {
                ui.small("ЛКМ — узел / связь · Shift — добавить, Ctrl — убрать · Delete — удалить · СКМ — панорама · колесо — зум · перетащите между портами для соединения");
            }
            ui.separator();
            let footer=if matches!(state.preview,Some(Ok(_)))||matches!(state.source_preview,Some(Ok(_))) {160.}else{46.};
            let height=(ui.available_height()-footer-if state.message.is_empty(){0.}else{22.}).max(160.);
            ui.horizontal_top(|ui|{
                let canvas_width=(ui.available_width()-INSPECTOR_WIDTH-ui.spacing().item_spacing.x).max(350.);
                editor::canvas(ui,&mut state,egui::vec2(canvas_width,height));
                ui.vertical(|ui| {
                    ui.set_width(INSPECTOR_WIDTH);
                    egui::ScrollArea::vertical().id_salt("generator_properties").max_height(height)
                        .show(ui, |ui| generator_properties(ui, &mut state, &self.underlays, &self.building.floors));
                });
            });
            ui.separator();
            if let Some(result)=&state.source_preview {
                match result {
                    Ok(draft)=>{ui.horizontal(|ui|{preview(ui,draft);ui.vertical(|ui|{ui.strong(format!("Линий: {} · слоёв: {}",draft.specs.len(),draft.source_layers));ui.small("Выход выбранного узла. «Предпросмотр» проверяет всю цепочку до модели FEM.");});});},
                    Err(e)=>{ui.colored_label(egui::Color32::LIGHT_RED,e);}
                }
            }
            match &state.preview {
                Some(Ok(draft))=>{ui.horizontal(|ui|{preview(ui,draft);ui.vertical(|ui|{ui.strong(format!("{} элементов · {} отметок",draft.specs.len(),draft.floors.len()));for (kind,label) in [(Kind::Slab,"Плиты"),(Kind::Column,"Колонны"),(Kind::Beam,"Балки"),(Kind::Support,"Стены")] {let n=draft.specs.iter().filter(|s|s.kind==kind).count();if n>0 {ui.label(format!("{label}: {n}"));}}for note in &draft.notes{ui.label(note);}
                    ui.small("Созданные элементы редактируются через узлы. После первого применения изменения графа обновляют модель автоматически. Ctrl+Z отменяет обновление.");});});},
                Some(Err(e))=>{ui.colored_label(egui::Color32::LIGHT_RED,e);},
                None if state.data.applied=>{ui.label("Элементы связаны с узлами. Завершённые правки графа обновляют модель автоматически.");}
                None=>{ui.label("Нажмите «Предпросмотр», чтобы проверить граф. Исходная модель пока не изменяется.");}
            }
            if !state.message.is_empty() {ui.label(&state.message);}
        });
        if let Some(response) = response {
            state.editor.window_rect = response.response.rect;
        }
        if open {
            editor::keyboard(ctx, &mut state);
        }
        let undo_model = std::mem::take(&mut state.editor.request_model_undo);
        if !open {
            state.editor.placement = None;
        }
        state.open = open;
        self.generator = state;
        if undo_model {
            self.undo();
        }
        if apply {
            self.generator.message = match self.apply_generator() {
                Ok(n) => {
                    self.generator.editor.clear_history();
                    self.generator.editor.model_undo = true;
                    format!("Обновлено элементов: {n}")
                }
                Err(e) => e,
            };
        }
        self.generator_live_tick(ctx);
    }
}
fn generator_properties(
    ui: &mut egui::Ui,
    state: &mut State,
    underlays: &[underlay::Underlay],
    floors: &[building::Floor],
) {
    let interacting = ui.input(|i| i.pointer.primary_down() || i.pointer.any_pressed())
        || ui.ctx().egui_wants_keyboard_input();
    if interacting && !state.editor.parameter_editing && state.editor.parameter_before.is_none() {
        state.editor.parameter_before = Some(editor::Snapshot::new(&state.data));
    }
    let mut changed = false;
    let mut remove = None;
    if let Some((id, kind)) = state
        .selected
        .and_then(|id| state.data.node(id).ok().map(|n| (id, n.kind)))
    {
        ui.strong(format!("{} · {}", id, kind.label()));
        ui.separator();
        if kind == NodeKind::LayerFilter && !state.layer_cache.contains_key(&id) {
            state
                .layer_cache
                .insert(id, state.data.dxf_layers(id, underlays));
        }
        property_table(ui, |ui| {
            if kind == NodeKind::ParameterAccess {
                parameter::controls(ui, state, id);
                return;
            }
            let node = state.data.nodes.iter_mut().find(|n| n.id == id).unwrap();
            if kind.element() {
                changed |= property_row(ui, "Включён", |ui| {
                    ui.checkbox(&mut node.enabled, "").changed()
                });
            }
            match kind {
                NodeKind::DxfImport => {
                    changed |= property_row(ui, "Подложка", |ui| {
                        let mut changed = false;
                        egui::ComboBox::from_id_salt("generator_dxf_source")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(
                                node.underlay
                                    .and_then(|id| underlays.iter().find(|u| u.id == id))
                                    .map_or("Выберите DXF/DWG", |u| u.name.as_str()),
                            )
                            .show_ui(ui, |ui| {
                                for u in underlays
                                    .iter()
                                    .filter(|u| matches!(u.data, underlay::Data::Dxf(_)))
                                {
                                    changed |= ui
                                        .selectable_value(&mut node.underlay, Some(u.id), &u.name)
                                        .changed();
                                }
                            });
                        changed
                    });
                    changed |=
                        property_row(ui, "Округление координат, мм", |ui| {
                            ui.add(
                                mini_fem::numeric::drag(&mut node.coordinate_step_mm)
                                    .range(0. ..=1000.)
                                    .speed(0.1)
                                    .max_decimals(3),
                            )
                            .on_hover_text(
                                "Шаг округления координат на выходе узла. 0 — без округления.",
                            )
                            .changed()
                        });
                }
                NodeKind::LayerFilter => {
                    changed |= property_row(ui, "Слои", |ui| {
                        layer_selection(ui, node, &state.layer_cache[&id])
                    });
                }
                NodeKind::Grid => {
                    changed |= integer(ui, "Пролётов X", &mut node.nx, 1..=30);
                    changed |= integer(ui, "Пролётов Y", &mut node.ny, 1..=30);
                    changed |= number(ui, "Шаг X, мм", &mut node.dx, 100., 100000.);
                    changed |= number(ui, "Шаг Y, мм", &mut node.dy, 100., 100000.);
                    changed |= number(ui, "Начало X, мм", &mut node.origin[0], -1e7, 1e7);
                    changed |= number(ui, "Начало Y, мм", &mut node.origin[1], -1e7, 1e7);
                }
                NodeKind::Levels => {
                    changed |= integer(ui, "Надземных", &mut node.above, 1..=100);
                    changed |= integer(ui, "Подземных", &mut node.below, 0..=20);
                    changed |= number(ui, "Высота, мм", &mut node.height, 100., 100000.);
                    changed |= number(
                        ui,
                        "Подземный, мм",
                        &mut node.basement_height,
                        100.,
                        100000.,
                    );
                    ui.small("Плиты на всех границах этажей, включая нижнюю и кровлю.");
                }
                NodeKind::InfoPanel => {
                    if ui.button("Обновить данные").clicked() {
                        state.inspections.remove(&id);
                    }
                    if let Some(result) = state.inspections.get(&id) {
                        info::show(ui, result);
                    }
                }
                NodeKind::Output => {
                    ui.label("Подключите выходы элементов. Вход принимает несколько ветвей.");
                }
                _ if !kind.element() => changed |= values::parameters(ui, node),
                _ => changed |= element_properties(ui, node, floors),
            }
        });
        if kind != NodeKind::Output && ui.button("Удалить узел").clicked() {
            remove = Some(id);
        }
    } else {
        ui.label("Выберите узел для редактирования параметров.");
    }
    if let Some(id) = remove {
        state.select_node(id, egui::Modifiers::NONE);
        state.delete_selection();
    }
    if changed {
        if !state.editor.parameter_editing {
            if let Some(before) = state.editor.parameter_before.take() {
                state.editor.record(before);
            }
        }
        state.editor.parameter_editing = interacting;
        state.changed();
    }
    if !interacting {
        state.editor.parameter_editing = false;
        state.editor.parameter_before = None;
    }
}

fn element_properties(ui: &mut egui::Ui, node: &mut Node, floors: &[building::Floor]) -> bool {
    let mut changed = property_row(ui, "Этажи", |ui| {
        let mut changed = false;
        for floor in floors {
            let mut checked = node.target_floors.contains(&floor.id);
            if ui.checkbox(&mut checked, &floor.name).changed() {
                if checked {
                    node.target_floors.insert(floor.id);
                } else {
                    node.target_floors.remove(&floor.id);
                }
                changed = true;
            }
        }
        if node.kind == NodeKind::DxfWalls
            && node
                .target_floors
                .iter()
                .any(|id| !floors.iter().any(|f| f.id == *id))
            && ui.small_button("Убрать удалённые этажи").clicked()
        {
            node.target_floors
                .retain(|id| floors.iter().any(|f| f.id == *id));
            changed = true;
        }
        changed
    });
    let dxf_walls = node.kind == NodeKind::DxfWalls;
    changed |= number(
        ui,
        if dxf_walls {
            "Низ от этажа, мм"
        } else {
            "Смещение, мм"
        },
        &mut node.z_offset,
        -1e7,
        1e7,
    );
    if node.kind == NodeKind::Slabs {
        changed |= property_row(ui, "Воспринимает ветер", |ui| {
            ui.checkbox(&mut node.value.receives_wind, "").changed()
        });
    }
    if dxf_walls {
        changed |= property_row(ui, "Распознавать толщину", |ui| {
            ui.checkbox(&mut node.value.recognize_wall_thickness, "")
                .on_hover_text(
                    "По замкнутому габариту определяются толщина до 1 мм и средняя линия.",
                )
                .changed()
        });
        if node.value.recognize_wall_thickness {
            changed |= number(
                ui,
                "Допуск, мм",
                &mut node.value.section_tolerance_mm,
                0.01,
                10.,
            );
        }
        changed |= number(ui, "Высота стены, мм", &mut node.height, 100., 100000.);
    }
    if node.kind == NodeKind::Columns {
        changed |= number(
            ui,
            "Угол сечения, град",
            &mut node.value.column_angle_deg,
            -1e9,
            1e9,
        );
        changed |= number(
            ui,
            "Допуск распознавания, мм",
            &mut node.value.section_tolerance_mm,
            0.01,
            10.,
        );
    }
    let label = if matches!(
        node.kind,
        NodeKind::Slabs | NodeKind::Walls | NodeKind::DxfWalls
    ) {
        "Толщина, мм"
    } else {
        "Высота, мм"
    };
    changed |= number(ui, label, &mut node.depth, 100., 100000.);
    if matches!(node.kind, NodeKind::Columns | NodeKind::Beams) {
        changed |= number(ui, "Ширина, мм", &mut node.width, 100., 10000.);
    }
    changed |= number(ui, "E, МПа", &mut node.e, 1., 1e7);
    changed |= number(ui, "Пуассон", &mut node.nu, 0., 0.49);
    if node.kind == NodeKind::Columns {
        ui.small("Точки используют сечение из свойств. Замкнутые контуры задают размеры и поворот прямоугольных сечений.");
    }
    changed
}

fn ports_compatible(from: NodeKind, to: NodeKind, input: usize) -> bool {
    ports_compatible_at(from, 0, to, input)
}
fn ports_compatible_at(from: NodeKind, output: usize, to: NodeKind, input: usize) -> bool {
    from.outputs()
        .get(output)
        .zip(to.inputs().get(input))
        .is_some_and(|(a, b)| b.accepts(*a))
}
fn port_label(t: DataType) -> &'static str {
    t.label()
}
fn layer_selection(ui: &mut egui::Ui, node: &mut Node, available: &BTreeSet<String>) -> bool {
    let mut changed = false;
    let count = node
        .layers
        .as_ref()
        .map_or(available.len(), |s| s.intersection(available).count());
    let title = if available.is_empty() {
        "Нет входных слоёв".into()
    } else if node.layers.is_none() {
        format!("Все слои ({count})")
    } else {
        format!("Слои: {count} из {}", available.len())
    };
    egui::ComboBox::from_id_salt(("generator_layers", node.id))
        .width(ui.available_width())
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .selected_text(title)
        .show_ui(ui, |ui| {
            ui.set_min_width(180.);
            let mut all = node.layers.is_none();
            if ui.checkbox(&mut all, "Все входные слои").changed() {
                node.layers = if all { None } else { Some(available.clone()) };
                changed = true;
            }
            if ui.button("Ни одного").clicked() {
                node.layers = Some(BTreeSet::new());
                changed = true;
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for layer in available {
                        let mut on = node.layers.as_ref().is_none_or(|s| s.contains(layer));
                        if ui.checkbox(&mut on, layer).changed() {
                            let selected = node.layers.get_or_insert_with(|| available.clone());
                            if on {
                                selected.insert(layer.clone());
                            } else {
                                selected.remove(layer);
                            }
                            changed = true;
                        }
                    }
                });
        });
    if available.is_empty() {
        ui.small("На входе нет линий. Подключите источник или проверьте предыдущий фильтр.");
    }
    if node
        .layers
        .as_ref()
        .is_some_and(|s| s.iter().any(|l| !available.contains(l)))
    {
        ui.small("Часть выбранных слоёв отсутствует на входе.");
        if ui.small_button("Убрать недоступные").clicked() {
            node.layers
                .as_mut()
                .unwrap()
                .retain(|l| available.contains(l));
            changed = true;
        }
    }
    changed
}
fn port_color(t: DataType) -> egui::Color32 {
    t.color()
}
const INSPECTOR_WIDTH: f32 = 292.;

fn property_width_id() -> egui::Id {
    egui::Id::unique("generator_property_width")
}

fn property_width(ui: &egui::Ui) -> f32 {
    ui.data(|data| data.get_temp(property_width_id()))
        .unwrap_or(132_f32)
        .clamp(72., ui.available_width().max(180.) - 108.)
}

fn property_row<T>(ui: &mut egui::Ui, label: &str, value: impl FnOnce(&mut egui::Ui) -> T) -> T {
    let width = property_width(ui);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(label).wrap());
            },
        );
        let width = ui.available_width();
        ui.vertical(|ui| {
            ui.set_width(width);
            value(ui)
        })
        .inner
    })
    .inner
}

fn property_table(ui: &mut egui::Ui, rows: impl FnOnce(&mut egui::Ui)) {
    let width = property_width(ui);
    let start = ui.next_widget_position();
    let x = start.x + width + ui.spacing().item_spacing.x * 0.5;
    let max_width = ui.available_width().max(180.) - 108.;
    property_row(ui, "Параметр", |ui| ui.strong("Значение"));
    ui.separator();
    rows(ui);
    let end_y = ui.cursor().top();
    let hit = egui::Rect::from_min_max(egui::pos2(x - 3., start.y), egui::pos2(x + 3., end_y));
    let divider = ui
        .interact(
            hit,
            ui.make_persistent_id("property_divider"),
            egui::Sense::drag(),
        )
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if divider.dragged() {
        let delta = ui.input(|input| input.pointer.delta().x);
        ui.data_mut(|data| {
            data.insert_temp(property_width_id(), (width + delta).clamp(72., max_width))
        });
    }
    let stroke = if divider.hovered() || divider.dragged() {
        ui.visuals().widgets.hovered.fg_stroke
    } else {
        ui.visuals().widgets.noninteractive.bg_stroke
    };
    ui.painter().vline(x, start.y..=end_y, stroke);
}

fn number(ui: &mut egui::Ui, label: &str, value: &mut f64, min: f64, max: f64) -> bool {
    property_row(ui, label, |ui| {
        ui.add(
            mini_fem::numeric::drag(value)
                .range(min..=max)
                .speed(if max < 1. { 0.01 } else { 10. }),
        )
        .changed()
    })
}
fn integer(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut usize,
    range: std::ops::RangeInclusive<usize>,
) -> bool {
    property_row(ui, label, |ui| {
        ui.add(mini_fem::numeric::drag(value).range(range)).changed()
    })
}
fn source_draft(paths: Vec<DxfGeometry>) -> Draft {
    let source_layers = paths
        .iter()
        .map(|p| &p.layer)
        .collect::<BTreeSet<_>>()
        .len();
    Draft {
        notes: vec![],
        source_layers,
        floors: vec![],
        specs: paths
            .into_iter()
            .map(|p| Spec {
                receives_wind: false,
                key: String::new(),
                parent_key: None,
                node: 0,
                kind: Kind::Beam,
                points: p.points,
                curves: p.curves,
                closed: p.closed,
                floor_z: 0.,
                z: 0.,
                top: 0.,
                depth: 0.,
                width: 0.,
                e: 0.,
                nu: 0.,
                angle: 0.,
                section_shape: None,
            })
            .collect(),
    }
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
    // The thumbnail must stay cheap even for the largest accepted graph.
    for s in draft
        .specs
        .iter()
        .step_by(draft.specs.len().div_ceil(100).max(1))
    {
        let stride = s.points.len().div_ceil(16).max(1);
        let mut points = s.points.iter().step_by(stride).copied().collect::<Vec<_>>();
        if let Some(&last) = s.points.last() {
            if points.last() != Some(&last) {
                points.push(last);
            }
        }
        if s.kind == Kind::Column {
            lines.push((project(s.points[0], s.z), project(s.points[0], s.top), 1));
        } else {
            for pair in points.windows(2) {
                lines.push((project(pair[0], s.z), project(pair[1], s.z), 0));
            }
            if s.closed {
                lines.push((
                    project(*s.points.last().unwrap(), s.z),
                    project(s.points[0], s.z),
                    0,
                ));
            }
            if s.kind == Kind::Support {
                for &pt in &points {
                    lines.push((project(pt, s.z), project(pt, s.top), 1));
                }
                for pair in points.windows(2) {
                    lines.push((project(pair[0], s.top), project(pair[1], s.top), 0));
                }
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
            egui::Stroke::new(
                1.,
                port_color(if t == 0 {
                    DataType::Grid
                } else {
                    DataType::Elements
                }),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dxf_app() -> App {
        let mut app = App::new_project();
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Второй".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let path = |layer: &str, points, curves| import::Path2 {
            layer: layer.into(),
            points,
            curves,
            closed: false,
            color: crate::plan_trace::source_dxf::Color::Aci(7),
        };
        let arc = model::Curve::Arc([[0., 0.], [500., 500.], [1000., 0.]]);
        app.underlays.push(underlay::Underlay {
            id: 17,
            name: "Генератор.dxf".into(),
            visible: false,
            transparency: 0.,
            origin: [200., 400.],
            scale: 2.,
            scale_y: None,
            angle_rad: std::f64::consts::FRAC_PI_2,
            data: underlay::Data::Dxf(Drawing {
                paths: vec![
                    path("WALL", vec![[0., 0.], [1000., 0.]], vec![]),
                    path("WALL", vec![[0., 0.], [500., 500.], [1000., 0.]], vec![arc]),
                    path("TEXT", vec![[0., 2000.], [1000., 2000.]], vec![]),
                ],
                unit_mm: 1.,
                ..Default::default()
            }),
        });
        app.sync_building_objects();
        app.generator.data.dxf_template(Some(17), 1);
        let filter = app
            .generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::LayerFilter)
            .unwrap();
        filter.layers = Some(BTreeSet::from(["WALL".into()]));
        let wall = app
            .generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.kind == NodeKind::DxfWalls)
            .unwrap();
        wall.target_floors.insert(2);
        wall.z_offset = -100.;
        wall.height = 3200.;
        wall.depth = 250.;
        app
    }
    #[test]
    fn generator_dxf_filters_transform_arcs_floors_reapply_and_undo() {
        let mut app = dxf_app();
        assert_eq!(
            app.generator.data.dxf_layers(2, &app.underlays),
            BTreeSet::from(["WALL".into(), "TEXT".into()])
        );
        let paths = app.generator.data.dxf_geometry(2, &app.underlays).unwrap();
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0].points[0], [200., 400.]);
        assert!((paths[0].points[1][1] - 2400.).abs() < 1e-9);
        assert!(matches!(paths[1].curves[0], model::Curve::Arc(_)));
        assert_eq!(app.apply_generator().unwrap(), 4);
        let original = app.contours.clone();
        let owned = app.generator.data.owned.clone();
        for c in &app.contours {
            assert_eq!(c.kind, Kind::Support);
            let base = app.building.floor(app.building.owner(c.id)).elevation_mm;
            assert_eq!(app.source_heights(c), vec![base - 100., base + 3100.]);
            assert_eq!(app.stiffnesses.plate_thickness_mm[&c.id], 250.);
        }
        app.apply_generator().unwrap();
        assert_eq!(app.generator.data.owned, owned);
        let json = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&json).unwrap(),
                "dxf-walls.slab.zip".into(),
            )
            .unwrap();
        restored.apply_generator().unwrap();
        assert_eq!(restored.contours, original);
        app.underlays[0].origin[0] += 500.;
        app.apply_generator().unwrap();
        assert_ne!(app.contours, original);
        assert_eq!(app.generator.data.owned, owned);
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours, original);
        // Applying always re-resolves the source, even with an old successful preview.
        app.underlays.clear();
        assert!(app.apply_generator().is_err());
        assert_eq!(app.contours, original);
        app.append_dxf(Drawing {
            name: "Новый.dxf".into(),
            unit_mm: 1.,
            ..Default::default()
        });
        assert!(app.underlays[0].id > 17);
        assert!(app.apply_generator().is_err());
        assert_eq!(app.contours, original);
    }
    #[test]
    fn generator_dxf_window_renders_each_node_and_empty_scene_without_applying() {
        let mut app = dxf_app();
        app.generator.open = true;
        let ctx = egui::Context::default();
        for id in [1, 2, 3, 4] {
            app.generator.selected = Some(id);
            let output = crate::plan_trace::headless::pass(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 900.),
                    )),
                    ..Default::default()
                },
                |ctx| app.generator_window(ctx),
            );
            assert!(!output.shapes.is_empty());
            assert!(app.contours.is_empty());
        }
        app.generator.source_preview = Some(Ok(source_draft(Vec::new())));
        let _ = crate::plan_trace::headless::pass(&ctx, Default::default(), |ctx| {
            app.generator_window(ctx)
        });
        assert!(app.contours.is_empty());
    }
    #[test]
    fn generator_dxf_empty_filters_missing_floors_and_cycles_are_rejected_atomically() {
        let mut app = dxf_app();
        let before = app.contours.clone();
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .layers = Some(BTreeSet::new());
        assert!(app
            .generator
            .data
            .dxf_geometry(2, &app.underlays)
            .unwrap()
            .is_empty());
        assert!(app.apply_generator().unwrap_err().contains("ни одной"));
        assert_eq!(app.contours, before);
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .layers = None;
        app.generator
            .data
            .nodes
            .iter_mut()
            .find(|n| n.id == 3)
            .unwrap()
            .target_floors
            .insert(999);
        assert!(app.apply_generator().unwrap_err().contains("удалён"));
        assert_eq!(app.contours, before);
        app.generator
            .data
            .nodes
            .push(Node::new(5, NodeKind::LayerFilter, [0., 0.]));
        app.generator.data.connect(2, 5, 0).unwrap();
        let edges = app.generator.data.edges.clone();
        assert!(app
            .generator
            .data
            .connect(5, 2, 0)
            .unwrap_err()
            .contains("Цикл"));
        assert_eq!(app.generator.data.edges, edges);
    }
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
