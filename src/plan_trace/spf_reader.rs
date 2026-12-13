//! Bounded, read-only decoder for the directly serialized SAPFIR 2021 SPF format.
//! Unknown geometry is omitted with object-specific warnings, never synthesized.
//! The input bytes remain the only source of model data on native and wasm.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForceUnit {
    TonForce,
    KiloNewton,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct Storey {
    pub id: u64,
    pub name: String,
    /// Physical lower storey level (native GetValueLevel[0]).
    pub base_elevation_m: f64,
    /// Original analytical lower level; metadata, not a world translation.
    pub elevation_m: f64,
    pub height_m: f64,
    /// Direct native kind-6 models, including unsupported model types.
    pub source_object_count: usize,
}
#[derive(Clone, Debug)]
pub struct Material {
    pub id: u64,
    pub guid: String,
    pub name: String,
    pub e_mpa: f64,
    pub poisson: f64,
    pub density_kg_m3: f64,
    pub thermal_expansion_per_k: f64,
}
#[derive(Clone, Debug)]
pub struct Section {
    pub outer_m: Vec<[f64; 2]>,
}
#[derive(Clone, Debug)]
pub enum Geometry {
    Wall {
        axis: Vec<Point3>,
        bottom_m: f64,
        top_m: f64,
        thickness_m: f64,
        openings: Vec<Vec<Point3>>,
    },
    Slab {
        /// Selected native analytical plane, positioned from the physical storey base.
        outer: Vec<Point3>,
        holes: Vec<Vec<Point3>>,
        thickness_m: f64,
    },
    Beam {
        axis: Vec<Point3>,
        section: Option<Section>,
    },
    Column {
        axis: [Point3; 2],
        section: Option<Section>,
    },
}
#[derive(Clone, Debug)]
pub struct Element {
    pub id: u64,
    pub storey_id: u64,
    pub name: String,
    pub material_guid: Option<String>,
    pub geometry: Geometry,
    pub source_offset: usize,
}
#[derive(Clone, Debug)]
pub struct LoadCase {
    pub id: u32,
    pub name: String,
    pub safety_factor: f64,
    pub action_type_raw: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombinationKind {
    Rsn,
    Rsu,
}
#[derive(Clone, Debug)]
pub struct Combination {
    pub name: String,
    pub kind: CombinationKind,
    pub factors: Vec<(u32, f64)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadShape {
    Point,
    Line,
    Area,
}
#[derive(Clone, Debug)]
pub struct Load {
    pub id: u64,
    pub storey_id: u64,
    pub owner_id: Option<u64>,
    pub name: String,
    pub case_id: u32,
    pub shape: LoadShape,
    pub moment: bool,
    /// Raw M_LOAD_1/2; interpret using Project.force_unit. Safety is separate.
    pub intensity_1_tf: f64,
    pub intensity_2_tf: f64,
    pub direction: [f64; 3],
    pub points_m: Vec<Point3>,
    pub holes_m: Vec<Vec<Point3>>,
    pub raw_flags: u32,
    pub additional_scalar_3_raw: f64,
    pub additional_scalar_4_raw: f64,
}
#[derive(Clone, Debug)]
pub struct Warning {
    pub source_offset: usize,
    pub object_id: Option<u64>,
    pub message: String,
}
#[derive(Clone, Debug, Default)]
pub struct Counts {
    pub recognized_elements: usize,
    pub decoded_elements: usize,
    pub skipped_elements: usize,
    pub recognized_loads: usize,
    pub decoded_loads: usize,
    pub skipped_loads: usize,
    pub recognized_openings: usize,
    pub decoded_openings: usize,
    pub skipped_openings: usize,
}
#[derive(Clone, Debug)]
pub struct Project {
    pub format_version: String,
    pub force_unit: ForceUnit,
    pub storeys: Vec<Storey>,
    pub materials: Vec<Material>,
    pub elements: Vec<Element>,
    pub load_cases: Vec<LoadCase>,
    pub combinations: Vec<Combination>,
    pub loads: Vec<Load>,
    pub warnings: Vec<Warning>,
    pub counts: Counts,
}
type Res<T> = Result<T, String>;
const MAX_ITEMS: usize = 1_000_000;
const MAX_POINTS: usize = 100_000;
const MAX_TEXT_CHARS: usize = 4096;
#[derive(Clone, Debug)]
struct Block {
    start: usize,
    end: usize,
    kind: u32,
    tm: u32,
    parent: Option<usize>,
    children: Vec<usize>,
}
#[derive(Clone, Debug)]
struct Text {
    start: usize,
    end: usize,
    value: String,
}
#[derive(Clone, Debug)]
struct Poly {
    start: usize,
    end: usize,
    flags: u32,
    points: Vec<Point3>,
}
struct Bytes<'a>(&'a [u8]);
impl Bytes<'_> {
    fn bytes(&self, p: usize, n: usize) -> Res<&[u8]> {
        self.0
            .get(p..p.checked_add(n).ok_or("Переполнение смещения SPF")?)
            .ok_or_else(|| format!("SPF оборван на байте {p}: требуется ещё {n} байт"))
    }
    fn u16(&self, p: usize) -> Res<u16> {
        Ok(u16::from_le_bytes(self.bytes(p, 2)?.try_into().unwrap()))
    }
    fn u32(&self, p: usize) -> Res<u32> {
        Ok(u32::from_le_bytes(self.bytes(p, 4)?.try_into().unwrap()))
    }
    fn u64(&self, p: usize) -> Res<u64> {
        Ok(u64::from_le_bytes(self.bytes(p, 8)?.try_into().unwrap()))
    }
    fn f64(&self, p: usize) -> Res<f64> {
        let x = f64::from_le_bytes(self.bytes(p, 8)?.try_into().unwrap());
        if x.is_finite() {
            Ok(x)
        } else {
            Err(format!("Неконечное число SPF на байте {p}"))
        }
    }
    fn point(&self, p: usize) -> Res<Point3> {
        let v = Point3 {
            x: self.f64(p)?,
            y: self.f64(p + 8)?,
            z: self.f64(p + 16)?,
        };
        if [v.x, v.y, v.z].iter().all(|x| x.abs() <= 1e9) {
            Ok(v)
        } else {
            Err(format!(
                "Координата SPF вне допустимого диапазона на байте {p}"
            ))
        }
    }
    fn text(&self, p: usize, end: usize) -> Res<Text> {
        if self.bytes(p, 3)? != [255, 254, 255] {
            return Err(format!("Не найдена строка Unicode CString на байте {p}"));
        }
        let mut q = p + 3;
        let mut n = self.bytes(q, 1)?[0] as usize;
        q += 1;
        if n == 255 {
            n = self.u16(q)? as usize;
            q += 2;
            if n == 65535 {
                n = self.u32(q)? as usize;
                q += 4;
            }
        }
        if n > MAX_TEXT_CHARS || q.checked_add(n * 2).is_none_or(|v| v > end) {
            return Err(format!("Длина CString превышает запись на байте {p}"));
        }
        let words: Vec<u16> = self
            .bytes(q, n * 2)?
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect();
        let value =
            String::from_utf16(&words).map_err(|_| format!("Некорректный UTF-16 на байте {p}"))?;
        if value
            .chars()
            .any(|x| x.is_control() && !matches!(x, '\r' | '\n' | '\t'))
        {
            return Err(format!(
                "Недопустимый управляющий символ в CString на байте {p}"
            ));
        }
        Ok(Text {
            start: p,
            end: q + n * 2,
            value,
        })
    }
    fn texts(&self, start: usize, end: usize) -> Vec<Text> {
        let mut out = Vec::new();
        let mut p = start;
        while p + 3 <= end {
            if self.0.get(p..p + 3) == Some(&[255, 254, 255]) {
                if let Ok(s) = self.text(p, end) {
                    p = s.end;
                    out.push(s);
                    continue;
                }
                p += 3;
            } else {
                p += 1;
            }
        }
        out
    }
}
fn positions(d: &[u8], start: usize, end: usize, needle: &[u8]) -> Vec<usize> {
    d.get(start..end)
        .map(|s| {
            s.windows(needle.len())
                .enumerate()
                .filter_map(|(i, x)| (x == needle).then_some(start + i))
                .collect()
        })
        .unwrap_or_default()
}
fn near(a: Point3, b: Point3) -> bool {
    (a.x - b.x).abs() < 1e-7 && (a.y - b.y).abs() < 1e-7 && (a.z - b.z).abs() < 1e-7
}
fn shifted(mut p: Point3, z: f64) -> Point3 {
    p.z += z;
    p
}
fn warning(out: &mut Project, b: &Block, id: Option<u64>, message: impl Into<String>) {
    out.warnings.push(Warning {
        source_offset: b.start,
        object_id: id,
        message: message.into(),
    });
}
fn blocks(d: &Bytes) -> Res<Vec<Block>> {
    let mut stack = Vec::new();
    let mut result: Vec<Block> = Vec::new();
    let mut p = 0;
    while p + 12 <= d.0.len() {
        let start = &d.0[p..p + 12] == b"TagSyncBegin";
        let end = &d.0[p..p + 12] == b"TagSyncEnd  ";
        if !start && !end {
            p += 1;
            continue;
        }
        let kind = d.u32(p + 12)?;
        if start && kind == 777 && p + 16 == d.0.len() {
            if !stack.is_empty() {
                return Err("Терминатор SPF найден внутри незавершённого блока".into());
            }
            p += 16;
            continue;
        }
        if start {
            if result.len() >= MAX_ITEMS || stack.len() >= 128 {
                return Err("Превышено допустимое число или глубина блоков SPF".into());
            }
            let parent = stack.last().copied();
            let i = result.len();
            result.push(Block {
                start: p,
                end: 0,
                kind,
                tm: if kind == 6 { d.u32(p + 16)? } else { 0 },
                parent,
                children: Vec::new(),
            });
            if let Some(j) = parent {
                result[j].children.push(i);
            }
            stack.push(i);
        } else {
            let i = stack
                .pop()
                .ok_or_else(|| format!("Конец блока SPF без начала на байте {p}"))?;
            if result[i].kind != kind {
                return Err(format!(
                    "Типы начала и конца блока SPF различаются на байте {p}"
                ));
            }
            result[i].end = p + 16;
        }
        p += 16;
    }
    if !stack.is_empty() {
        return Err("SPF оборван: остались незавершённые блоки".into());
    }
    if result.is_empty() {
        return Err("Не найдены блоки модели SPF".into());
    }
    Ok(result)
}
fn own_ranges(b: &Block, bb: &[Block]) -> Vec<(usize, usize)> {
    let mut p = b.start + 16;
    let mut r = Vec::new();
    for &i in &b.children {
        let c = &bb[i];
        if p < c.start {
            r.push((p, c.start));
        }
        p = c.end;
    }
    if p < b.end - 16 {
        r.push((p, b.end - 16));
    }
    r
}
fn header(d: &Bytes, b: &Block, bb: &[Block]) -> Res<(u64, Text, Vec<Text>)> {
    let end = b.children.first().map_or(b.end - 16, |&i| bb[i].start);
    let texts = d.texts(b.start + 16, end);
    let name = texts
        .iter()
        .find(|s| {
            s.start >= b.start + 12
                && d.u64(s.start - 12)
                    .is_ok_and(|id| id > 0 && id < 1_000_000_000)
                && d.u32(s.start - 4).is_ok_and(|x| x < 1_000_000)
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "Не распознан заголовок имени/ID объекта на байте {}",
                b.start
            )
        })?;
    Ok((d.u64(name.start - 12)?, name, texts))
}
fn parse_poly(d: &Bytes, p: usize, end: usize) -> Res<Poly> {
    if d.u32(p)? != 4 || d.u32(p + 4)? != 2 {
        return Err("Не поддерживается заголовок полилинии".into());
    }
    let n = d.u32(p + 66)? as usize;
    if n == 0 || n > MAX_POINTS || p.checked_add(72 + n * 128).is_none_or(|x| x > end) {
        return Err("Число сегментов полилинии выходит за запись".into());
    }
    let mut points = Vec::with_capacity(n + 1);
    for i in 0..n {
        let q = p + 70 + i * 128;
        if d.u32(q)? != 1 || d.u32(q + 4)? != 7 || d.u32(q + 8)? != 2 {
            return Err("Не поддерживается тип кривой или версия сегмента".into());
        }
        let a = d.point(q + 30)?;
        let b = d.point(q + 54)?;
        if i == 0 {
            points.push(a);
        } else if !near(*points.last().unwrap(), a) {
            return Err("Сегменты полилинии не соединены".into());
        }
        points.push(b);
    }
    Ok(Poly {
        start: p,
        end: p + 72 + n * 128,
        flags: d.u32(p + 38)?,
        points,
    })
}
fn polylines(d: &Bytes, b: &Block, bb: &[Block]) -> Vec<Poly> {
    let mut out = Vec::new();
    for (a, z) in own_ranges(b, bb) {
        for p in positions(d.0, a, z, &[4, 0, 0, 0, 2, 0, 0, 0]) {
            if let Ok(v) = parse_poly(d, p, z) {
                out.push(v);
            }
        }
    }
    out
}
fn closed(poly: &Poly) -> bool {
    poly.points.len() >= 3
        && (poly.flags & 1 != 0 || near(poly.points[0], *poly.points.last().unwrap()))
}
fn polygon(poly: &Poly, z: f64) -> Res<Vec<Point3>> {
    if !closed(poly) {
        return Err("Контур не замкнут и не содержит подтверждённого флага Closed".into());
    }
    let n = poly.points.len() - usize::from(near(poly.points[0], *poly.points.last().unwrap()));
    Ok(poly.points[..n].iter().map(|&p| shifted(p, z)).collect())
}
fn guid(d: &[u8]) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        u32::from_le_bytes(d[..4].try_into().unwrap()),
        u16::from_le_bytes(d[4..6].try_into().unwrap()),
        u16::from_le_bytes(d[6..8].try_into().unwrap()),
        d[8],
        d[9],
        d[10],
        d[11],
        d[12],
        d[13],
        d[14],
        d[15]
    )
}

