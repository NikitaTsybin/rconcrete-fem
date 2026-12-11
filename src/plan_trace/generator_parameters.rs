//! Property bindings are graph data; all node-specific settings remain in the property panel.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) enum ParameterKey {
    ReceivesWind,
    RecognizeThickness,
    ColumnAngle,
    GeometryTolerance,
    Height,
    BasementHeight,
    Thickness,
    Width,
    SectionHeight,
    Elasticity,
    Poisson,
    Floors,
    OffsetZ,
    StepX,
    StepY,
    OriginX,
    OriginY,
    CountX,
    CountY,
    Above,
    Below,
    X,
    Y,
    Z,
    Translation,
    Angle,
    Center,
    Layers,
    Underlay,
    Closed,
    MinLength,
    MaxLength,
    Indices,
    IntegerValue,
    FloatValue,
    BooleanValue,
    TextValue,
    ListValue,
    WallEndTolerance,
}
impl ParameterKey {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReceivesWind => "Воспринимает ветер",
            Self::RecognizeThickness => "Распознавать толщину",
            Self::ColumnAngle => "Угол сечения, град",
            Self::GeometryTolerance => "Допуск распознавания, мм",
            Self::WallEndTolerance => "Допуск, мм",
            Self::Height => "Высота, мм",
            Self::BasementHeight => "Высота подземного этажа, мм",
            Self::Thickness => "Толщина, мм",
            Self::Width => "Ширина сечения, мм",
            Self::SectionHeight => "Высота сечения, мм",
            Self::Elasticity => "E, МПа",
            Self::Poisson => "Коэффициент Пуассона",
            Self::Floors => "Этажи",
            Self::OffsetZ => "Смещение Z, мм",
            Self::StepX => "Шаг X, мм",
            Self::StepY => "Шаг Y, мм",
            Self::OriginX => "Начало X, мм",
            Self::OriginY => "Начало Y, мм",
            Self::CountX => "Пролётов X",
            Self::CountY => "Пролётов Y",
            Self::Above => "Надземных этажей",
            Self::Below => "Подземных этажей",
            Self::X => "X, мм",
            Self::Y => "Y, мм",
            Self::Z => "Z, мм",
            Self::Translation => "Вектор переноса",
            Self::Angle => "Угол поворота, град",
            Self::Center => "Центр поворота",
            Self::Layers => "Слои",
            Self::Underlay => "Подложка (ID)",
            Self::Closed => "Замкнутость (0/1/2)",
            Self::MinLength => "Минимальная длина, мм",
            Self::MaxLength => "Максимальная длина, мм",
            Self::Indices => "Индексы",
            Self::IntegerValue
            | Self::FloatValue
            | Self::BooleanValue
            | Self::TextValue
            | Self::ListValue => "Значение",
        }
    }
    pub fn ty(self) -> DataType {
        match self {
            Self::CountX
            | Self::CountY
            | Self::Above
            | Self::Below
            | Self::Underlay
            | Self::Closed
            | Self::IntegerValue => DataType::Int,
            Self::BooleanValue | Self::RecognizeThickness | Self::ReceivesWind => DataType::Bool,
            Self::TextValue | Self::Indices => DataType::Text,
            Self::ListValue | Self::Layers => DataType::List,
            Self::Floors => DataType::Floors,
            Self::Translation => DataType::Vectors,
            Self::Center => DataType::Points,
            _ => DataType::Float,
        }
    }
    pub fn check(self, v: &Value) -> Result<(), String> {
        let actual = match v {
            Value::Int(_) => DataType::Int,
            Value::Float(_) => DataType::Float,
            Value::Bool(_) => DataType::Bool,
            Value::Text(_) => DataType::Text,
            Value::List(_) => DataType::List,
            Value::Points(_) => DataType::Points,
            Value::Vectors(_) => DataType::Vectors,
            Value::Lines(_) => DataType::Lines,
            Value::Levels(_) => DataType::Levels,
            Value::Parameter(_, _) => DataType::Parameter,
        };
        if !self.ty().accepts(actual) {
            return Err(format!(
                "{}: требуется {}, получено {}",
                self.label(),
                self.ty().label(),
                actual.label()
            ));
        }
        if self.ty() == DataType::Float {
            let n = v.number()?;
            if !n.is_finite() {
                return Err("Число должно быть конечным".into());
            }
        }
        if self == Self::Layers {
            let Value::List(items) = v else {
                unreachable!()
            };
            if items.iter().any(|v| !matches!(v, Value::Text(_))) {
                return Err("Для слоёв нужен список строк".into());
            }
        }
        if self == Self::Floors {
            match v {
                Value::Int(id) if *id > 0 => {}
                Value::List(v)
                    if v.len() <= 500 && v.iter().all(|v| matches!(v,Value::Int(id) if *id>0)) => {}
                Value::Levels(_) => {}
                _ => {
                    return Err(
                        "Этажи: положительный ID, список целых ID или выход узла этажей".into(),
                    )
                }
            }
        }
        Ok(())
    }
    fn apply(self, n: &mut Node, v: &Value) -> Result<(), String> {
        self.check(v)?;
        let count = || match v {
            Value::Int(v) => {
                usize::try_from(*v).map_err(|_| "Требуется неотрицательное целое".to_owned())
            }
            _ => Err("Требуется целое число".into()),
        };
        match self {
            Self::ReceivesWind => {
                let Value::Bool(v) = v else { unreachable!() };
                n.value.receives_wind = *v;
            }
            Self::RecognizeThickness => {
                let Value::Bool(v) = v else { unreachable!() };
                n.value.recognize_wall_thickness = *v
            }
            Self::ColumnAngle => n.value.column_angle_deg = v.number()?,
            Self::GeometryTolerance => n.value.section_tolerance_mm = v.number()?,
            Self::WallEndTolerance => n.value.wall_end_tolerance_mm = v.number()?,
            Self::Height => n.height = v.number()?,
            Self::BasementHeight => n.basement_height = v.number()?,
            Self::Thickness | Self::SectionHeight => n.depth = v.number()?,
            Self::Width => n.width = v.number()?,
            Self::Elasticity => n.e = v.number()?,
            Self::Poisson => n.nu = v.number()?,
            Self::OffsetZ => n.z_offset = v.number()?,
            Self::StepX => n.dx = v.number()?,
            Self::StepY => n.dy = v.number()?,
            Self::OriginX => n.origin[0] = v.number()?,
            Self::OriginY => n.origin[1] = v.number()?,
            Self::CountX => n.nx = count()?,
            Self::CountY => n.ny = count()?,
            Self::Above => n.above = count()?,
            Self::Below => n.below = count()?,
            Self::X => n.value.xyz[0] = v.number()?,
            Self::Y => n.value.xyz[1] = v.number()?,
            Self::Z => n.value.xyz[2] = v.number()?,
            Self::Translation => n.value.xyz = v.xyz(false)?,
            Self::Center => n.value.xyz = v.xyz(true)?,
            Self::Angle | Self::FloatValue => n.value.number = v.number()?,
            Self::IntegerValue => {
                let Value::Int(v) = v else { unreachable!() };
                n.value.integer = *v
            }
            Self::BooleanValue => {
                let Value::Bool(v) = v else { unreachable!() };
                n.value.boolean = *v
            }
            Self::TextValue | Self::Indices => {
                let Value::Text(v) = v else { unreachable!() };
                n.value.text = v.clone()
            }
            Self::ListValue => {
                n.value.text = serde_json::to_string(&to_json(v, 0)?).map_err(|e| e.to_string())?
            }
            Self::MinLength => n.value.min_length = v.number()?,
            Self::MaxLength => n.value.max_length = v.number()?,
            Self::Closed => {
                n.value.closed = u8::try_from(count()?).map_err(|_| "Замкнутость: 0, 1 или 2")?
            }
            Self::Underlay => {
                let id = count()?;
                n.underlay = Some(id as u64)
            }
            Self::Layers => {
                let Value::List(v) = v else { unreachable!() };
                n.layers = Some(
                    v.iter()
                        .map(|v| {
                            if let Value::Text(v) = v {
                                v.clone()
                            } else {
                                unreachable!()
                            }
                        })
                        .collect(),
                )
            }
            Self::Floors => {
                n.level_source = None;
                n.target_floors.clear();
                match v {
                    Value::Levels(id) => n.level_source = Some(*id),
                    Value::Int(id) => {
                        n.target_floors.insert(*id as u64);
                    }
                    Value::List(v) => {
                        for v in v {
                            let Value::Int(id) = v else { unreachable!() };
                            n.target_floors.insert(*id as u64);
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        Ok(())
    }
}
fn to_json(v: &Value, depth: usize) -> Result<serde_json::Value, String> {
    if depth > 8 {
        return Err("Слишком глубокий список".into());
    }
    Ok(match v {
        Value::Int(v) => (*v).into(),
        Value::Float(v) => serde_json::Number::from_f64(*v)
            .ok_or("Некорректное число")?
            .into(),
        Value::Bool(v) => (*v).into(),
        Value::Text(v) => v.clone().into(),
        Value::List(v) => serde_json::Value::Array(
            v.iter()
                .map(|v| to_json(v, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        _ => {
            return Err(
                "Список значений принимает числа, строки, boolean и вложенные списки".into(),
            )
        }
    })
}
pub(super) fn keys(kind: NodeKind) -> &'static [ParameterKey] {
    use ParameterKey::*;
    match kind {
        NodeKind::DxfWalls => &[
            Height,
            Thickness,
            Floors,
            OffsetZ,
            Elasticity,
            Poisson,
            RecognizeThickness,
            GeometryTolerance,
        ],
        NodeKind::Slabs => &[
            Thickness,
            Floors,
            OffsetZ,
            Elasticity,
            Poisson,
            ReceivesWind,
        ],
        NodeKind::Columns => &[
            Width,
            SectionHeight,
            Floors,
            OffsetZ,
            Elasticity,
            Poisson,
            ColumnAngle,
            GeometryTolerance,
        ],
        NodeKind::Beams => &[Width, SectionHeight, Floors, OffsetZ, Elasticity, Poisson],
        NodeKind::Walls => &[Thickness, Floors, OffsetZ, Elasticity, Poisson],
        NodeKind::Grid => &[StepX, StepY, CountX, CountY, OriginX, OriginY],
        NodeKind::Levels => &[Height, BasementHeight, Above, Below],
        NodeKind::Point | NodeKind::Vector => &[X, Y, Z],
        NodeKind::Move => &[Translation],
        NodeKind::ExtendWalls | NodeKind::TrimWalls => &[WallEndTolerance],
        NodeKind::Rotate => &[Angle, Center],
        NodeKind::LayerFilter => &[Layers],
        NodeKind::GeometryFilter => &[Closed, MinLength, MaxLength],
        NodeKind::Select => &[Indices],
        NodeKind::DxfImport => &[Underlay],
        NodeKind::Integer => &[IntegerValue],
        NodeKind::Float => &[FloatValue],
        NodeKind::Boolean => &[BooleanValue],
        NodeKind::Text => &[TextValue],
        NodeKind::List => &[ListValue],
        _ => &[],
    }
}
pub(super) fn legacy_key(kind: NodeKind, input: usize) -> Option<ParameterKey> {
    use ParameterKey::*;
    Some(match (kind, input) {
        (NodeKind::Grid, 0) => StepX,
        (NodeKind::Grid, 1) => StepY,
        (NodeKind::Grid, 2) => CountX,
        (NodeKind::Grid, 3) => CountY,
        (NodeKind::Levels, 0) => Height,
        (NodeKind::Levels, 1) => Above,
        (NodeKind::Levels, 2) => Below,
        (NodeKind::DxfWalls, 1) => Height,
        (NodeKind::DxfWalls, 2) | (NodeKind::Walls, 2) | (NodeKind::Slabs, 4) => Thickness,
        (NodeKind::Slabs | NodeKind::Columns | NodeKind::Beams | NodeKind::Walls, 1) => Floors,
        (NodeKind::Columns | NodeKind::Beams, 2) => Width,
        (NodeKind::Columns | NodeKind::Beams, 3) => SectionHeight,
        (NodeKind::Point | NodeKind::Vector, 0) => X,
        (NodeKind::Point | NodeKind::Vector, 1) => Y,
        (NodeKind::Point | NodeKind::Vector, 2) => Z,
        (NodeKind::Move, 1) => Translation,
        (NodeKind::Rotate, 1) => Angle,
        (NodeKind::Rotate, 2) => Center,
        _ => return None,
    })
}
impl Data {
    pub(super) fn input_type(&self, id: u64, input: usize) -> Option<DataType> {
        let n = self.node(id).ok()?;
        if n.kind == NodeKind::ParameterAccess && input == 0 {
            return Some(n.parameter.map_or(DataType::Any, ParameterKey::ty));
        }
        n.kind.inputs().get(input).copied()
    }
    pub(super) fn ports_match(&self, from: u64, output: usize, to: u64, input: usize) -> bool {
        let Some(a) = self.output_type(from, output) else {
            return false;
        };
        if a == DataType::Parameter && self.node(to).is_ok_and(|n| n.kind == NodeKind::InfoPanel) {
            return input == 0;
        }
        self.input_type(to, input).is_some_and(|b| b.accepts(a))
    }
    pub(super) fn access_options(&self, id: u64) -> Vec<ParameterKey> {
        let targets = self
            .edges
            .iter()
            .filter(|e| e.from == id)
            .filter_map(|e| {
                self.node(e.to)
                    .ok()
                    .filter(|n| n.kind.parameter_port() == Some(e.input))
            })
            .collect::<Vec<_>>();
        let Some(first) = targets.first() else {
            return vec![];
        };
        keys(first.kind)
            .iter()
            .copied()
            .filter(|key| targets.iter().all(|n| keys(n.kind).contains(key)))
            .collect()
    }
    pub(super) fn default_parameter_choice(&mut self, id: u64) -> Result<(), String> {
        if !self
            .node(id)
            .is_ok_and(|n| n.kind == NodeKind::ParameterAccess)
        {
            return Ok(());
        }
        let options = self.access_options(id);
        if options.is_empty() {
            if self.edges.iter().any(|e| {
                e.from == id
                    && self
                        .node(e.to)
                        .is_ok_and(|n| n.kind.parameter_port() == Some(e.input))
            }) {
                return Err("У целевых узлов нет общих параметров".into());
            }
            return Ok(());
        }
        let source = self
            .edges
            .iter()
            .find(|e| e.to == id && e.input == 0)
            .and_then(|e| {
                self.node(e.from)
                    .ok()
                    .and_then(|n| n.kind.outputs().get(e.output))
            })
            .copied();
        let selected = self.node(id)?.parameter;
        if selected.is_some_and(|key| {
            options.contains(&key) && source.is_none_or(|ty| key.ty().accepts(ty))
        }) {
            return Ok(());
        }
        let key = options
            .into_iter()
            .find(|key| source.is_none_or(|ty| key.ty().accepts(ty)))
            .ok_or("Нет параметра, совместимого с типом входного значения")?;
        self.nodes
            .iter_mut()
            .find(|n| n.id == id)
            .unwrap()
            .parameter = Some(key);
        Ok(())
    }
    pub(super) fn set_parameter(&mut self, id: u64, key: ParameterKey) -> Result<(), String> {
        let before = self.clone();
        let n = self
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or("Не найден узел доступа")?;
        n.parameter = Some(key);
        if let Err(e) = self.validate() {
            *self = before;
            return Err(e);
        }
        Ok(())
    }
    pub(super) fn validate_parameter_bindings(&self) -> Result<(), String> {
        let mut assigned = BTreeSet::new();
        for e in &self.edges {
            let target = self.node(e.to)?;
            if target.kind.parameter_port() != Some(e.input) {
                continue;
            }
            let source = self.node(e.from)?;
            if source.kind != NodeKind::ParameterAccess {
                return Err("К порту «Параметр» подключается узел доступа к параметру".into());
            }
            if let Some(key) = source.parameter {
                if !keys(target.kind).contains(&key) {
                    return Err(format!(
                        "Узел {} не имеет параметра «{}»",
                        target.id,
                        key.label()
                    ));
                }
                if !assigned.insert((target.id, key)) {
                    return Err(format!(
                        "Параметр «{}» узла {} уже назначен",
                        key.label(),
                        target.id
                    ));
                }
            }
        }
        Ok(())
    }
    /// Migrate the first prototype's separate property ports without changing structural IDs.
    pub(super) fn upgrade_parameter_ports(&mut self) -> Result<(), String> {
        if self.resolved
            || !self.edges.iter().any(|e| {
                self.node(e.to)
                    .is_ok_and(|n| legacy_key(n.kind, e.input).is_some())
            })
        {
            return Ok(());
        }
        let mut result = self.clone();
        let mut next = result
            .nodes
            .iter()
            .map(|n| n.id)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("Нет свободных ID узлов")?;
        for e in &mut result.edges {
            let target = self.node(e.to)?;
            let Some(key) = legacy_key(target.kind, e.input) else {
                continue;
            };
            let id = next;
            next = next.checked_add(1).ok_or("Нет свободных ID узлов")?;
            let mut node = Node::new(
                id,
                NodeKind::ParameterAccess,
                [
                    target.position[0] - 220.,
                    target.position[1] + 170. + 40. * (id % 3) as f32,
                ],
            );
            node.parameter = Some(key);
            for row in 0..100 {
                let mut placed = false;
                for x in [
                    target.position[0] + 240.,
                    target.position[0] - 240.,
                    target.position[0] + 480.,
                ] {
                    let candidate = [x, target.position[1] + row as f32 * 150.];
                    let r = egui::Rect::from_min_size(
                        egui::pos2(candidate[0], candidate[1]),
                        egui::vec2(200., 118.),
                    )
                    .expand(8.);
                    if result.nodes.iter().all(|n| {
                        !r.intersects(egui::Rect::from_min_size(
                            egui::pos2(n.position[0], n.position[1]),
                            egui::vec2(
                                200.,
                                (64. + n.kind.visible_inputs().len() as f32 * 27.).max(118.),
                            ),
                        ))
                    }) {
                        node.position = candidate;
                        placed = true;
                        break;
                    }
                }
                if placed {
                    break;
                }
            }
            result.nodes.push(node);
            e.from = id;
            e.output = 0;
            e.input = target
                .kind
                .parameter_port()
                .ok_or("Нет параметрического входа")?;
        }
        // Each converted original edge has a unique newly-created access node.
        for (original, converted) in self.edges.iter().zip(result.edges.clone()) {
            if converted.from != original.from {
                result.edges.push(Edge {
                    from: original.from,
                    output: original.output,
                    to: converted.from,
                    input: 0,
                });
            }
        }
        result.validate()?;
        *self = result;
        Ok(())
    }
    fn order(&self) -> Result<Vec<u64>, String> {
        let mut degrees = self
            .nodes
            .iter()
            .map(|n| (n.id, 0usize))
            .collect::<BTreeMap<_, _>>();
        for e in &self.edges {
            *degrees.get_mut(&e.to).ok_or("Не найден узел")? += 1;
        }
        let mut queue = degrees
            .iter()
            .filter(|(_, d)| **d == 0)
            .map(|(&id, _)| id)
            .collect::<BTreeSet<_>>();
        let mut out = vec![];
        while let Some(id) = queue.pop_first() {
            out.push(id);
            for e in self.edges.iter().filter(|e| e.from == id) {
                let d = degrees.get_mut(&e.to).unwrap();
                *d -= 1;
                if *d == 0 {
                    queue.insert(e.to);
                }
            }
        }
        if out.len() != self.nodes.len() {
            return Err("Цикл в графе генератора".into());
        }
        Ok(out)
    }
    pub(super) fn resolve_access_parameters(
        &self,
        underlays: &[underlay::Underlay],
    ) -> Result<Data, String> {
        if self.resolved {
            return Ok(self.clone());
        }
        let mut result = self.clone();
        result.upgrade_parameter_ports()?;
        let order = result.order()?;
        let mut cache = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        for id in order {
            let kind = result.node(id)?.kind;
            if kind.element() && !result.node(id)?.enabled {
                continue;
            }
            let Some(port) = kind.parameter_port() else {
                continue;
            };
            let sources = result
                .edges
                .iter()
                .filter(|e| e.to == id && e.input == port)
                .map(|e| e.from)
                .collect::<Vec<_>>();
            for from in sources {
                let Value::Parameter(key, value) =
                    result.payload_cached(from, 0, underlays, &mut cache, &mut visiting)?
                else {
                    return Err("Требуется параметр".into());
                };
                key.apply(
                    result.nodes.iter_mut().find(|n| n.id == id).unwrap(),
                    &value,
                )
                .map_err(|e| format!("Узел {id}: {e}"))?;
            }
        }
        let ports = result
            .nodes
            .iter()
            .map(|n| (n.id, n.kind.parameter_port()))
            .collect::<BTreeMap<_, _>>();
        result.edges.retain(|e| ports[&e.to] != Some(e.input));
        result.resolved = true;
        result.validate()?;
        Ok(result)
    }
    pub(super) fn floor_levels(
        &self,
        n: &Node,
        building: &building::Building,
    ) -> Result<Vec<(String, f64, f64)>, String> {
        if let Some(source) = n.level_source {
            let levels = self.node(source)?;
            if levels.kind != NodeKind::Levels {
                return Err("Источник этажей имеет другой тип".into());
            }
            let mut zs = (0..levels.below)
                .map(|i| -((levels.below - i) as f64) * levels.basement_height)
                .collect::<Vec<_>>();
            zs.extend((0..=levels.above).map(|i| i as f64 * levels.height));
            return Ok(zs
                .iter()
                .enumerate()
                .map(|(i, &z)| {
                    (
                        (i as isize - levels.below as isize).to_string(),
                        z,
                        zs.get(i + 1).copied().unwrap_or(z),
                    )
                })
                .collect());
        }
        if n.target_floors.is_empty() {
            return Err(format!(
                "Узел {}: выберите этажи в свойствах или задайте параметр «Этажи»",
                n.id
            ));
        }
        n.target_floors
            .iter()
            .map(|id| {
                building
                    .floors
                    .iter()
                    .find(|f| f.id == *id)
                    .map(|f| {
                        (
                            format!("floor{id}"),
                            f.elevation_mm,
                            f.elevation_mm + f.height_mm,
                        )
                    })
                    .ok_or_else(|| format!("Узел {}: этаж {id} удалён", n.id))
            })
            .collect()
    }
}

pub(super) fn controls(ui: &mut egui::Ui, state: &mut State, id: u64) {
    let options = state.data.access_options(id);
    let old = state.data.node(id).ok().and_then(|n| n.parameter);
    let mut choice = old;
    if options.is_empty() {
        ui.label("Подключите выход к порту «Параметр» нужного узла.");
    } else {
        property_row(ui, "Параметр узла", |ui| {
            egui::ComboBox::from_id_salt(("access_parameter", id))
                .width(ui.available_width())
                .truncate()
                .selected_text(old.map_or("Выберите параметр", ParameterKey::label))
                .show_ui(ui, |ui| {
                    for key in &options {
                        ui.selectable_value(&mut choice, Some(*key), key.label());
                    }
                })
        });
    }
    if choice != old {
        if let Some(key) = choice {
            let before = editor::Snapshot::new(&state.data);
            match state.data.set_parameter(id, key) {
                Ok(()) => {
                    state.editor.record(before);
                    state.changed();
                }
                Err(e) => {
                    state.message = e;
                    choice = old;
                }
            }
        }
    }
    if let Some(key) = choice {
        property_row(ui, "Тип значения", |ui| {
            ui.label(key.ty().label())
        });
        if key == ParameterKey::Floors {
            ui.small("Выход узла «Этажи» либо положительный ID существующего этажа / список ID.");
        }
    }
    ui.small("Значение → Доступ к параметру → Параметр целевого узла. На один целевой вход можно подать несколько разных параметров.");
}

#[cfg(test)]
mod tests {
    use super::*;
    fn basic() -> Data {
        let mut data = Data::default();
        data.upgrade_parameter_ports().unwrap();
        data
    }
    fn node(data: &mut Data, kind: NodeKind) -> u64 {
        let id = data.nodes.iter().map(|n| n.id).max().unwrap_or(0) + 1;
        data.nodes.push(Node::new(id, kind, [800., 0.]));
        id
    }
    fn bind(data: &mut Data, source: u64, target: u64, key: ParameterKey) -> Result<u64, String> {
        let id = node(data, NodeKind::ParameterAccess);
        data.nodes.last_mut().unwrap().parameter = Some(key);
        data.connect(source, id, 0)?;
        data.connect(
            id,
            target,
            data.node(target)?.kind.parameter_port().unwrap(),
        )?;
        Ok(id)
    }
    #[test]
    fn compact_cards_keep_only_geometry_and_one_parameter_input() {
        assert_eq!(NodeKind::Grid.visible_inputs(), vec![4]);
        assert_eq!(NodeKind::Levels.visible_inputs(), vec![3]);
        assert_eq!(NodeKind::Point.visible_inputs(), vec![3]);
        assert_eq!(NodeKind::Slabs.visible_inputs(), vec![0, 2, 3, 5]);
        assert_eq!(NodeKind::DxfWalls.visible_inputs(), vec![0, 3]);
        assert_eq!(NodeKind::Columns.visible_inputs(), vec![0, 4]);
        assert_eq!(NodeKind::Move.visible_inputs(), vec![0, 2]);
        assert_eq!(NodeKind::Rotate.visible_inputs(), vec![0, 3]);
    }
    #[test]
    fn access_has_contextual_choices_strict_types_and_unique_assignments() {
        let mut data = basic();
        let source = node(&mut data, NodeKind::Float);
        data.nodes.last_mut().unwrap().value.number = 250.;
        let access = bind(&mut data, source, 3, ParameterKey::Thickness).unwrap();
        assert_eq!(data.input_type(access, 0), Some(DataType::Float));
        assert!(data.access_options(access).contains(&ParameterKey::Floors));
        let resolved = data.resolved_parameters(&[]).unwrap();
        assert_eq!(resolved.node(3).unwrap().depth, 250.);
        let text = node(&mut data, NodeKind::Text);
        let before = data.clone();
        assert!(data.connect(text, access, 0).is_err());
        assert_eq!(data, before);
        assert!(data.set_parameter(access, ParameterKey::Floors).is_err());
        assert_eq!(
            data.node(access).unwrap().parameter,
            Some(ParameterKey::Thickness)
        );
        let second = node(&mut data, NodeKind::ParameterAccess);
        data.nodes.last_mut().unwrap().parameter = Some(ParameterKey::Thickness);
        data.connect(source, second, 0).unwrap();
        let before = data.clone();
        assert!(data
            .connect(second, 3, 5)
            .unwrap_err()
            .contains("уже назначен"));
        assert_eq!(data, before);
    }
    #[test]
    fn bindings_resolve_in_dependency_order_and_survive_serialization() {
        let mut data = basic();
        let height = node(&mut data, NodeKind::Float);
        data.nodes.last_mut().unwrap().value.number = 3500.;
        bind(&mut data, height, 2, ParameterKey::Height).unwrap();
        let x = node(&mut data, NodeKind::Integer);
        data.nodes.last_mut().unwrap().value.integer = 7;
        let point = node(&mut data, NodeKind::Point);
        bind(&mut data, x, point, ParameterKey::X).unwrap();
        let resolved = data.resolved_parameters(&[]).unwrap();
        assert_eq!(resolved.node(2).unwrap().height, 3500.);
        assert_eq!(resolved.node(point).unwrap().value.xyz[0], 7.);
        let draft = data.evaluate().unwrap();
        assert!(draft.floors.contains(&3500.));
        assert!(!draft.floors.contains(&3000.));
        let restored: Data = serde_json::from_slice(&serde_json::to_vec(&data).unwrap()).unwrap();
        assert_eq!(data, restored);
        assert_eq!(restored.evaluate().unwrap().specs.len(), draft.specs.len());
    }
    #[test]
    fn migration_preserves_legacy_results_and_is_idempotent() {
        let mut data = Data::default();
        let before = data.evaluate().unwrap();
        data.upgrade_parameter_ports().unwrap();
        assert_eq!(data.nodes.len(), 7);
        let saved = data.clone();
        data.upgrade_parameter_ports().unwrap();
        assert_eq!(saved, data);
        let after = data.evaluate().unwrap();
        assert_eq!(before.floors, after.floors);
        assert_eq!(
            before.specs.iter().map(|s| &s.key).collect::<Vec<_>>(),
            after.specs.iter().map(|s| &s.key).collect::<Vec<_>>()
        );
        assert!(data
            .edges
            .iter()
            .all(|e| legacy_key(data.node(e.to).unwrap().kind, e.input).is_none()));
    }
    #[test]
    fn existing_floor_ids_are_assignable_and_bad_list_contents_fail() {
        let mut app = App::new_project();
        let mut data = basic();
        let source = node(&mut data, NodeKind::Integer);
        data.nodes.last_mut().unwrap().value.integer = app.building.active as i64;
        // Remove the generated-floor binding and choose existing floors instead.
        data.edges.retain(|e| !(e.to == 3 && e.input == 5));
        let access = bind(&mut data, source, 3, ParameterKey::Floors).unwrap();
        let resolved = data.resolved_parameters(&[]).unwrap();
        assert_eq!(
            resolved.node(3).unwrap().target_floors,
            BTreeSet::from([app.building.active])
        );
        let list = node(&mut data, NodeKind::List);
        data.nodes.last_mut().unwrap().value.text = "[\"этаж\"]".into();
        data.connect(list, access, 0).unwrap();
        assert!(data
            .resolved_parameters(&[])
            .unwrap_err()
            .contains("целых ID"));
        app.generator.data = data;
        let before = app.contours.clone();
        assert!(app.apply_generator().is_err());
        assert_eq!(app.contours, before);
    }
}
