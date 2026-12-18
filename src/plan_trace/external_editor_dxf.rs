//! Restricted DXF record reader/writer; deliberately separate from underlay flattening.
use super::*;

#[derive(Clone)]
struct Record {
    kind: String,
    tags: Vec<(i16, String)>,
}
impl Record {
    fn s(&self, code: i16) -> &str {
        self.tags
            .iter()
            .find(|(c, _)| *c == code)
            .map_or("", |(_, s)| s)
    }
    fn n(&self, code: i16, default: f64) -> Result<f64, String> {
        let raw = self.s(code);
        if raw.is_empty() {
            return Ok(default);
        }
        raw.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("{}: неверное число DXF {code}", self.kind))
    }
    fn tag(&mut self, code: i16, value: impl ToString) {
        self.tags.push((code, value.to_string()));
    }
}
fn record(kind: &str, tags: Vec<(i16, String)>) -> Record {
    Record {
        kind: kind.into(),
        tags,
    }
}
fn parse(bytes: &[u8]) -> Result<Vec<Record>, String> {
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("DXF превышает 64 МиБ".into());
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "Нужен текстовый DXF 2013 или новее в UTF-8")?
        .trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    let mut result = Vec::new();
    let mut current: Option<Record> = None;
    let mut count = 0;
    while let Some(code) = lines.next() {
        if code.trim().is_empty() && lines.clone().next().is_none() {
            break;
        }
        let code = code
            .trim()
            .parse::<i16>()
            .map_err(|_| "Нарушена структура кодов DXF")?;
        let value = lines
            .next()
            .ok_or("Оборванная пара DXF")?
            .trim_end_matches('\r')
            .to_owned();
        count += 1;
        if count > 5_000_000 {
            return Err("Слишком много записей DXF".into());
        }
        if code == 0 {
            if let Some(r) = current.take() {
                result.push(r);
            }
            current = Some(record(value.trim(), vec![]));
        } else if let Some(r) = &mut current {
            r.tag(code, value);
        } else if code != 999 {
            return Err("DXF не начинается с раздела".into());
        }
    }
    if let Some(r) = current {
        result.push(r);
    }
    if result.last().is_none_or(|r| r.kind != "EOF") {
        return Err("DXF не завершён".into());
    }
    Ok(result)
}
fn serialize(records: &[Record]) -> String {
    let mut out = String::new();
    use std::fmt::Write;
    for r in records {
        writeln!(out, "0\n{}", r.kind).unwrap();
        for (c, s) in &r.tags {
            writeln!(out, "{c}\n{s}").unwrap();
        }
    }
    out
}
fn chunks(value: &str) -> Vec<String> {
    let mut out = vec![];
    let mut part = String::new();
    for c in value.chars() {
        if part.len() + c.len_utf8() > 240 {
            out.push(std::mem::take(&mut part));
        }
        part.push(c);
    }
    if !part.is_empty() {
        out.push(part);
    }
    out
}
struct Writer {
    next: u64,
    owner: String,
}
impl Writer {
    fn handle(&mut self) -> String {
        self.next += 1;
        format!("{:X}", self.next)
    }
    fn object(&mut self, kind: &str, owner: &str, class: &str) -> Record {
        record(
            kind,
            vec![(5, self.handle()), (330, owner.into()), (100, class.into())],
        )
    }
    fn entity(&mut self, kind: &str, layer: &str, class: &str) -> Record {
        let owner = self.owner.clone();
        let mut r = self.object(kind, &owner, "AcDbEntity");
        r.tag(8, layer);
        r.tag(100, class);
        r
    }
    fn point(&mut self, p: Point, layer: &str) -> Record {
        let mut r = self.entity("POINT", layer, "AcDbPoint");
        r.tag(10, p[0]);
        r.tag(20, p[1]);
        r.tag(30, 0);
        r
    }
    fn poly(&mut self, shape: &Shape, offset: Point, layer: &str) -> Record {
        let mut r = self.entity("LWPOLYLINE", layer, "AcDbPolyline");
        r.tag(90, shape.vertices.len());
        r.tag(70, usize::from(shape.closed));
        for v in &shape.vertices {
            r.tag(10, v.point[0] + offset[0]);
            r.tag(20, v.point[1] + offset[1]);
            if v.bulge != 0. {
                r.tag(42, v.bulge);
            }
        }
        r
    }
}
pub(super) fn source_layer(c: &Contour, floor: u64, order: LayerOrder) -> String {
    let floor = if floor == 0 {
        "global".into()
    } else {
        floor.to_string()
    };
    let load = c.load.as_ref();
    let kind = match c.kind {
        Kind::Slab => "plate",
        Kind::Hole => "hole",
        Kind::WallOpening => "wall_opening",
        Kind::Support => "wall",
        Kind::Column => "column",
        Kind::Beam => "beam",
        Kind::Axis => "axis",
        Kind::Foundation => "foundation",
        Kind::LoadPoint if load.is_some_and(|l| l.moment) => "point_moment",
        Kind::LoadPoint => "point_load",
        Kind::LoadLine => "line_load",
        Kind::LoadArea => "area_load",
        Kind::LoadHole => "load_hole",
        Kind::Restraint => "line_support",
        Kind::PointRestraint => "point_support",
        Kind::Auxiliary => "auxiliary",
        Kind::Space => "space",
        Kind::RigidLink => "rigid_link",
        Kind::Punching => "sum_area",
        Kind::Triangulation => "mesh_limit",
        Kind::MeshRegion => "mesh_region",
    };
    let name = match order {
        LayerOrder::FloorType => format!("{floor}_{kind}"),
        LayerOrder::TypeFloor => format!("{kind}_{floor}"),
    };
    if let Some(l) = load {
        format!("{name}_L{}", l.case_id)
    } else {
        name
    }
}
fn section_shape(size: [f64; 2]) -> Shape {
    Shape {
        vertices: vec![
            [-size[0] / 2., -size[1] / 2.],
            [size[0] / 2., -size[1] / 2.],
            [size[0] / 2., size[1] / 2.],
            [-size[0] / 2., size[1] / 2.],
        ]
        .into_iter()
        .map(|point| Vertex { point, bulge: 0. })
        .collect(),
        closed: true,
        angle: 0.,
    }
}