/// Decode a supported SPF. A project with zero decoded geometry is an error.
pub fn decode(data: &[u8]) -> Res<Project> {
    if data.len() > 256 * 1024 * 1024 {
        return Err("Размер SPF превышает ограничение 256 МиБ".into());
    }
    if data.get(32..47) != Some(b"Prog-SAPFIR.EXE".as_slice()) {
        return Err("Файл не содержит поддерживаемого заголовка САПФИР SPF".into());
    }
    let d = Bytes(data);
    let bb = blocks(&d)?;
    let format_version: String = data
        .get(52..76)
        .unwrap_or_default()
        .iter()
        .take_while(|&&v| v != 0)
        .map(|&v| v as char)
        .collect();
    if format_version != "11.1.3.103" {
        return Err(format!(
            "Версия SPF {format_version:?} не проверена. Поддерживается САПФИР 2021, формат 11.1.3.103"
        ));
    }
    let mut out = Project {
        format_version,
        force_unit: ForceUnit::Unknown,
        storeys: Vec::new(),
        materials: Vec::new(),
        elements: Vec::new(),
        load_cases: Vec::new(),
        combinations: Vec::new(),
        loads: Vec::new(),
        warnings: Vec::new(),
        counts: Counts::default(),
    };
    out.warnings.push(Warning{source_offset:0,object_id:None,message:"Единицы силы и правило знаков моментов TM22 для произвольного SPF не подтверждены. Перед применением нагрузок выберите единицы исходного документа. Исходные интенсивности и направления сохранены отдельно.".into()});
    let mut floor_by_block = HashMap::new();
    let mut identities = HashMap::new();
    for (i, b) in bb.iter().enumerate().filter(|(_, b)| {
        b.kind == 6 && matches!(b.tm, 4 | 5 | 10 | 11 | 12 | 13 | 21 | 22 | 30 | 32)
    }) {
        if let Ok((id, name, texts)) = header(&d, b, &bb) {
            identities.insert(i, id);
            if b.tm == 4 {
                let decoded = (|| -> Res<Storey> {
                    let comment = texts
                        .iter()
                        .find(|s| s.start > name.start)
                        .ok_or("Отсутствует служебная строка этажа")?;
                    let p = comment.end + 20;
                    let v = Storey {
                        id,
                        name: name.value.clone(),
                        base_elevation_m: d.f64(p)?,
                        elevation_m: d.f64(p)? + d.f64(p + 32)?,
                        height_m: d.f64(p + 8)?,
                        source_object_count: b
                            .children
                            .iter()
                            .filter(|&&j| bb[j].kind == 6)
                            .count(),
                    };
                    if v.elevation_m.abs() > 1e8
                        || v.base_elevation_m.abs() > 1e8
                        || v.height_m <= 0.
                        || v.height_m > 10000.
                    {
                        return Err("Недопустимые отметки или высота этажа".into());
                    }
                    Ok(v)
                })();
                match decoded {
                    Ok(v) => {
                        floor_by_block.insert(i, out.storeys.len());
                        out.storeys.push(v);
                    }
                    Err(e) => warning(&mut out, b, Some(id), e),
                }
            }
        }
    }
    for b in bb.iter().filter(|b| b.kind == 1 && b.parent.is_none()) {
        for s in d.texts(b.start, b.end) {
            if s.start < 16
                || d.u32(s.start - 16).ok() != Some(9)
                || d.u32(s.start - 12).ok() != Some(1)
            {
                continue;
            }
            let parsed = (|| -> Res<Material> {
                let comment = d.text(s.end + 28, b.end)?;
                let p = comment.end;
                let v = Material {
                    id: d.u64(s.start - 8)?,
                    guid: guid(d.bytes(s.end, 16)?),
                    name: s.value.clone(),
                    e_mpa: d.f64(p)?,
                    poisson: d.f64(p + 8)?,
                    density_kg_m3: d.f64(p + 16)?,
                    thermal_expansion_per_k: d.f64(p + 24)?,
                };
                if v.e_mpa <= 0. || !(0.0..0.5).contains(&v.poisson) || v.density_kg_m3 < 0. {
                    return Err("Недопустимые параметры материала".into());
                }
                Ok(v)
            })();
            if let Ok(m) = parsed {
                out.materials.push(m);
            }
        }
    }
    decode_cases(&d, &bb, &mut out)?;
    let sections = decode_sections(&d, &bb, &floor_by_block, &out.storeys, &identities);
    out.counts.recognized_openings = bb
        .iter()
        .filter(|b| b.kind == 6 && matches!(b.tm, 30 | 31 | 32))
        .count();
    out.counts.skipped_openings = out.counts.recognized_openings;
    for (i, b) in bb
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == 6 && matches!(b.tm, 10 | 11 | 12 | 13 | 21 | 22))
    {
        let is_load = matches!(b.tm, 21 | 22);
        if is_load {
            out.counts.recognized_loads += 1
        } else {
            out.counts.recognized_elements += 1
        }
        let mut ancestor = Some(i);
        let mut floor = None;
        while let Some(k) = ancestor {
            if let Some(&f) = floor_by_block.get(&k) {
                floor = Some(f);
                break;
            }
            ancestor = bb[k].parent;
        }
        let parsed = (|| -> Res<()> {
            let f = floor.ok_or("Не восстановлен родительский этаж")?;
            let storey = out.storeys[f].clone();
            let (id, name, texts) = header(&d, b, &bb)?;
            if is_load {
                let load = decode_load(&d, b, &bb, &storey, id, &name, &texts, &identities)?;
                if !out.load_cases.iter().any(|c| c.id == load.case_id) {
                    return Err(format!(
                        "Нагрузка ссылается на отсутствующее загружение {}",
                        load.case_id
                    ));
                }
                if load.additional_scalar_3_raw != 0. || load.additional_scalar_4_raw != 0. {
                    warning(
                        &mut out,
                        b,
                        Some(id),
                        format!(
                            "Дополнительные поля нагрузки сохранены без применения: {}, {}; требуется проверка их смысла",
                            load.additional_scalar_3_raw, load.additional_scalar_4_raw
                        ),
                    );
                }
                out.loads.push(load);
            } else {
                let geometry = decode_geometry(&d, b, &bb, &storey, sections.get(&id).cloned())?;
                let material_guid = texts
                    .iter()
                    .filter(|s| s.start > name.start)
                    .find(|s| out.materials.iter().any(|m| m.guid == s.value))
                    .map(|s| s.value.clone());
                if matches!(
                    &geometry,
                    Geometry::Beam { section: None, .. } | Geometry::Column { section: None, .. }
                ) {
                    warning(
                        &mut out,
                        b,
                        Some(id),
                        "Сечение не распознано; необходимо назначить подтверждённую жёсткость",
                    );
                }
                out.elements.push(Element {
                    id,
                    storey_id: storey.id,
                    name: name.value,
                    material_guid,
                    geometry,
                    source_offset: b.start,
                });
                out.counts.decoded_openings += b
                    .children
                    .iter()
                    .filter(|&&j| matches!(bb[j].tm, 30 | 31 | 32))
                    .count();
            }
            Ok(())
        })();
        if let Err(e) = parsed {
            warning(
                &mut out,
                b,
                identities.get(&i).copied(),
                format!(
                    "Пропущен {}: {e}",
                    if is_load {
                        "объект нагрузки"
                    } else {
                        "элемент"
                    }
                ),
            );
        }
    }
    out.counts.decoded_elements = out.elements.len();
    out.counts.skipped_elements = out.counts.recognized_elements - out.elements.len();
    out.counts.decoded_loads = out.loads.len();
    out.counts.skipped_loads = out.counts.recognized_loads - out.loads.len();
    out.counts.skipped_openings = out.counts.recognized_openings - out.counts.decoded_openings;
    if out.elements.is_empty() {
        return Err(format!(
            "В SPF распознано элементов: {}, но не удалось безопасно восстановить ни одного геометрического элемента (замечаний: {})",
            out.counts.recognized_elements,
            out.warnings.len()
        ));
    }
    Ok(out)
}

