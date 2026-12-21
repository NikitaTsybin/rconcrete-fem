//! Typed graph payloads. Evaluation is explicit and cached within one request.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DataType {
    Grid,
    Levels,
    Elements,
    WallElements,
    Lines,
    Int,
    Float,
    Bool,
    Text,
    List,
    Points,
    Vectors,
    Any,
    Parameter,
    Floors,
    ColumnGeometry,
    Movable,
}
impl DataType {
    pub fn accepts(self, from: Self) -> bool {
        if self == Self::Parameter || from == Self::Parameter {
            return self == from;
        }
        self == Self::Any
            || self == from
            || (self == Self::Elements && from == Self::WallElements)
            || (self == Self::Movable
                && matches!(from, Self::Lines | Self::Elements | Self::WallElements))
            || (from == Self::Movable
                && matches!(
                    self,
                    Self::Lines | Self::Elements | Self::WallElements | Self::ColumnGeometry
                ))
            || (self == Self::ColumnGeometry
                && matches!(from, Self::Grid | Self::Points | Self::Lines))
            || (self == Self::Float && from == Self::Int)
            || (self == Self::Floors && matches!(from, Self::Int | Self::List | Self::Levels))
            || (from == Self::Any
                && !matches!(
                    self,
                    Self::Grid | Self::Levels | Self::Elements | Self::WallElements
                ))
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Grid => "Сетка",
            Self::Levels => "Этажи",
            Self::Elements => "Элементы",
            Self::WallElements => "Стены",
            Self::Lines => "Линии",
            Self::Int => "Целое",
            Self::Float => "Число",
            Self::Bool => "Логическое",
            Self::Text => "Строка",
            Self::List => "Список",
            Self::Points => "Точки",
            Self::Vectors => "Векторы",
            Self::Any => "Данные",
            Self::Parameter => "Параметр",
            Self::Floors => "Этажи / ID / список ID",
            Self::ColumnGeometry => "Точки / сечения / сетка",
            Self::Movable => "Линии / элементы",
        }
    }
    pub fn color(self) -> egui::Color32 {
        use egui::Color32 as C;
        match self {
            Self::Grid => C::from_rgb(77, 191, 234),
            Self::Levels => C::from_rgb(214, 159, 79),
            Self::Lines => C::from_rgb(190, 140, 230),
            Self::Int | Self::Float => C::from_rgb(115, 202, 232),
            Self::Bool => C::from_rgb(225, 158, 90),
            Self::Text => C::from_rgb(230, 178, 202),
            Self::List => C::from_rgb(155, 184, 230),
            Self::Points | Self::Vectors => C::from_rgb(225, 207, 110),
            Self::Any | Self::Movable => C::LIGHT_GRAY,
            Self::Parameter => C::from_rgb(240, 180, 85),
            Self::Floors => C::from_rgb(214, 159, 79),
            Self::ColumnGeometry => C::from_rgb(190, 140, 230),
            Self::Elements | Self::WallElements => C::from_rgb(116, 208, 148),
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Category {
    Data,
    Geometry,
    Transform,
    Filters,
    #[default]
    Model,
    Services,
}
impl Category {
    pub const ALL: [Self; 6] = [
        Self::Data,
        Self::Geometry,
        Self::Transform,
        Self::Filters,
        Self::Model,
        Self::Services,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Data => "Данные",
            Self::Geometry => "Геометрия",
            Self::Transform => "Преобразования",
            Self::Filters => "Фильтры",
            Self::Model => "Модель",
            Self::Services => "Сервисы",
        }
    }
    pub fn nodes(self) -> &'static [NodeKind] {
        use NodeKind::*;
        match self {
            Self::Data => &[Integer, Float, Boolean, Text, List, Merge, Select],
            Self::Geometry => &[DxfImport, Grid, Point, Vector, Components, Length],
            Self::Transform => &[Move, Rotate, Reverse, Explode, ExtendWalls, TrimWalls],
            Self::Filters => &[LayerFilter, GeometryFilter],
            Self::Model => &[Levels, DxfWalls, Slabs, Columns, Beams, Walls],
            Self::Services => &[ParameterAccess, InfoPanel],
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Parameters {
    pub integer: i64,
    pub number: f64,
    pub boolean: bool,
    pub text: String,
    pub xyz: [f64; 3],
    pub closed: u8,
    pub min_length: f64,
    pub max_length: f64,
    pub column_angle_deg: f64,
    pub section_tolerance_mm: f64,
    pub recognize_wall_thickness: bool,
    pub receives_wind: bool,
    pub wall_end_tolerance_mm: f64,
}
impl Default for Parameters {
    fn default() -> Self {
        Self {
            integer: 0,
            number: 0.,
            boolean: false,
            text: String::new(),
            xyz: [0.; 3],
            closed: 0,
            min_length: 0.,
            max_length: 1e12,
            column_angle_deg: 0.,
            section_tolerance_mm: 1.,
            recognize_wall_thickness: false,
            receives_wind: false,
            wall_end_tolerance_mm: 200.,
        }
    }
}
impl Parameters {
    pub fn caption(&self, kind: NodeKind) -> String {
        match kind {
            NodeKind::Integer => self.integer.to_string(),
            NodeKind::Float => self.number.to_string(),
            NodeKind::Boolean => self.boolean.to_string(),
            NodeKind::Text | NodeKind::List | NodeKind::Select => {
                self.text.chars().take(25).collect()
            }
            NodeKind::Point | NodeKind::Vector | NodeKind::Move => {
                format!("{:.0}; {:.0}; {:.0}", self.xyz[0], self.xyz[1], self.xyz[2])
            }
            NodeKind::Rotate => format!("{:.2}°", self.number),
            NodeKind::ExtendWalls | NodeKind::TrimWalls => {
                format!("{:.1} мм", self.wall_end_tolerance_mm)
            }
            _ => String::new(),
        }
    }
    pub fn valid(&self) -> bool {
        self.text.len() <= 65536
            && self.number.is_finite()
            && self.number.abs() <= 1e15
            && self.xyz.iter().all(|v| v.is_finite() && v.abs() <= 1e7)
            && self.column_angle_deg.is_finite()
            && self.column_angle_deg.abs() <= 1e9
            && self.section_tolerance_mm.is_finite()
            && (0.01..=10.).contains(&self.section_tolerance_mm)
            && self.closed <= 2
            && self.min_length.is_finite()
            && self.max_length.is_finite()
            && self.min_length >= 0.
            && self.min_length <= self.max_length
            && self.max_length <= 1e12
            && (0. ..=1e6).contains(&self.wall_end_tolerance_mm)
    }
}
#[derive(Clone, Debug)]
pub(super) enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Text(String),
    List(Vec<Value>),
    Points(Vec<[f64; 3]>),
    Vectors(Vec<[f64; 3]>),
    Lines(Vec<DxfGeometry>),
    Levels(u64),
    Parameter(ParameterKey, Box<Value>),
}
impl Value {
    fn into_lines(self) -> Result<Vec<DxfGeometry>, String> {
        match self {
            Self::Lines(paths) => Ok(paths),
            _ => Err("На входе требуются линии".into()),
        }
    }
    pub fn number(&self) -> Result<f64, String> {
        match self {
            Self::Float(v) => Ok(*v),
            Self::Int(v) if v.unsigned_abs() <= 9_007_199_254_740_992 => Ok(*v as f64),
            _ => Err("На входе требуется одно число (целое или float)".into()),
        }
    }
    pub(super) fn xyz(&self, point: bool) -> Result<[f64; 3], String> {
        match self {
            Self::Points(v) if point && v.len() == 1 => Ok(v[0]),
            Self::Vectors(v) if !point && v.len() == 1 => Ok(v[0]),
            _ => Err("На входе требуется одна точка или один вектор соответствующего типа".into()),
        }
    }
    pub fn summary(&self) -> String {
        match self {
            Self::Int(v) => format!("Целое: {v}"),
            Self::Float(v) => format!("Число: {v}"),
            Self::Bool(v) => format!("Логическое: {v}"),
            Self::Text(v) => format!(
                "Строка: {}{}",
                v.chars().take(120).collect::<String>(),
                if v.chars().count() > 120 { "…" } else { "" }
            ),
            Self::List(v) => format!("Список: {}", v.len()),
            Self::Points(v) => format!("Точек: {}", v.len()),
            Self::Vectors(v) => format!("Векторов: {}", v.len()),
            Self::Lines(v) => format!("Линий: {}", v.len()),
            Self::Levels(id) => format!("Этажи: узел {id}"),
            Self::Parameter(key, v) => format!("{}: {}", key.label(), v.summary()),
        }
    }
    pub fn rows(&self) -> Vec<Vec<String>> {
        match self {
            Self::List(v) => v
                .iter()
                .take(200)
                .enumerate()
                .map(|(i, v)| vec![i.to_string(), v.summary()])
                .collect(),
            Self::Points(v) | Self::Vectors(v) => v
                .iter()
                .take(200)
                .enumerate()
                .map(|(i, p)| vec![i.to_string(), format!("{}; {}; {}", p[0], p[1], p[2])])
                .collect(),
            Self::Text(v) => vec![vec!["0".into(), v.clone()]],
            _ => vec![vec!["0".into(), self.summary()]],
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Self::List(v) => v.len(),
            Self::Points(v) | Self::Vectors(v) => v.len(),
            Self::Lines(v) => v.len(),
            _ => 1,
        }
    }
}
fn json_value(v: serde_json::Value, depth: usize) -> Result<Value, String> {
    if depth > 8 {
        return Err("Список вложен глубже 8 уровней".into());
    }
    Ok(match v {
        serde_json::Value::Bool(v) => Value::Bool(v),
        serde_json::Value::String(v) => Value::Text(v),
        serde_json::Value::Number(n) => {
            if let Some(v) = n.as_i64() {
                Value::Int(v)
            } else {
                Value::Float(
                    n.as_f64()
                        .filter(|v| v.is_finite())
                        .ok_or("Некорректное число в списке")?,
                )
            }
        }
        serde_json::Value::Array(v) if v.len() <= LIMIT => Value::List(
            v.into_iter()
                .map(|v| json_value(v, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        _ => return Err("Список принимает числа, строки, boolean и вложенные списки".into()),
    })
}
impl Data {
    pub(super) fn payload(
        &self,
        id: u64,
        output: usize,
        underlays: &[underlay::Underlay],
    ) -> Result<Value, String> {
        self.validate()?;
        if !self.resolved {
            return self
                .resolved_parameters(underlays)?
                .payload(id, output, underlays);
        }
        self.payload_cached(
            id,
            output,
            underlays,
            &mut BTreeMap::new(),
            &mut BTreeSet::new(),
        )
    }
    pub(super) fn payload_cached(
        &self,
        id: u64,
        output: usize,
        underlays: &[underlay::Underlay],
        cache: &mut BTreeMap<(u64, usize), Value>,
        visiting: &mut BTreeSet<u64>,
    ) -> Result<Value, String> {
        if let Some(v) = cache.get(&(id, output)) {
            return Ok(v.clone());
        }
        if !visiting.insert(id) {
            return Err("Цикл в графе генератора".into());
        }
        let n = self.node(id)?;
        if output >= n.kind.outputs().len() {
            return Err("Не найден выход узла".into());
        }
        let input = |port: usize,
                     cache: &mut BTreeMap<_, _>,
                     visiting: &mut BTreeSet<_>|
         -> Result<Value, String> {
            let e = self
                .edges
                .iter()
                .find(|e| e.to == id && e.input == port)
                .ok_or_else(|| format!("Узел {id}: подключите вход {}", port + 1))?;
            self.payload_cached(e.from, e.output, underlays, cache, visiting)
        };
        let connected = |port| self.edges.iter().any(|e| e.to == id && e.input == port);
        use NodeKind as K;
        let result=match n.kind {
            K::ParameterAccess=>{let key=n.parameter.ok_or("Выберите параметр в свойствах узла доступа")?;let value=input(0,cache,visiting)?;key.check(&value)?;Value::Parameter(key,Box::new(value))},
            K::Levels=>Value::Levels(id),
            K::Integer=>Value::Int(n.value.integer),K::Float=>Value::Float(n.value.number),K::Boolean=>Value::Bool(n.value.boolean),K::Text=>Value::Text(n.value.text.clone()),
            K::List=>{let text=if n.value.text.trim().is_empty(){"[]"}else{&n.value.text};let v=json_value(serde_json::from_str(text).map_err(|e|format!("Список: {e}"))?,0)?;if !matches!(v,Value::List(_)){return Err("Введите список в квадратных скобках".into());}v},
            K::Point|K::Vector=>{let mut p=n.value.xyz;for i in 0..3{if connected(i){p[i]=input(i,cache,visiting)?.number()?;}}if p.iter().any(|v|!v.is_finite()||v.abs()>1e7){return Err("Координаты вне допустимого диапазона".into());}if n.kind==K::Point{Value::Points(vec![p])}else{Value::Vectors(vec![p])}},
            K::Components=>{let v=input(0,cache,visiting)?;let p=match &v{Value::Points(_)=>v.xyz(true)?,Value::Vectors(_)=>v.xyz(false)?,_=>return Err("Компонентам XYZ нужна точка или вектор".into())};Value::Float(p[output])},
            K::DxfImport=>Value::Lines(self.raw_dxf_geometry(id,underlays)?),
            K::Slabs if output == 1 => Value::Lines(self.slab_outlines(n, |port| {
                input(port, cache, visiting)?.into_lines()
            })?),
            K::Merge=>{
                let mut values=Vec::new();
                for e in self.edges.iter().filter(|e|e.to==id){values.push(self.payload_cached(e.from,e.output,underlays,cache,visiting)?);}
                if values.is_empty(){return Err("Подключите входные списки".into());}
                match &values[0]{
                    Value::Lines(_)=>{let mut out=vec![];for v in values{if let Value::Lines(v)=v{out.extend(v)}else{return Err("Нельзя объединять линии с другим типом данных".into());}}Value::Lines(out)},
                    Value::Points(_)|Value::Vectors(_)=>{let points=matches!(&values[0],Value::Points(_));let mut out=vec![];for v in values{match v{Value::Points(v) if points=>out.extend(v),Value::Vectors(v) if !points=>out.extend(v),_=>return Err("Точки и векторы объединяются отдельно".into())}}if points{Value::Points(out)}else{Value::Vectors(out)}},
                    _=>{let mut out=vec![];for v in values{if let Value::List(v)=v{out.extend(v)}else{out.push(v)}}Value::List(out)},
                }
            },
            K::Select=>{
                let v=input(0,cache,visiting)?;
                let indexes=if n.value.text.trim().is_empty(){(0..v.len()).collect::<Vec<_>>()}else{n.value.text.split(|c:char|c.is_whitespace()||c==','||c==';').filter(|s|!s.is_empty()).map(|s|s.parse::<usize>().map_err(|_|"Индексы: целые числа от 0".to_owned())).collect::<Result<Vec<_>,_>>()?};
                if indexes.iter().any(|i|*i>=v.len()){return Err(format!("Индекс вне списка из {} элементов",v.len()));}
                let mut seen=BTreeSet::new();let indexes=indexes.into_iter().filter(|i|seen.insert(*i)).collect::<Vec<_>>();
                match v{Value::Lines(v)=>Value::Lines(indexes.iter().map(|i|v[*i].clone()).collect()),Value::List(v)=>Value::List(indexes.iter().map(|i|v[*i].clone()).collect()),Value::Points(v)=>Value::Points(indexes.iter().map(|i|v[*i]).collect()),Value::Vectors(v)=>Value::Vectors(indexes.iter().map(|i|v[*i]).collect()),_=>return Err("Выбору по индексам нужен список, линии, точки или векторы".into())}
            },
            K::LayerFilter|K::Move|K::Rotate|K::Reverse|K::Explode|K::GeometryFilter|K::Length=>{
                let Value::Lines(mut paths)=input(0,cache,visiting)? else{return Err(format!("Узел {id}: на входе требуются линии"));};
                match n.kind{
                    K::LayerFilter=>paths.retain(|p|n.layers.as_ref().is_none_or(|l|l.contains(&p.layer))),
                    K::Move|K::Rotate=>{
                        let vector=if n.kind==K::Move && connected(1){input(1,cache,visiting)?.xyz(false)?}else{n.value.xyz};
                        if n.kind==K::Move && vector[2].abs()>1e-9{return Err("Перенос CAD-линий пока выполняется в XY: Z вектора должен быть 0".into());}
                        let center=if n.kind==K::Rotate && connected(2){input(2,cache,visiting)?.xyz(true)?}else{n.value.xyz};
                        let angle=if n.kind==K::Rotate && connected(1){input(1,cache,visiting)?.number()?}else{n.value.number};
                        if !angle.is_finite()||angle.abs()>1e9{return Err("Некорректный угол поворота".into());}
                        let(s,c)=angle.to_radians().sin_cos();
                        let transform=|p:&mut Point|{if n.kind==K::Move{p[0]+=vector[0];p[1]+=vector[1];}else{let x=p[0]-center[0];let y=p[1]-center[1];*p=[center[0]+c*x-s*y,center[1]+s*x+c*y];}};
                        for p in &mut paths{p.points.iter_mut().for_each(transform);for curve in &mut p.curves{curve.map(transform);}}
                    },
                    K::Reverse=>for p in &mut paths{
                        p.points.reverse();p.curves.reverse();
                        for c in &mut p.curves{match c{model::Curve::Line(a,b)=>std::mem::swap(a,b),model::Curve::Arc(p)=>p.reverse(),model::Curve::Spline{controls,..}=>controls.reverse(),model::Curve::Ellipse(_)=>return Err("Реверс замкнутого эллипса пока не поддержан".into())}}
                    },
                    K::Explode=>{
                        let mut out=vec![];
                        for p in paths{
                            let curves=if p.curves.is_empty(){let mut v=p.points.windows(2).map(|w|model::Curve::Line(w[0],w[1])).collect::<Vec<_>>();if p.closed && p.points.len()>2 && p.points.first()!=p.points.last(){v.push(model::Curve::Line(*p.points.last().unwrap(),p.points[0]));}v}else{p.curves.clone()};
                            for(i,c)in curves.into_iter().enumerate(){let mut part=p.clone();part.points=c.sample()?;part.curves=vec![c];part.closed=false;part.token=format!("{}:split{id}:{i}",part.token);out.push(part);if out.len()>LIMIT{return Err("Слишком много сегментов".into());}}
                        }
                        paths=out;
                    },
                    K::GeometryFilter=>paths.retain(|p|{let len=line_length(p);(n.value.closed==0 || (n.value.closed==1)==p.closed) && len>=n.value.min_length && len<=n.value.max_length}),
                    K::Length=>{},_=>unreachable!(),
                }
                if n.kind==K::Length{Value::List(paths.iter().map(|p|Value::Float(line_length(p))).collect())}else{Value::Lines(paths)}
            },
            _=>return Err("Этот выход содержит параметры модели; используйте информационную панель или узел элементов".into()),
        };
        if result.len() > LIMIT {
            return Err(format!("Выход ограничен {LIMIT} элементами"));
        }
        if let Value::Lines(paths) = &result {
            if paths.iter().map(|p| p.points.len()).sum::<usize>() > 250_000 {
                return Err("Выход ограничен 250000 вершинами".into());
            }
            if paths
                .iter()
                .flat_map(|p| &p.points)
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1e8)
            {
                return Err("Координаты результата вне допустимого диапазона".into());
            }
        }
        visiting.remove(&id);
        cache.insert((id, output), result.clone());
        Ok(result)
    }
    pub(super) fn dxf_geometry(
        &self,
        id: u64,
        underlays: &[underlay::Underlay],
    ) -> Result<Vec<DxfGeometry>, String> {
        self.geometry_output(id, 0, underlays)
    }
    pub(super) fn geometry_output(
        &self,
        id: u64,
        output: usize,
        underlays: &[underlay::Underlay],
    ) -> Result<Vec<DxfGeometry>, String> {
        self.payload(id, output, underlays)?.into_lines()
    }
    pub(super) fn geometry_input(
        &self,
        id: u64,
        port: usize,
        underlays: &[underlay::Underlay],
    ) -> Result<Vec<DxfGeometry>, String> {
        let edge = self.input_edge(id, port).ok_or_else(|| {
            format!(
                "Узел {id}: подключите вход {}",
                self.node(id).map_or("линий", |n| n.kind.input_label(port))
            )
        })?;
        self.geometry_output(edge.from, edge.output, underlays)
    }
    pub(super) fn resolved_parameters(
        &self,
        underlays: &[underlay::Underlay],
    ) -> Result<Data, String> {
        self.resolve_access_parameters(underlays)
    }
}
pub(super) fn line_length(p: &DxfGeometry) -> f64 {
    if !p.curves.is_empty() {
        return p
            .curves
            .iter()
            .map(|c| match c {
                model::Curve::Arc([a, b, c]) => {
                    let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    if cross.abs() < 1e-12 {
                        return dist(*a, *b) + dist(*b, *c);
                    }
                    let u = [b[0] - a[0], b[1] - a[1]];
                    let v = [c[0] - a[0], c[1] - a[1]];
                    let uu = u[0] * u[0] + u[1] * u[1];
                    let vv = v[0] * v[0] + v[1] * v[1];
                    let center = [
                        a[0] + (uu * v[1] - vv * u[1]) / (2. * cross),
                        a[1] + (u[0] * vv - v[0] * uu) / (2. * cross),
                    ];
                    let angle = |p: Point| (p[1] - center[1]).atan2(p[0] - center[0]);
                    let end = (angle(*c) - angle(*a)).rem_euclid(std::f64::consts::TAU);
                    let mid = (angle(*b) - angle(*a)).rem_euclid(std::f64::consts::TAU);
                    dist(*a, center)
                        * if mid <= end {
                            end
                        } else {
                            std::f64::consts::TAU - end
                        }
                }
                _ => c
                    .sample()
                    .map_or(0., |v| v.windows(2).map(|w| dist(w[0], w[1])).sum()),
            })
            .sum();
    }
    p.points.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>()
        + if p.closed && p.points.first() != p.points.last() {
            p.points
                .first()
                .zip(p.points.last())
                .map_or(0., |(a, b)| dist(*a, *b))
        } else {
            0.
        }
}
fn dist(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(super) fn parameters(ui: &mut egui::Ui, n: &mut Node) -> bool {
    let mut changed = false;
    match n.kind {
        NodeKind::Integer => {
            changed |= property_row(ui, "Число", |ui| {
                ui.add(mini_fem::numeric::drag(&mut n.value.integer)).changed()
            });
        }
        NodeKind::Float => {
            changed |= property_row(ui, "Число", |ui| {
                ui.add(
                    mini_fem::numeric::drag(&mut n.value.number)
                        .range(-1e15..=1e15)
                        .speed(0.1),
                )
                .changed()
            });
        }
        NodeKind::Boolean => {
            changed |= property_row(ui, "Истина", |ui| {
                ui.checkbox(&mut n.value.boolean, "").changed()
            });
        }
        NodeKind::Text | NodeKind::List | NodeKind::Select => {
            let label = match n.kind {
                NodeKind::List => "Список",
                NodeKind::Select => "Индексы от 0",
                _ => "Текст",
            };
            changed |= property_row(ui, label, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut n.value.text)
                        .char_limit(16000)
                        .desired_width(ui.available_width())
                        .desired_rows(4),
                )
                .changed()
            });
            if n.kind == NodeKind::Select {
                ui.small("Пустое поле — весь список. Индексы указываются в информационной панели.");
            }
            if n.kind == NodeKind::List {
                ui.small(
                    "JSON-массив. Числа, строки, true/false, вложенные списки. До 10000 значений.",
                );
            }
        }
        NodeKind::Point | NodeKind::Vector | NodeKind::Move | NodeKind::Rotate => {
            if n.kind == NodeKind::Rotate {
                changed |= number(ui, "Угол, град", &mut n.value.number, -1e9, 1e9);
            }
            let labels = if n.kind == NodeKind::Rotate {
                ["Центр X, мм", "Центр Y, мм", "Центр Z, мм"]
            } else {
                ["X, мм", "Y, мм", "Z, мм"]
            };
            for (i, label) in labels.into_iter().enumerate() {
                changed |= number(ui, label, &mut n.value.xyz[i], -1e7, 1e7);
            }
            ui.small(if n.kind==NodeKind::Move{"Линии переносятся в XY, элементы модели в XYZ. Вектор в параметре заменяет значения здесь."}else if n.kind==NodeKind::Rotate{"Поворот линий вокруг Z. Положительный угол — против часовой стрелки. Входы заменяют угол и центр."}else{"Числовые входы заменяют соответствующие компоненты."});
        }
        NodeKind::ExtendWalls | NodeKind::TrimWalls => {
            changed |= number(
                ui,
                "Допуск, мм",
                &mut n.value.wall_end_tolerance_mm,
                0.,
                1e6,
            );
            ui.small("Максимальное смещение конца прямого участка стены вдоль её оси.");
        }
        NodeKind::GeometryFilter => {
            property_row(ui, "Тип контура", |ui| {
                egui::ComboBox::from_id_salt("generator_closed_filter")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(
                        ["Все линии", "Только замкнутые", "Только открытые"]
                            [n.value.closed as usize],
                    )
                    .show_ui(ui, |ui| {
                        for (i, label) in ["Все линии", "Только замкнутые", "Только открытые"]
                            .iter()
                            .enumerate()
                        {
                            changed |= ui
                                .selectable_value(&mut n.value.closed, i as u8, *label)
                                .changed();
                        }
                    })
            });
            changed |= number(
                ui,
                "Длина от, мм",
                &mut n.value.min_length,
                0.,
                n.value.max_length,
            );
            changed |= number(
                ui,
                "Длина до, мм",
                &mut n.value.max_length,
                n.value.min_length,
                1e12,
            );
        }
        NodeKind::Merge => {
            ui.label("Вход принимает несколько связей. Объединяет линии, точки, векторы или списки. Линии не сшиваются, порядок определяется порядком связей.");
        }
        NodeKind::Components => {
            ui.label("На вход — одна точка или вектор. Три числовых выхода: X, Y, Z.");
        }
        NodeKind::Length => {
            ui.label("Выход — список длин в мм, в порядке входных линий. Отрезки и дуги измеряются аналитически, остальные кривые — по аппроксимации.");
        }
        NodeKind::Reverse => {
            ui.label("Меняет начало и конец линии, сохраняя дуги и замкнутость.");
        }
        NodeKind::Explode => {
            ui.label("Каждый отрезок или дуга становится отдельной линией. Исходная подложка не меняется.");
        }
        _ => {}
    }
    changed
}
pub(super) fn ribbon(
    ui: &mut egui::Ui,
    state: &mut State,
    underlays: &[underlay::Underlay],
    floor: u64,
) {
    ui.horizontal(|ui| {
        ui.label("Имя");
        ui.add(
            egui::TextEdit::singleline(&mut state.name)
                .char_limit(120)
                .desired_width(260.),
        );
    });
    ui.horizontal_wrapped(|ui| {
        for category in Category::ALL {
            ui.selectable_value(&mut state.category, category, category.label());
        }
    });
    ui.horizontal_wrapped(|ui| {
        for &kind in state.category.nodes() {
            let active = state
                .editor
                .placement
                .as_ref()
                .is_some_and(|n| n.kind == kind);
            if editor::palette_button(ui, kind, active).clicked()
                && state.data.nodes.len() < MAX_NODES
            {
                let mut n = Node::new(0, kind, [0.; 2]);
                if kind == NodeKind::DxfImport {
                    n.underlay = underlays
                        .iter()
                        .find(|u| matches!(u.data, underlay::Data::Dxf(_)))
                        .map(|u| u.id);
                }
                if kind.element() {
                    n.target_floors.insert(floor);
                }
                state.editor.cancel_link();
                state.editor.placement = Some(n);
            }
        }
    });
    ui.separator();
}

#[cfg(test)]
mod tests {
    use super::*;
    fn graph(nodes: Vec<Node>) -> Data {
        let mut data = Data::default();
        data.nodes = nodes;
        data.nodes.push(Node::new(99, NodeKind::Output, [0.; 2]));
        data.edges.clear();
        data
    }
    #[test]
    fn typed_values_multi_output_and_old_edges_roundtrip() {
        let mut vector = Node::new(1, NodeKind::Vector, [0.; 2]);
        vector.value.xyz = [10., 20., 30.];
        let mut data = graph(vec![
            vector,
            Node::new(2, NodeKind::Components, [0.; 2]),
            Node::new(3, NodeKind::Point, [0.; 2]),
            Node::new(4, NodeKind::Integer, [0.; 2]),
            Node::new(5, NodeKind::Text, [0.; 2]),
        ]);
        data.connect(1, 2, 0).unwrap();
        data.connect_at(2, 1, 3, 0).unwrap();
        assert!(matches!(data.payload(3,0,&[]).unwrap(),Value::Points(v) if v==vec![[20.,0.,0.]]));
        assert!(data.connect(5, 3, 1).is_err());
        data.connect(4, 3, 1).unwrap(); // Safe integer to float promotion.
        let saved = serde_json::to_value(&data).unwrap();
        let restored: Data = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(restored, data);
        let mut legacy = saved;
        for edge in legacy["edges"].as_array_mut().unwrap() {
            edge.as_object_mut().unwrap().remove("output");
        }
        let legacy: Data = serde_json::from_value(legacy).unwrap();
        assert!(legacy.edges.iter().all(|e| e.output == 0));
        assert!(data.connect_at(2, 3, 3, 0).is_err());
        assert!(data.connect(3, 2, 0).is_err()); // Point already depends on this component.
        assert!(data.connect_at(2, 0, 1, 0).is_err()); // Vector depends on its own component.
    }
    #[test]
    fn lists_merge_select_and_runtime_type_checks() {
        let mut list = Node::new(1, NodeKind::List, [0.; 2]);
        list.value.text = "[1,2.5,\"текст\",true]".into();
        let mut select = Node::new(2, NodeKind::Select, [0.; 2]);
        select.value.text = "2 0".into();
        let mut data = graph(vec![
            list,
            select,
            Node::new(3, NodeKind::Merge, [0.; 2]),
            Node::new(4, NodeKind::Integer, [0.; 2]),
            Node::new(5, NodeKind::Reverse, [0.; 2]),
        ]);
        data.connect(1, 2, 0).unwrap();
        data.connect(2, 3, 0).unwrap();
        data.connect(4, 3, 0).unwrap();
        let Value::List(v) = data.payload(3, 0, &[]).unwrap() else {
            panic!()
        };
        assert_eq!(v.len(), 3);
        assert!(matches!(&v[0],Value::Text(s) if s=="текст"));
        assert!(matches!(v[1], Value::Int(1)));
        data.connect(2, 5, 0).unwrap();
        assert!(data.payload(5, 0, &[]).unwrap_err().contains("линии"));
        data.nodes
            .iter_mut()
            .find(|n| n.id == 2)
            .unwrap()
            .value
            .text = "8".into();
        assert!(data.payload(2, 0, &[]).is_err());
    }
    #[test]
    fn scalar_nodes_drive_existing_grid_and_levels() {
        let mut data = Data::default();
        let mut width = Node::new(10, NodeKind::Float, [0.; 2]);
        width.value.number = 7200.;
        let mut count = Node::new(11, NodeKind::Integer, [0.; 2]);
        count.value.integer = 2;
        data.nodes.extend([width, count]);
        data.connect(10, 1, 0).unwrap();
        data.connect(11, 1, 2).unwrap();
        data.connect(11, 2, 1).unwrap();
        let mut thickness = Node::new(12, NodeKind::Float, [0.; 2]);
        thickness.value.number = 250.;
        data.nodes.push(thickness);
        data.connect(12, 3, 4).unwrap();
        let resolved = data.resolved_parameters(&[]).unwrap();
        assert_eq!(resolved.node(3).unwrap().depth, 250.);
        assert_eq!(resolved.node(1).unwrap().dx, 7200.);
        assert_eq!(resolved.node(1).unwrap().nx, 2);
        assert_eq!(resolved.node(2).unwrap().above, 2);
        assert!(data.evaluate().is_ok());
        data.nodes.push(Node::new(13, NodeKind::InfoPanel, [0.; 2]));
        data.connect(1, 13, 0).unwrap();
        assert!(data
            .inspect_input(13, &[], &building::Building::default())
            .unwrap()
            .summary
            .contains("Узлов: 9"));
        data.nodes
            .iter_mut()
            .find(|n| n.id == 11)
            .unwrap()
            .value
            .integer = -1;
        assert!(data.evaluate().is_err());
    }
    #[test]
    fn line_operations_preserve_arcs_sources_and_stable_segment_keys() {
        let mut app = App::new_project();
        let arc = model::Curve::Arc([[0., 0.], [500., 500.], [1000., 0.]]);
        let path = |points, closed, curves| import::Path2 {
            layer: "L".into(),
            points,
            closed,
            curves,
            color: crate::plan_trace::source_dxf::Color::Aci(7),
        };
        app.append_dxf(import::Drawing {
            paths: vec![
                path(arc.sample().unwrap(), false, vec![arc]),
                path(
                    vec![[2000., 0.], [3000., 0.], [3000., 1000.], [2000., 1000.]],
                    true,
                    vec![],
                ),
            ],
            ..Default::default()
        });
        let mut source = Node::new(1, NodeKind::DxfImport, [0.; 2]);
        source.underlay = Some(app.underlays[0].id);
        let mut vector = Node::new(20, NodeKind::Vector, [0.; 2]);
        vector.value.xyz = [123., 456., 0.];
        let mut angle = Node::new(21, NodeKind::Float, [0.; 2]);
        angle.value.number = 90.;
        let mut data = graph(vec![
            source,
            Node::new(2, NodeKind::Reverse, [0.; 2]),
            Node::new(3, NodeKind::Move, [0.; 2]),
            Node::new(4, NodeKind::Rotate, [0.; 2]),
            Node::new(5, NodeKind::Explode, [0.; 2]),
            Node::new(6, NodeKind::Length, [0.; 2]),
            Node::new(7, NodeKind::GeometryFilter, [0.; 2]),
            vector,
            angle,
        ]);
        for (a, b) in [(1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (1, 7)] {
            data.connect(a, b, 0).unwrap();
        }
        data.connect(20, 3, 1).unwrap();
        data.connect(21, 4, 1).unwrap();
        let before = serde_json::to_vec(&app.underlays).unwrap();
        let paths = data.dxf_geometry(5, &app.underlays).unwrap();
        assert_eq!(paths.len(), 5);
        assert_eq!(
            paths
                .iter()
                .filter(|p| matches!(p.curves[0], model::Curve::Arc(_)))
                .count(),
            1
        );
        let total = paths.iter().map(line_length).sum::<f64>();
        assert!((total - (4000. + 500. * std::f64::consts::PI)).abs() < 1e-6);
        assert_eq!(
            paths
                .iter()
                .map(|p| &p.token)
                .collect::<BTreeSet<_>>()
                .len(),
            5
        );
        assert_eq!(
            paths.iter().map(|p| p.token.clone()).collect::<Vec<_>>(),
            data.dxf_geometry(5, &app.underlays)
                .unwrap()
                .iter()
                .map(|p| p.token.clone())
                .collect::<Vec<_>>()
        );
        data.nodes
            .iter_mut()
            .find(|n| n.id == 7)
            .unwrap()
            .value
            .closed = 1;
        assert_eq!(data.dxf_geometry(7, &app.underlays).unwrap().len(), 1);
        assert_eq!(before, serde_json::to_vec(&app.underlays).unwrap());
        data.nodes
            .iter_mut()
            .find(|n| n.id == 20)
            .unwrap()
            .value
            .xyz[2] = 10.;
        assert!(data.dxf_geometry(3, &app.underlays).is_err());
    }
}