fn drawing_bounds(m: &Manifest) -> [f64; 4] {
    fn add(b: &mut [f64; 4], p: Point) {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for item in &m.items {
        let xy = |p: Point| [p[0] + item.offset[0], p[1] + item.offset[1]];
        let s = &item.original;
        for v in &s.vertices {
            add(&mut bounds, xy(v.point));
        }
        if let Some(size) = item.section {
            if let Some(v) = s.vertices.first() {
                let (sin, cos) = s.angle.sin_cos();
                for p in section_shape(size).vertices {
                    add(
                        &mut bounds,
                        xy([
                            v.point[0] + p.point[0] * cos - p.point[1] * sin,
                            v.point[1] + p.point[0] * sin + p.point[1] * cos,
                        ]),
                    );
                }
            }
        }
        for i in 0..if s.closed {
            s.vertices.len()
        } else {
            s.vertices.len().saturating_sub(1)
        } {
            let v = &s.vertices[i];
            let b = v.bulge;
            if b.abs() < 1e-12 {
                continue;
            }
            let a = xy(v.point);
            let end = xy(s.vertices[(i + 1) % s.vertices.len()].point);
            let dx = end[0] - a[0];
            let dy = end[1] - a[1];
            let k = (1. - b * b) / (4. * b);
            let center = [
                (a[0] + end[0]) * 0.5 - dy * k,
                (a[1] + end[1]) * 0.5 + dx * k,
            ];
            let radius = (a[0] - center[0]).hypot(a[1] - center[1]);
            let start = (a[1] - center[1]).atan2(a[0] - center[0]);
            let sweep = 4. * b.atan();
            for angle in [
                0.,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
                3. * std::f64::consts::FRAC_PI_2,
            ] {
                let delta = if sweep >= 0. {
                    angle - start
                } else {
                    start - angle
                }
                .rem_euclid(std::f64::consts::TAU);
                if delta <= sweep.abs() + 1e-10 {
                    add(
                        &mut bounds,
                        [
                            center[0] + radius * angle.cos(),
                            center[1] + radius * angle.sin(),
                        ],
                    );
                }
            }
        }
    }
    if bounds.iter().any(|v| !v.is_finite()) {
        [0., 0., 1000., 1000.]
    } else {
        bounds
    }
}

pub(super) fn write(m: &Manifest) -> Result<String, String> {
    // Empty standard DXF scaffold includes model/paper layouts and ownership.
    // All source entities, metadata and geometry are generated here in Rust.
    let mut records = parse(include_bytes!("external_editor_seed.dxf"))?;
    let bounds = drawing_bounds(m);
    for r in &mut records {
        if r.kind == "SECTION" && r.s(2) == "HEADER" {
            let mut variable = String::new();
            for (code, value) in &mut r.tags {
                if *code == 9 {
                    variable = value.clone();
                }
                if matches!(variable.as_str(), "$EXTMIN" | "$EXTMAX") {
                    let k = usize::from(variable == "$EXTMAX") * 2;
                    match code {
                        10 => *value = bounds[k].to_string(),
                        20 => *value = bounds[k + 1].to_string(),
                        30 => *value = "0".into(),
                        _ => (),
                    }
                }
            }
        }
        if r.kind == "VPORT" && r.s(2).eq_ignore_ascii_case("*Active") {
            let aspect = r.n(41, 1.333)?.max(0.1);
            let height = ((bounds[3] - bounds[1]).max(1000.))
                .max((bounds[2] - bounds[0]).max(1000.) / aspect)
                * 1.15;
            for (code, value) in &mut r.tags {
                match code {
                    12 => *value = ((bounds[0] + bounds[2]) * 0.5).to_string(),
                    22 => *value = ((bounds[1] + bounds[3]) * 0.5).to_string(),
                    40 => *value = height.to_string(),
                    _ => (),
                }
            }
        }
    }
    let model = records
        .iter()
        .find(|r| r.kind == "BLOCK_RECORD" && r.s(2) == "*Model_Space")
        .ok_or("Нет ModelSpace")?
        .s(5)
        .to_owned();
    let root = records
        .iter()
        .find(|r| r.kind == "DICTIONARY" && r.s(330) == "0")
        .ok_or("Нет словаря DXF")?
        .s(5)
        .to_owned();
    let mut w = Writer {
        next: 0x1000,
        owner: model,
    };
    let xrecord = w.handle();
    let root_record = records
        .iter_mut()
        .find(|r| r.kind == "DICTIONARY" && r.s(5) == root)
        .unwrap();
    root_record.tag(3, APPID);
    root_record.tag(350, &xrecord);
    let mut manifest = record(
        "XRECORD",
        vec![
            (5, xrecord),
            (330, root),
            (100, "AcDbXrecord".into()),
            (280, "1".into()),
        ],
    );
    for chunk in chunks(&serde_json::to_string(m).map_err(|e| e.to_string())?) {
        manifest.tag(1, chunk);
    }
    let layers = m
        .items
        .iter()
        .map(|i| i.layer.clone())
        .collect::<BTreeSet<_>>();
    let mut extra_tables = BTreeMap::<String, Vec<Record>>::new();
    let mut table = String::new();
    let mut table_handles = BTreeMap::new();
    for r in &records {
        if r.kind == "TABLE" {
            table = r.s(2).into();
            table_handles.insert(table.clone(), r.s(5).to_owned());
        }
        if r.kind == "ENDTAB" {
            table.clear();
        }
    }
    let layer_template = records
        .iter()
        .find(|r| r.kind == "LAYER" && r.s(2) == "0")
        .ok_or("Нет базового слоя DXF")?
        .clone();
    for (i, layer) in layers.iter().enumerate() {
        // AutoCAD requires the plot-style and material references too; generic
        // DXF readers may accept an incomplete symbol record without them.
        let mut r = layer_template.clone();
        let handle = w.handle();
        for (code, value) in &mut r.tags {
            match code {
                5 => *value = handle.clone(),
                2 => *value = layer.clone(),
                70 => *value = "0".into(),
                62 => *value = (1 + i % 6).to_string(),
                _ => (),
            }
        }
        r.tag(290, 0);
        extra_tables.entry("LAYER".into()).or_default().push(r);
    }
    let mut appid = w.object("APPID", &table_handles["APPID"], "AcDbSymbolTableRecord");
    appid.tag(100, "AcDbRegAppTableRecord");
    appid.tag(2, APPID);
    appid.tag(70, 0);
    extra_tables.entry("APPID".into()).or_default().push(appid);
    let mut blocks = vec![];
    let mut entities = vec![];
    for item in &m.items {
        let layer = item.layer.clone();
        let mut entity = if let Some(section) = item.section {
            let name = format!("RCF_COL_{}", item.id);
            let mut br = w.object(
                "BLOCK_RECORD",
                &table_handles["BLOCK_RECORD"],
                "AcDbSymbolTableRecord",
            );
            br.tag(100, "AcDbBlockTableRecord");
            br.tag(2, &name);
            br.tag(70, 4);
            let br_id = br.s(5).to_owned();
            extra_tables
                .entry("BLOCK_RECORD".into())
                .or_default()
                .push(br);
            let old_owner = std::mem::replace(&mut w.owner, br_id);
            let mut begin = w.entity("BLOCK", "0", "AcDbBlockBegin");
            begin.tag(2, &name);
            begin.tag(70, 0);
            begin.tag(10, 0);
            begin.tag(20, 0);
            begin.tag(30, 0);
            begin.tag(3, &name);
            begin.tag(1, "");
            blocks.push(begin);
            blocks.push(w.poly(&section_shape(section), [0., 0.], "0"));
            blocks.push(w.point([0., 0.], "0"));
            blocks.push(w.entity("ENDBLK", "0", "AcDbBlockEnd"));
            w.owner = old_owner;
            let mut r = w.entity("INSERT", &layer, "AcDbBlockReference");
            r.tag(2, name);
            r.tag(10, item.original.vertices[0].point[0] + item.offset[0]);
            r.tag(20, item.original.vertices[0].point[1] + item.offset[1]);
            r.tag(30, 0);
            r.tag(50, item.original.angle.to_degrees());
            r
        } else if item.original.vertices.len() == 1 {
            w.point(
                [
                    item.original.vertices[0].point[0] + item.offset[0],
                    item.original.vertices[0].point[1] + item.offset[1],
                ],
                &layer,
            )
        } else {
            w.poly(&item.original, item.offset, &layer)
        };
        entity.tag(1001, APPID);
        for chunk in chunks(
            &serde_json::to_string(&Tag {
                project: m.project.clone(),
                id: item.id,
            })
            .unwrap(),
        ) {
            entity.tag(1000, chunk);
        }
        entities.push(entity);
    }
    let mut out = vec![];
    let mut section = String::new();
    table.clear();
    for mut r in records {
        if r.kind == "SECTION" {
            section = r.s(2).into();
        }
        if r.kind == "TABLE" {
            table = r.s(2).into();
            if let Some(extra) = extra_tables.get(&table) {
                if let Some((_, n)) = r.tags.iter_mut().find(|(code, _)| *code == 70) {
                    *n = (n.trim().parse::<usize>().unwrap_or(0) + extra.len()).to_string();
                }
            }
        }
        if r.kind == "ENDTAB" {
            out.extend(extra_tables.remove(&table).unwrap_or_default());
        }
        if r.kind == "ENDSEC" {
            match section.as_str() {
                "BLOCKS" => out.append(&mut blocks),
                "ENTITIES" => out.append(&mut entities),
                "OBJECTS" => out.push(manifest.clone()),
                _ => (),
            }
        }
        // The template's handseed must exceed every generated handle.
        if section == "HEADER" {
            for i in 1..r.tags.len() {
                if r.tags[i - 1].0 == 9 && r.tags[i - 1].1 == "$HANDSEED" {
                    r.tags[i].1 = format!("{:X}", w.next + 1);
                }
            }
        }
        out.push(r);
    }
    Ok(serialize(&out))
}

fn poly(r: &Record) -> Result<Shape, String> {
    if (r.n(210, 0.)?).abs() > 1e-9
        || (r.n(220, 0.)?).abs() > 1e-9
        || (r.n(230, 1.)? - 1.).abs() > 1e-9
        || r.n(38, 0.)?.abs() > EPS
    {
        return Err("Сохраняйте геометрию в плоскости XY, Z=0".into());
    }
    let mut vertices: Vec<Vertex> = vec![];
    let mut y = false;
    for (code, value) in &r.tags {
        let number = || {
            value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or("Некорректная вершина DXF".to_string())
        };
        match code {
            10 => {
                if !vertices.is_empty() && !y {
                    return Err("Вершина DXF без Y".into());
                }
                vertices.push(Vertex {
                    point: [number()?, 0.],
                    bulge: 0.,
                });
                y = false;
            }
            20 => {
                let v = vertices.last_mut().ok_or("Вершина DXF без X")?;
                v.point[1] = number()?;
                y = true;
            }
            42 => vertices.last_mut().ok_or("Дуга без вершины")?.bulge = number()?,
            40 | 41 | 43 if number()?.abs() > EPS => {
                return Err(
                    "Ширина полилинии не задаёт толщину элемента FEM; оставьте нулевую ширину"
                        .into(),
                )
            }
            _ => (),
        }
    }
    if !y || vertices.len() < 2 || vertices.len() > MAX_POINTS {
        return Err("Некорректное число вершин полилинии".into());
    }
    if r.n(90, vertices.len() as f64)? != vertices.len() as f64 {
        return Err("Неверный счётчик вершин полилинии".into());
    }
    let flags = r.n(70, 0.)? as u32;
    if flags & !129 != 0 {
        return Err("Неподдерживаемые флаги полилинии".into());
    }
    let closed = flags & 1 != 0;
    if !closed {
        vertices.last_mut().unwrap().bulge = 0.;
    }
    Ok(Shape {
        vertices,
        closed,
        angle: 0.,
    })
}

fn entity_shape(
    r: &Record,
    item: &Item,
    block_defs: &BTreeMap<String, Vec<&Record>>,
) -> Result<Shape, String> {
    let mut shape = if let Some(size) = item.section {
        if r.kind != "INSERT" {
            return Err(format!("Колонна {}: блок расчленён или заменён", item.id));
        }
        if [41, 42, 43]
            .iter()
            .any(|&code| r.n(code, 1.).map_or(true, |v| (v - 1.).abs() > 1e-9))
            || r.n(70, 1.)? != 1.
            || r.n(71, 1.)? != 1.
        {
            return Err(format!(
                "Колонна {}: масштаб/массив блока не поддержан; размеры сечения задаются в FEM",
                item.id
            ));
        }
        let definition = block_defs
            .get(r.s(2))
            .ok_or("Отсутствует определение блока колонны")?;
        let b = definition[0];
        if b.n(10, 0.)?.abs() > EPS
            || b.n(20, 0.)?.abs() > EPS
            || b.n(30, 0.)?.abs() > EPS
            || definition.len() != 3
        {
            return Err("Изменено определение блока колонны".into());
        }
        let outlines = definition
            .iter()
            .filter(|r| r.kind == "LWPOLYLINE")
            .collect::<Vec<_>>();
        let origins = definition
            .iter()
            .filter(|r| r.kind == "POINT")
            .collect::<Vec<_>>();
        if outlines.len() != 1
            || origins.len() != 1
            || !poly(outlines[0])?.same(&section_shape(size))
            || origins[0].n(10, 0.)?.abs() > EPS
            || origins[0].n(20, 0.)?.abs() > EPS
            || origins[0].n(30, 0.)?.abs() > EPS
        {
            return Err(format!(
                "Колонна {}: контур сечения или точка привязки изменены внутри блока",
                item.id
            ));
        }
        Shape {
            vertices: vec![Vertex {
                point: [r.n(10, 0.)?, r.n(20, 0.)?],
                bulge: 0.,
            }],
            closed: item.original.closed,
            angle: r.n(50, 0.)?.to_radians(),
        }
    } else {
        match r.kind.as_str() {
            "LWPOLYLINE" => poly(r)?,
            "POINT" => Shape {
                vertices: vec![Vertex {
                    point: [r.n(10, 0.)?, r.n(20, 0.)?],
                    bulge: 0.,
                }],
                closed: item.original.closed,
                angle: 0.,
            },
            "LINE" => Shape {
                vertices: vec![
                    Vertex {
                        point: [r.n(10, 0.)?, r.n(20, 0.)?],
                        bulge: 0.,
                    },
                    Vertex {
                        point: [r.n(11, 0.)?, r.n(21, 0.)?],
                        bulge: 0.,
                    },
                ],
                closed: false,
                angle: 0.,
            },
            _ => {
                return Err(format!(
                    "Объект {}: нужен POINT, LINE или LWPOLYLINE с прямыми/дуговыми сегментами",
                    item.id
                ))
            }
        }
    };
    if r.n(30, 0.)?.abs() > EPS
        || r.n(31, 0.)?.abs() > EPS
        || r.n(210, 0.)?.abs() > EPS
        || r.n(220, 0.)?.abs() > EPS
        || (r.n(230, 1.)? - 1.).abs() > 1e-9
    {
        return Err("Чертёж должен оставаться плоским: XY, Z=0".into());
    }
    for v in &mut shape.vertices {
        for k in 0..2 {
            v.point[k] -= item.offset[k];
        }
    }
    Ok(shape)
}

pub(super) fn read(bytes: &[u8]) -> Result<Prepared, String> {
    let records = parse(bytes)?;
    let header = records
        .iter()
        .find(|r| r.kind == "SECTION" && r.s(2) == "HEADER")
        .ok_or("Нет заголовка DXF")?;
    if !header
        .tags
        .windows(2)
        .any(|p| p[0].0 == 9 && p[0].1 == "$INSUNITS" && p[1].1.trim() == "4")
    {
        return Err("Единицы DXF должны быть миллиметрами (INSUNITS=4)".into());
    }
    let refs = records
        .iter()
        .filter(|r| r.kind == "DICTIONARY")
        .flat_map(|r| r.tags.windows(2))
        .filter(|p| p[0].0 == 3 && p[0].1 == APPID && p[1].0 == 350)
        .map(|p| p[1].1.as_str())
        .collect::<Vec<_>>();
    if refs.len() != 1 {
        return Err("Нет однозначного паспорта внешнего редактора FEM. Выберите DXF, экспортированный этой командой".into());
    }
    let manifests = records
        .iter()
        .filter(|r| r.kind == "XRECORD" && r.s(5) == refs[0])
        .collect::<Vec<_>>();
    if manifests.len() != 1 {
        return Err("Повреждён паспорт DXF".into());
    }
    let json = manifests[0]
        .tags
        .iter()
        .filter(|(c, _)| *c == 1)
        .map(|(_, s)| s.as_str())
        .collect::<String>();
    prepare(&json, &records)
}

#[path = "external_editor_dwg.rs"]
mod dwg;

pub(super) fn read_update(bytes: &[u8]) -> Result<Prepared, String> {
    if bytes.starts_with(b"AC10") {
        dwg::read(bytes)
    } else {
        read(bytes)
    }
}

fn prepare(json: &str, records: &[Record]) -> Result<Prepared, String> {
    let manifest: Manifest =
        serde_json::from_str(json).map_err(|_| "Повреждены служебные данные чертежа")?;
    if manifest.format != FORMAT || manifest.version != 1 || manifest.items.len() > 100_000 {
        return Err("Неподдерживаемая версия внешнего чертежа".into());
    }
    let expected = manifest
        .items
        .iter()
        .map(|i| (i.id, i))
        .collect::<BTreeMap<_, _>>();
    if expected.len() != manifest.items.len() {
        return Err("Повторяющиеся ID в паспорте чертежа".into());
    }
    let mut block_defs = BTreeMap::<String, Vec<&Record>>::new();
    let mut block = None;
    let mut section = String::new();
    for r in records {
        if r.kind == "SECTION" {
            section = r.s(2).into();
        }
        if section == "BLOCKS" {
            if r.kind == "BLOCK" {
                if block_defs.contains_key(r.s(2)) {
                    return Err("Повторяющееся определение блока".into());
                }
                block = Some(r.s(2).to_owned());
                block_defs.insert(r.s(2).into(), vec![r]);
            } else if r.kind == "ENDBLK" {
                block = None;
            } else if let Some(name) = &block {
                block_defs.get_mut(name).unwrap().push(r);
            }
        }
    }
    let mut shapes = BTreeMap::new();
    let mut shape_errors = BTreeMap::new();
    let mut ignored = 0;
    let mut total = 0;
    for r in records {
        if r.kind == "SECTION" {
            section = r.s(2).into();
            continue;
        }
        if section != "ENTITIES" || r.kind == "ENDSEC" {
            continue;
        }
        let Some(start) = r.tags.iter().position(|(c, s)| *c == 1001 && s == APPID) else {
            ignored += 1;
            continue;
        };
        let raw = r.tags[start + 1..]
            .iter()
            .take_while(|(c, _)| *c != 1001)
            .filter(|(c, _)| *c == 1000)
            .map(|(_, s)| s.as_str())
            .collect::<String>();
        let tag: Tag = serde_json::from_str(&raw).map_err(|_| "Повреждён ID объекта чертежа")?;
        if tag.project != manifest.project {
            return Err("В чертеже смешаны объекты разных проектов FEM".into());
        }
        let item = *expected
            .get(&tag.id)
            .ok_or("В чертеже добавлен неизвестный объект FEM")?;
        if shapes.contains_key(&item.id) || shape_errors.contains_key(&item.id) {
            shapes.remove(&item.id);
            shape_errors.insert(
                item.id,
                format!(
                    "ID {} встречается несколько раз: объект скопирован или разбит",
                    item.id
                ),
            );
            continue;
        }
        match entity_shape(r, item, &block_defs) {
            Ok(shape) => {
                total += shape.vertices.len();
                if total > MAX_POINTS {
                    return Err("Превышено 500000 вершин чертежа".into());
                }
                shapes.insert(item.id, shape);
            }
            Err(error) => {
                shape_errors.insert(item.id, error);
            }
        }
    }
    let mut warnings = manifest
        .items
        .iter()
        .filter_map(|i| {
            i.readonly
                .as_ref()
                .map(|r| format!("{} {}: только просмотр ({r})", i.kind.label(), i.id))
        })
        .collect::<Vec<_>>();
    if ignored > 0 {
        warnings.push(format!(
            "Служебные подписи/объекты без ID FEM: {ignored}; не используются для обновления"
        ));
    }
    Ok(Prepared {
        manifest,
        shapes,
        shape_errors,
        warnings,
    })
}