fn decode_geometry(
    d: &Bytes,
    b: &Block,
    bb: &[Block],
    f: &Storey,
    section: Option<Section>,
) -> Res<Geometry> {
    let polys = polylines(d, b, bb);
    match b.tm {
        11 => {
            let p = polys
                .iter()
                .find(|p| p.flags & 0x201 == 0x201 && closed(p))
                .ok_or("Не найден подтверждённый замкнутый контур плиты")?;
            let mut level = d.f64(
                p.start
                    .checked_sub(16)
                    .ok_or("Недопустимое смещение заголовка плиты")?,
            )?;
            let flags = d.u32(
                p.start
                    .checked_sub(20)
                    .ok_or("Недопустимое смещение флагов плиты")?,
            )?;
            // Current/upper reference flag verified against all 1338 slabs.
            if flags & 1 == 0 {
                level += f.height_m;
            }
            let thickness = d.f64(p.start - 8)?;
            if !(1e-6..1e3).contains(&thickness) {
                return Err("Недопустимая толщина плиты".into());
            }
            // Native M_ANLEVEL is stored in flags bits 14..15. The source
            // top reference remains physical; the selected shell plane can
            // be top, centre, or bottom without adding the storey analytical shift.
            let plane_shift = match (flags >> 14) & 3 {
                0 => -thickness / 2., // M_LEVEL_MD
                1 => 0.,              // M_LEVEL_UP
                2 => -thickness,      // M_LEVEL_DN
                mode => {
                    return Err(format!(
                        "Неподдерживаемая аналитическая плоскость плиты M_ANLEVEL={mode}"
                    ));
                }
            };
            let outer = polygon(p, f.base_elevation_m + level + plane_shift)?;
            let holes = decode_openings(d, b, bb, None, outer[0].z, f.base_elevation_m)?;
            Ok(Geometry::Slab {
                outer,
                holes,
                thickness_m: thickness,
            })
        }
        10 => {
            let p = polys
                .first()
                .ok_or("Не найдена подтверждённая прямая ось стены")?;
            if p.points.len() != 2 {
                return Err("Отметки многосегментной стены не поддерживаются".into());
            }
            let q = p.end;
            let t = d.f64(q)?;
            let t2 = d.f64(q + 8)?;
            let top = d.f64(q + 16)?;
            let top2 = d.f64(q + 24)?;
            let bottom = d.f64(q + 32)?;
            let bottom2 = d.f64(q + 40)?;
            if !(1e-6..100.).contains(&t)
                || (t - t2).abs() > 1e-8
                || (top - top2).abs() > 1e-8
                || (bottom - bottom2).abs() > 1e-8
            {
                return Err(
                    "Переменная толщина/наклон стены или неподдерживаемая версия свойств".into(),
                );
            }
            let flags = d.u32(p.start - 4)?;
            if (p.points[0].z - p.points[1].z).abs() > 1e-8 {
                return Err("Наклонная ось стены не поддерживается".into());
            }
            let z0 = p.points[0].z
                + f.base_elevation_m
                + bottom
                + if flags & 0x20_0000 == 0 {
                    f.height_m
                } else {
                    0.
                };
            let z1 = p.points[0].z
                + f.base_elevation_m
                + top
                + if flags & 0x48 == 0x48 { 0. } else { f.height_m };
            if z1 <= z0 + 1e-6 || z1 - z0 > 1e4 {
                return Err("Флаги отметок стены не дают положительной высоты".into());
            }
            let axis: Vec<_> = p.points.iter().map(|&v| Point3 { z: z0, ..v }).collect();
            let openings = decode_openings(d, b, bb, Some(&axis), z0, f.base_elevation_m)?;
            Ok(Geometry::Wall {
                axis,
                bottom_m: z0,
                top_m: z1,
                thickness_m: t,
                openings,
            })
        }
        13 => {
            let native: Vec<_> = polys
                .iter()
                .filter(|p| p.start >= b.start + 44 && d.u32(p.start - 44).ok() == Some(130))
                .collect();
            let mut candidates = polys.iter().filter(|p| {
                p.start >= b.start + 44
                    && if native.is_empty() {
                        d.u32(p.start - 44).ok() == Some(0x80501)
                    } else {
                        d.u32(p.start - 44).ok() == Some(130)
                    }
            });
            let p = candidates
                .next()
                .ok_or("Не распознана запись отметки/оси балки")?;
            if candidates.next().is_some() {
                return Err("Обнаружено несколько возможных записей оси/отметки балки".into());
            }
            // Native GetAxisLine/GetBox and all 493 nonzero-level beam records
            // agree: the serialized axis already contains M_LEVEL. Parent
            // GetValueLevel[0] is the physical base, while elevation_m also
            // contains an analytical storey offset. Add the physical base once.
            // See the development-only native-coordinate evidence in target.
            Ok(Geometry::Beam {
                axis: p
                    .points
                    .iter()
                    .map(|&v| shifted(v, f.base_elevation_m))
                    .collect(),
                section: rotate_section(section, d.f64(p.start - 40)?),
            })
        }
        12 => {
            let mut candidates = Vec::new();
            for (a, z) in own_ranges(b, bb) {
                for p in positions(
                    d.0,
                    a,
                    z,
                    &[0xcd, 0xcc, 0x4c, 0x3e, 0xcd, 0xcc, 0x4c, 0x3e, 1, 0, 0, 0],
                ) {
                    if p < b.start + 76 {
                        continue;
                    }
                    let q = p - 24;
                    let flags = d.u32(q - 52)?;
                    if !matches!(flags & 3, 1 | 2) {
                        continue;
                    }
                    if let Ok(v) = d.point(q) {
                        candidates.push((q, flags, v));
                    }
                }
            }
            if candidates.len() != 1 {
                return Err(format!(
                    "Неоднозначная запись положения колонны (кандидатов: {})",
                    candidates.len()
                ));
            }
            let (p, flags, v) = candidates[0];
            let top = d.f64(p - 44)?;
            let bottom = d.f64(p - 36)?;
            if bottom.abs() > 1e-8 {
                return Err(
                    "Положение и отметка колонны различаются; преобразование не подтверждено"
                        .into(),
                );
            }
            let z0 = f.base_elevation_m + v.z;
            let z1 = f.base_elevation_m + top + if flags & 3 == 2 { f.height_m } else { 0. };
            if z1 <= z0 + 1e-6 {
                return Err("Недопустимая высота колонны".into());
            }
            Ok(Geometry::Column {
                axis: [Point3 { z: z0, ..v }, Point3 { z: z1, ..v }],
                section: rotate_section(section, d.f64(p - 8)?),
            })
        }
        _ => Err("Тип элемента не поддерживается".into()),
    }
}

fn decode_load(
    d: &Bytes,
    b: &Block,
    bb: &[Block],
    f: &Storey,
    id: u64,
    name: &Text,
    texts: &[Text],
    ids: &HashMap<usize, u64>,
) -> Res<Load> {
    let empty: Vec<_> = texts
        .iter()
        .filter(|s| s.start > name.start && s.value.is_empty())
        .collect();
    let anchor = empty.get(1).ok_or("Не найдена граница данных нагрузки")?;
    let p = anchor.end;
    if p + 120 > b.end - 16 {
        return Err("Данные нагрузки оборваны".into());
    }
    let flags = d.u32(anchor.start - 4)?;
    let dir = d.point(p + 96)?;
    let shape = match flags & 7 {
        1 => LoadShape::Point,
        2 => LoadShape::Line,
        4 => LoadShape::Area,
        _ => return Err("Флаги формы нагрузки не поддерживаются".into()),
    };
    let mut holes = Vec::new();
    let points = match shape {
        LoadShape::Point => {
            return Err(
                "Локальная/мировая система положения точечной нагрузки независимо не подтверждена"
                    .into(),
            );
        }
        LoadShape::Line => {
            let polys = polylines(d, b, bb);
            if polys.len() == 1 {
                polys[0]
                    .points
                    .iter()
                    .map(|&v| shifted(v, f.base_elevation_m))
                    .collect()
            } else if polys.is_empty() {
                vec![
                    shifted(d.point(p + 48)?, f.base_elevation_m),
                    shifted(d.point(p + 72)?, f.base_elevation_m),
                ]
            } else {
                return Err(
                    "У нагрузки несколько полилиний оси; соответствие не восстановлено".into(),
                );
            }
        }
        LoadShape::Area => {
            let polys = polylines(d, b, bb);
            let outer: Vec<_> = polys
                .iter()
                .filter(|v| v.flags & 0x80 == 0 && closed(v))
                .collect();
            if outer.len() != 1 || polys.iter().any(|v| !closed(v)) {
                return Err("Неоднозначная или незамкнутая граница площадной нагрузки".into());
            }
            for hole in polys.iter().filter(|v| v.flags & 0x80 != 0) {
                holes.push(polygon(hole, f.base_elevation_m)?);
            }
            polygon(outer[0], f.base_elevation_m)?
        }
    };
    if points.iter().all(|&v| near(v, points[0])) {
        return Err("Вырожденная геометрия нагрузки".into());
    }
    Ok(Load {
        id,
        storey_id: f.id,
        owner_id: b
            .parent
            .and_then(|i| ids.get(&i).copied())
            .filter(|&v| v != f.id),
        name: name.value.clone(),
        case_id: d.u32(p + 32)?,
        shape,
        moment: b.tm == 22,
        intensity_1_tf: d.f64(p)?,
        intensity_2_tf: d.f64(p + 8)?,
        direction: [dir.x, dir.y, dir.z],
        points_m: points,
        holes_m: holes,
        raw_flags: flags,
        additional_scalar_3_raw: d.f64(p + 16)?,
        additional_scalar_4_raw: d.f64(p + 24)?,
    })
}

fn rotate_section(section: Option<Section>, angle: f64) -> Option<Section> {
    section.map(|mut s| {
        let (sn, cs) = angle.sin_cos();
        for p in &mut s.outer_m {
            *p = [p[0] * cs - p[1] * sn, p[0] * sn + p[1] * cs];
        }
        s
    })
}

fn decode_openings(
    d: &Bytes,
    parent: &Block,
    bb: &[Block],
    wall: Option<&[Point3]>,
    plane: f64,
    storey_level: f64,
) -> Res<Vec<Vec<Point3>>> {
    let mut result = Vec::new();
    for &i in &parent.children {
        let b = &bb[i];
        if !matches!(b.tm, 30 | 31 | 32) {
            continue;
        }
        if !matches!(b.tm, 30 | 32) {
            return Err(format!(
                "У проёма на байте {} неподдерживаемая схема двери/окна; родительский элемент пропущен",
                b.start
            ));
        }
        let (_, name, texts) = header(d, b, bb)?;
        // TM32 stores generated window/door graphics first and ends with an
        // embedded CSpObjHole. Its last CString is the hole comment; the
        // original TM32 common comment belongs to the graphics object.
        let comment = if b.tm == 32 {
            if wall.is_none() || d.u32(b.start + 20)? != 8 || d.u32(b.start + 24)? != 14 {
                return Err(
                    "Версия или родительская плоскость проёма TM32 не поддерживается".into(),
                );
            }
            texts.last().filter(|s| s.value.is_empty())
        } else {
            texts.iter().find(|s| s.start > name.start)
        }
        .ok_or("Не найдено преобразование проёма")?;
        let a = comment.end;
        let p = parse_poly(d, a + 114, b.end - 16)
            .map_err(|_| "Версия контура/преобразования проёма не поддерживается")?;
        if d.f64(a + 54)?.abs() > 1e-10 || d.f64(a + 62)?.abs() > 1e-10 {
            return Err("Поворот преобразования проёма не поддерживается".into());
        }
        let pos = d.point(a + 30)?;
        let mode = d.u32(a + 26)?;
        let raw = polygon(&p, 0.)?;
        let points = if let Some(axis) = wall {
            if mode != 1 || raw.len() != 4 || axis.len() != 2 {
                return Err(
                    "Проём стены не является поддерживаемым прямоугольным локальным контуром"
                        .into(),
                );
            }
            let min_x = raw.iter().map(|v| v.x).fold(f64::INFINITY, f64::min);
            let max_x = raw.iter().map(|v| v.x).fold(f64::NEG_INFINITY, f64::max);
            let min_y = raw.iter().map(|v| v.y).fold(f64::INFINITY, f64::min);
            let max_y = raw.iter().map(|v| v.y).fold(f64::NEG_INFINITY, f64::max);
            if max_x - min_x < 1e-8
                || max_y - min_y < 1e-8
                || raw.iter().any(|v| {
                    v.z.abs() > 1e-8
                        || ((v.x - min_x).abs() > 1e-8 && (v.x - max_x).abs() > 1e-8)
                        || ((v.y - min_y).abs() > 1e-8 && (v.y - max_y).abs() > 1e-8)
                })
            {
                return Err(
                    "Локальный контур проёма стены не является прямоугольником по осям".into(),
                );
            }
            if b.tm == 32 {
                // B/H are independent typed native generator parameters.
                // A rectangle merely resembling a door is not sufficient.
                for (key, size) in [("B", max_x - min_x), ("H", max_y - min_y)] {
                    let param = texts
                        .iter()
                        .find(|s| s.value == key && d.u16(s.end).ok() == Some(5))
                        .ok_or("Параметры B/H проёма TM32 не подтверждены")?;
                    if (d.f64(param.end + 2)? - size).abs() > 1e-7 {
                        return Err("Размеры контура TM32 не совпадают с параметрами B/H".into());
                    }
                }
            }
            let dx = axis[1].x - axis[0].x;
            let dy = axis[1].y - axis[0].y;
            let len = dx.hypot(dy);
            if len < 1e-9 {
                return Err("Не определена ось родительской стены для проёма".into());
            }
            let base = d.f64(a + 78)?;
            raw.iter()
                .map(|v| {
                    let t = pos.x + v.x - base;
                    Point3 {
                        x: axis[0].x + dx / len * t,
                        y: axis[0].y + dy / len * t,
                        // Generated TM32 insertion height is storey-relative,
                        // independent of the physical bottom of its wall.
                        z: if b.tm == 32 { storey_level } else { plane } + pos.y + v.y,
                    }
                })
                .collect()
        } else {
            if mode != 0 {
                return Err("У проёма плиты обнаружено преобразование в систему стены".into());
            }
            raw.iter()
                .map(|v| Point3 {
                    x: v.x + pos.x,
                    y: v.y + pos.y,
                    z: plane,
                })
                .collect()
        };
        result.push(points);
    }
    Ok(result)
}

fn decode_sections(
    d: &Bytes,
    bb: &[Block],
    floor_by_block: &HashMap<usize, usize>,
    floors: &[Storey],
    ids: &HashMap<usize, u64>,
) -> HashMap<u64, Section> {
    let mut expected = HashMap::new();
    for (&i, &id) in ids {
        if !matches!(bb[i].tm, 12 | 13) {
            continue;
        }
        let mut p = Some(i);
        while let Some(j) = p {
            if let Some(&f) = floor_by_block.get(&j) {
                expected.insert((id, floors[f].id), i);
                break;
            }
            p = bb[j].parent;
        }
    }
    let mut out = HashMap::new();
    for b in bb.iter().filter(|b| b.kind == 6 && b.tm == 83) {
        let texts = d.texts(b.start, b.end);
        let mut rectangle = false;
        let mut width = None;
        let mut height = None;
        for s in &texts {
            if s.value == "M_GUID_GROUP"
                && d.u16(s.end).ok() == Some(8)
                && d.u32(s.end + 2).ok() == Some(72)
            {
                if let Ok(raw) = d.bytes(s.end + 6, 72) {
                    let words: Vec<u16> = raw
                        .chunks_exact(2)
                        .map(|v| u16::from_le_bytes([v[0], v[1]]))
                        .collect();
                    rectangle = String::from_utf16(&words).is_ok_and(|v| {
                        v.eq_ignore_ascii_case("7FF54307-9220-40a6-9A50-F9A5EFEA3E2B")
                    });
                }
            }
            if d.u16(s.end).ok() == Some(5) {
                if s.value == "b" {
                    width = d.f64(s.end + 2).ok();
                }
                if s.value == "h" {
                    height = d.f64(s.end + 2).ok();
                }
            }
        }
        let (Some(w), Some(h)) = (width, height) else {
            continue;
        };
        if !rectangle || !(1e-6..100.).contains(&w) || !(1e-6..100.).contains(&h) {
            continue;
        }
        let tail = texts.last().map_or(b.start, |s| s.end);
        // Native section records carry model/storey reference tuples. Both IDs
        // must match the independently parsed hierarchy, not just a byte hit.
        for p in positions(d.0, tail, b.end - 16, &[7, 0, 0, 0, 3, 0]) {
            let q = p + 6;
            if let (Ok(model), Ok(floor)) = (d.u32(q), d.u32(q + 4)) {
                if expected.contains_key(&(model as u64, floor as u64)) {
                    out.insert(
                        model as u64,
                        Section {
                            outer_m: vec![
                                [-w / 2., -h / 2.],
                                [w / 2., -h / 2.],
                                [w / 2., h / 2.],
                                [-w / 2., h / 2.],
                            ],
                        },
                    );
                }
            }
        }
    }
    out
}

fn decode_cases(d: &Bytes, bb: &[Block], out: &mut Project) -> Res<()> {
    let Some(b) = bb.iter().find(|b| b.kind == 14 && b.parent.is_none()) else {
        return Err("В SPF отсутствует раздел загружений".into());
    };
    let n = d.u32(b.start + 24)? as usize;
    if n > 100_000 {
        return Err("Превышено допустимое число загружений SPF".into());
    }
    let mut p = b.start + 28;
    let mut rsn = Vec::new();
    let mut rsu = Vec::new();
    for _ in 0..n {
        if d.u32(p)? != 9 {
            return Err(format!(
                "Неподдерживаемая версия загружения SPF на байте {p}"
            ));
        }
        let id = d.u32(p + 4)?;
        let s = d.text(p + 8, b.end - 16)?;
        let q = s.end;
        let safety = d.f64(q + 12)?;
        if safety <= 0. || safety > 100. {
            return Err("Недопустимый коэффициент надёжности загружения".into());
        }
        out.load_cases.push(LoadCase {
            id,
            name: s.value,
            safety_factor: safety,
            action_type_raw: d.u32(q)?,
        });
        p = q + 72;
        for table in [&mut rsn, &mut rsu] {
            if d.u32(p)? != 1 {
                return Err("Версия коэффициентов сочетаний не поддерживается".into());
            }
            let count = d.u32(p + 4)? as usize;
            if count > 10000 || p.checked_add(8 + count * 8).is_none_or(|v| v > b.end - 16) {
                return Err("Число коэффициентов сочетаний выходит за раздел".into());
            }
            let mut row = Vec::with_capacity(count);
            for j in 0..count {
                row.push(d.f64(p + 8 + j * 8)?);
            }
            table.push(row);
            p += 8 + count * 8;
        }
    }
    let nr = rsn.first().map_or(0, Vec::len);
    let nu = rsu.first().map_or(0, Vec::len);
    if rsn.iter().any(|v| v.len() != nr) || rsu.iter().any(|v| v.len() != nu) {
        return Err("Размеры строк матрицы сочетаний различаются".into());
    }
    if nr + nu == 0 {
        return Ok(());
    }
    let mut labels = None;
    for q in p..b.end - 16 {
        if d.u16(q).ok() != Some(nr as u16) {
            continue;
        }
        let found = (|| -> Res<(Vec<String>, Vec<String>)> {
            let mut a = q + 2;
            let mut one = Vec::new();
            let mut two = Vec::new();
            for _ in 0..nr {
                let s = d.text(a, b.end - 16)?;
                a = s.end;
                one.push(s.value);
            }
            if d.u16(a)? != nu as u16 {
                return Err("Not labels".into());
            }
            a += 2;
            for _ in 0..nu {
                let s = d.text(a, b.end - 16)?;
                a = s.end;
                two.push(s.value);
            }
            Ok((one, two))
        })();
        if let Ok(v) = found {
            labels = Some(v);
        }
    }
    let (a, z) = labels.ok_or("Имена сочетаний не соответствуют матрице коэффициентов")?;
    for (names, table, kind) in [
        (a, rsn, CombinationKind::Rsn),
        (z, rsu, CombinationKind::Rsu),
    ] {
        for (j, name) in names.into_iter().enumerate() {
            out.combinations.push(Combination {
                name,
                kind,
                factors: out
                    .load_cases
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (c.id, table[i][j]))
                    .collect(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_inputs_are_errors() {
        for n in 0..128 {
            assert!(decode(&vec![0; n]).is_err());
        }
        let mut d = vec![0; 192];
        d[32..47].copy_from_slice(b"Prog-SAPFIR.EXE");
        d.extend_from_slice(b"TagSyncBegin");
        d.extend_from_slice(&6u32.to_le_bytes());
        assert!(decode(&d).is_err());
    }
    fn line_fixture(a: Point3, b: Point3) -> Vec<u8> {
        let mut v = vec![0; 128];
        v[0..4].copy_from_slice(&1u32.to_le_bytes());
        v[4..8].copy_from_slice(&7u32.to_le_bytes());
        v[8..12].copy_from_slice(&2u32.to_le_bytes());
        for (i, x) in [a.x, a.y, a.z, b.x, b.y, b.z].iter().enumerate() {
            v[30 + i * 8..38 + i * 8].copy_from_slice(&x.to_le_bytes());
        }
        v
    }
    #[test]
    fn straight_contour_requires_actual_closure_and_continuity() {
        let p = Point3 {
            x: 0.,
            y: 0.,
            z: 0.,
        };
        let q = Point3 {
            x: 2.,
            y: 0.,
            z: 0.,
        };
        let r = Point3 {
            x: 0.,
            y: 1.,
            z: 0.,
        };
        let mut v = vec![0; 70];
        v[0..4].copy_from_slice(&4u32.to_le_bytes());
        v[4..8].copy_from_slice(&2u32.to_le_bytes());
        v[66..70].copy_from_slice(&3u32.to_le_bytes());
        v.extend(line_fixture(p, q));
        v.extend(line_fixture(q, r));
        v.extend(line_fixture(r, p));
        v.extend([0, 0]);
        assert!(closed(&parse_poly(&Bytes(&v), 0, v.len()).unwrap()));
        let n = v.len();
        v[70 + 128 + 30..70 + 128 + 38].copy_from_slice(&99f64.to_le_bytes());
        assert!(parse_poly(&Bytes(&v), 0, n).is_err());
        assert!(parse_poly(&Bytes(&v[..n - 1]), 0, n - 1).is_err());
    }
    #[test]
    fn slab_selected_analytical_plane_uses_physical_base() {
        let vertices = [
            Point3 {
                x: 0.,
                y: 0.,
                z: 0.,
            },
            Point3 {
                x: 2.,
                y: 0.,
                z: 0.,
            },
            Point3 {
                x: 0.,
                y: 1.,
                z: 0.,
            },
        ];
        // Binary fixture: physical top=0, thickness=.2, current-level reference.
        // An unrelated analytical floor offset must never move the shell plane.
        let floor = Storey {
            id: 1,
            name: "fixture".into(),
            base_elevation_m: 0.,
            elevation_m: 123.,
            height_m: 3.,
            source_object_count: 1,
        };
        for (mode, expected) in [(0u32, -0.1), (1, 0.), (2, -0.2), (3, 0.)] {
            let mut data = vec![0u8; 48 + 70];
            data[28..32].copy_from_slice(&(1 | (mode << 14)).to_le_bytes());
            data[40..48].copy_from_slice(&0.2f64.to_le_bytes());
            data[48..52].copy_from_slice(&4u32.to_le_bytes());
            data[52..56].copy_from_slice(&2u32.to_le_bytes());
            data[86..90].copy_from_slice(&0x201u32.to_le_bytes());
            data[114..118].copy_from_slice(&3u32.to_le_bytes());
            for i in 0..3 {
                data.extend(line_fixture(vertices[i], vertices[(i + 1) % 3]));
            }
            data.extend([0u8; 18]);
            let block = Block {
                start: 0,
                end: data.len(),
                kind: 6,
                tm: 11,
                parent: None,
                children: Vec::new(),
            };
            let result = decode_geometry(&Bytes(&data), &block, &[], &floor, None);
            if mode == 3 {
                assert!(result.unwrap_err().contains("M_ANLEVEL=3"));
            } else {
                let Geometry::Slab {
                    outer, thickness_m, ..
                } = result.unwrap()
                else {
                    panic!("Analytical slab fixture")
                };
                assert_eq!(thickness_m, 0.2);
                assert_eq!(outer.len(), 3);
                assert!(outer.iter().all(|v| (v.z - expected).abs() < 1e-12));
            }
        }
    }
    #[test]
    fn cstring_bounds_and_utf16() {
        let v = [255, 254, 255, 2, 0x10, 4, 0x11, 4];
        assert_eq!(Bytes(&v).text(0, v.len()).unwrap().value, "АБ");
        assert!(Bytes(&v).text(0, 7).is_err());
    }
    #[test]
    fn structurally_valid_empty_spf_is_not_success() {
        let mut v = vec![0; 192];
        v[32..47].copy_from_slice(b"Prog-SAPFIR.EXE");
        v[52..62].copy_from_slice(b"11.1.3.103");
        v.extend_from_slice(b"TagSyncBegin");
        v.extend_from_slice(&14u32.to_le_bytes());
        for x in [7u32, 0, 0] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        v.extend_from_slice(b"TagSyncEnd  ");
        v.extend_from_slice(&14u32.to_le_bytes());
        let e = decode(&v).unwrap_err();
        assert!(e.contains("ни одного геометрического"), "{e}");
    }
    #[test]
    #[ignore = "requires MINI_FEM_SPF_FIXTURE"]
    fn opt_in_real_spf_regression() {
        let path = std::env::var("MINI_FEM_SPF_FIXTURE").expect("set MINI_FEM_SPF_FIXTURE");
        let d = std::fs::read(path).unwrap();
        let p = decode(&d).unwrap();
        assert!(!p.elements.is_empty());
        assert_eq!(
            p.counts.recognized_elements,
            p.counts.decoded_elements + p.counts.skipped_elements
        );
        if p.counts.recognized_elements == 7305 {
            assert_eq!(p.storeys.len(), 65);
            assert_eq!(p.counts.recognized_loads, 9278);
            assert_eq!(p.load_cases.len(), 34);
            assert_eq!(p.combinations.len(), 15);
            assert_eq!(p.counts.decoded_elements, 7284);
            assert_eq!(p.counts.decoded_openings, 4881);
            assert_eq!(p.counts.skipped_openings, 1);
            let wall = p.elements.iter().find(|e| e.id == 1672253).unwrap();
            let Geometry::Wall { openings, .. } = &wall.geometry else {
                panic!("TM32 parent")
            };
            assert_eq!(openings.len(), 3);
            assert!(openings.iter().flat_map(|v| v.iter()).any(|&v| near(
                v,
                Point3 {
                    x: 13.9900000000015,
                    y: 20.2099999999932,
                    z: -9.84
                }
            )));
            let column = p.elements.iter().find(|e| e.id == 1672220).unwrap();
            let Geometry::Column {
                axis,
                section: Some(section),
            } = &column.geometry
            else {
                panic!("VGK rectangle column not decoded")
            };
            assert!(near(
                axis[0],
                Point3 {
                    x: 3.615,
                    y: 35.7450000039153,
                    z: -9.84
                }
            ));
            assert!(near(
                axis[1],
                Point3 {
                    x: 3.615,
                    y: 35.7450000039153,
                    z: -5.64
                }
            ));
            assert!((section.outer_m[0][0] + 0.5).abs() < 1e-9);
            assert!((section.outer_m[0][1] + 0.325).abs() < 1e-9);
            let slab = p.elements.iter().find(|e| e.id == 1672179).unwrap();
            let Geometry::Slab {
                outer,
                holes,
                thickness_m,
            } = &slab.geometry
            else {
                panic!("VGK foundation geometry")
            };
            assert_eq!(outer.len(), 4);
            assert_eq!(holes.len(), 2);
            assert!((*thickness_m - 2.).abs() < 1e-9);
            assert!((outer[0].z + 9.84).abs() < 1e-9);
            assert!(holes.iter().flatten().all(|v| (v.z + 9.84).abs() < 1e-9));
            // Independent, read-only native API observations from the already
            // open source document: GetAxisLine + model/parent hierarchy.
            // These are physical-base coordinates, not ExportXLS analytical Z.
            for (id, expected_z) in [
                (1672216, -8.19), // raw axis 1.65 + physical base -9.84
                (2390967, 0.95),  // raw .75 + base .2, analytical offset .75 omitted
                (1660538, 105.075),
                (1587712, 7.725), // existing M_LEVEL=0 controls remain unchanged
                (1671791, 202.425),
            ] {
                let e = p.elements.iter().find(|e| e.id == id).unwrap();
                let Geometry::Beam { axis, .. } = &e.geometry else {
                    panic!("Native beam control")
                };
                assert!(axis.iter().all(|v| (v.z - expected_z).abs() < 1e-8));
            }
            let floor = p.storeys.iter().find(|s| s.id == 1671863).unwrap();
            assert!((floor.base_elevation_m - 0.2).abs() < 1e-9);
            assert!((floor.elevation_m - 0.95).abs() < 1e-9);
            for id in [1671927, 1671895] {
                let e = p.elements.iter().find(|e| e.id == id).unwrap();
                let (lo, hi) = match &e.geometry {
                    Geometry::Wall {
                        bottom_m, top_m, ..
                    } => (*bottom_m, *top_m),
                    Geometry::Column { axis, .. } => (axis[0].z, axis[1].z),
                    _ => panic!("Native shifted-storey vertical control"),
                };
                assert!((lo - 0.95).abs() < 1e-9);
                assert!((hi - 7.725).abs() < 1e-9);
            }
            let e = p.elements.iter().find(|e| e.id == 1671864).unwrap();
            let Geometry::Slab {
                outer, thickness_m, ..
            } = &e.geometry
            else {
                panic!("Native shifted-storey slab control")
            };
            // Native top analytical plane: local reference -1.29 + physical base .2.
            assert!((*thickness_m - 0.35).abs() < 1e-9);
            assert!(outer.iter().all(|v| (v.z + 1.09).abs() < 1e-9));
        } else if p.counts.recognized_elements == 5 {
            assert_eq!(
                p.storeys
                    .iter()
                    .find(|s| s.id == 4)
                    .unwrap()
                    .source_object_count,
                0
            );
            assert_eq!(
                p.storeys
                    .iter()
                    .find(|s| s.id == 7)
                    .unwrap()
                    .source_object_count,
                3
            );
            assert_eq!(
                p.storeys
                    .iter()
                    .find(|s| s.id == 8)
                    .unwrap()
                    .source_object_count,
                20
            );
            assert_eq!(p.counts.decoded_elements, 5);
            assert_eq!(p.counts.decoded_openings, 2);
            assert_eq!(p.counts.skipped_openings, 0);
            let slab = p.elements.iter().find(|e| e.id == 10).unwrap();
            let Geometry::Slab {
                outer,
                holes,
                thickness_m,
            } = &slab.geometry
            else {
                panic!("Control slab")
            };
            assert_eq!(holes.len(), 1);
            assert!((*thickness_m - 0.2).abs() < 1e-9);
            assert!(outer.iter().all(|v| (v.z - 3.).abs() < 1e-9));
            assert!(near(
                holes[0][0],
                Point3 {
                    x: 2.,
                    y: 1.,
                    z: 3.
                }
            ));
            let wall = p.elements.iter().find(|e| e.id == 11).unwrap();
            let Geometry::Wall {
                openings,
                bottom_m,
                top_m,
                ..
            } = &wall.geometry
            else {
                panic!("Control wall")
            };
            assert_eq!((*bottom_m, *top_m), (0., 3.));
            assert_eq!(openings.len(), 1);
            assert!(near(
                openings[0][0],
                Point3 {
                    x: 2.,
                    y: 0.,
                    z: 1.
                }
            ));
            assert!(near(
                openings[0][2],
                Point3 {
                    x: 3.,
                    y: 0.,
                    z: 2.
                }
            ));
            let beam = p.elements.iter().find(|e| e.id == 13).unwrap();
            let Geometry::Beam {
                axis,
                section: Some(section),
            } = &beam.geometry
            else {
                panic!("Control beam/section")
            };
            assert!(near(
                axis[0],
                Point3 {
                    x: 0.,
                    y: 4.,
                    z: 3.
                }
            ));
            assert!(near(
                axis[1],
                Point3 {
                    x: 6.,
                    y: 4.,
                    z: 3.
                }
            ));
            assert!((section.outer_m[0][0] + 0.25).abs() < 1e-9);
            assert!((section.outer_m[0][1] + 0.15).abs() < 1e-9);
        }
    }
}
