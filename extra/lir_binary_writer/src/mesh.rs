use super::rsn::{Rsn, RsnTables, SP20_NORM_CODE};
use encoding_rs::WINDOWS_1251;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    str::FromStr,
};

const EMPTY: &[u8] = include_bytes!("../fixtures/emptyclean-2021.lir.gz");
const SINGLE: &[u8] = include_bytes!("../fixtures/single-2021.lir.gz");
const MIXED: &[u8] = include_bytes!("../fixtures/geofixture-2021.lir.gz");
// Native 2021 calibration model contains five nodes and six elements.
// Only its service blocks and one unpopulated record of each element type are reused.
const HEADER_END: usize = 89;
const GEOMETRY_END: usize = 457;
const NODE_START: usize = 523;
const NODE_END: usize = 763;
const ELEMENT_START: usize = 3043;
const MATERIAL_START: usize = 3659;
const NODE_SIZE: usize = 48;

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct PhysicalData {
    node_loads: BTreeMap<usize, Vec<Load>>,
    element_loads: BTreeMap<usize, Vec<Load>>,
    restraints: BTreeMap<usize, u16>,
    rigid_ids: BTreeMap<usize, u32>,
    masters: Vec<u32>,
    angles: BTreeMap<usize, f32>,
    foundations: BTreeMap<usize, [f32; 2]>,
    plate_offsets: BTreeMap<usize, f32>,
    bar_offsets: BTreeMap<usize, [f32; 6]>,
}

struct Load {
    axis: u16,
    case: u16,
    value: f32,
}

struct Element {
    kind: u16,
    material: u16,
    nodes: Vec<u32>,
}

struct Sections {
    records: Vec<u8>,
    count: u16,
    rectangles: Vec<RectangleSection>,
    plates: Vec<u32>,
}

struct RectangleSection {
    index: u32,
    poisson: f32,
    stiffness: [f32; 6],
}

pub struct SectionStyle {
    pub color: [u8; 3],
    pub name: String,
}
impl SectionStyle {
    pub const DEFAULT_PLATE_COLOR: [u8; 3] = [0xd4, 0x17, 0x27];
    pub const DEFAULT_BAR_COLOR: [u8; 3] = [0x82, 0x2d, 0x3d];
}

fn rectangle_stiffness(elasticity: f32, poisson: f32, width_cm: f32, height_cm: f32) -> [f32; 6] {
    let (width, height) = (f64::from(width_cm) / 100., f64::from(height_cm) / 100.);
    let e = f64::from(elasticity);
    let g = e / (2. * (1. + f64::from(poisson)));
    let area = width * height;
    let big = width.max(height);
    let small = width.min(height);
    let pi = std::f64::consts::PI;
    // Saint-Venant torsion for a rectangular section, as in the FEM kernel.
    let series: f64 = (0..64)
        .map(|i| {
            let n = (2 * i + 1) as f64;
            (n * pi * big / (2. * small)).tanh() / n.powi(5)
        })
        .sum();
    let torsion = big * small.powi(3) / 3. * (1. - 192. * small * series / (pi.powi(5) * big));
    let shear = g * area * 5. / 6.;
    [
        e * area,
        e * width * height.powi(3) / 12.,
        e * height * width.powi(3) / 12.,
        g * torsion,
        shear,
        shear,
    ]
    .map(|v| v as f32)
}

/// LIRA's internal title is limited to 30 characters and excludes punctuation
/// used by its document-name parser. Also use this stem in the save dialog.
pub fn document_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || ",.<>()#?*|\\/:\"".contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(30)
        .collect();
    if clean.trim().is_empty() || WINDOWS_1251.encode(&clean).2 {
        "Rconcrete FEM".into()
    } else {
        clean.trim().into()
    }
}

fn unpack(data: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(data)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

pub(super) fn append_string(bytes: &mut Vec<u8>, value: &str) -> Result<()> {
    let (value, _, invalid) = WINDOWS_1251.encode(value);
    if invalid || value.len() >= 255 {
        return Err("Строка ЛИРА должна содержать до 254 символов Windows-1251".into());
    }
    bytes.push(value.len() as u8);
    bytes.extend(value.as_ref());
    Ok(())
}

fn put(bytes: &mut [u8], offset: usize, value: impl AsRef<[u8]>) {
    let value = value.as_ref();
    bytes[offset..offset + value.len()].copy_from_slice(value);
}

fn get_u32(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

fn number<T: FromStr>(value: Option<&str>) -> Result<T> {
    value
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Некорректное число в расчётной схеме ЛИРА".into())
}

fn float(value: Option<&str>) -> Result<f32> {
    let value = number::<f32>(value)?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err("Значение вне диапазона формата ЛИРА".into())
    }
}

fn rows<'a>(doc: &'a str) -> impl Iterator<Item = impl Iterator<Item = &'a str>> {
    doc.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.trim().trim_end_matches('/').split_whitespace())
}

fn index(value: Option<&str>, count: usize) -> Result<usize> {
    let value = number::<usize>(value)?;
    if value == 0 || value > count {
        return Err(format!("Не существует объекта ЛИРА №{value}"));
    }
    Ok(value - 1)
}

fn counted(count: usize) -> Result<u16> {
    count
        .try_into()
        .map_err(|_| "Слишком много записей для одного объекта ЛИРА".into())
}

fn append_section_style(
    records: &mut Vec<u8>,
    style: Option<&SectionStyle>,
    default_name: &str,
    default_color: [u8; 3],
) -> Result<()> {
    let name: String = style
        .map_or(default_name, |style| style.name.as_str())
        .chars()
        .take(160)
        .map(|c| {
            if c.is_control() {
                ' '
            } else if WINDOWS_1251.encode(c.encode_utf8(&mut [0; 4])).2 {
                '?'
            } else {
                c
            }
        })
        .collect();
    append_string(records, &name)?;
    records.extend(style.map_or(default_color, |style| style.color));
    records.push(0);
    Ok(())
}

fn decode_sections(doc: &str, styles: &[Option<SectionStyle>]) -> Result<Sections> {
    let mut sections = Vec::new();
    let mut count = 0;
    let mut rectangles = Vec::new();
    let mut plates = Vec::new();
    let mut lines = rows(doc);
    while let Some(mut line) = lines.next() {
        count += 1;
        let id = number::<u16>(line.next())?;
        if id as usize != count {
            return Err("Нарушена нумерация жёсткостей ЛИРА".into());
        }
        let style = styles.get(count - 1).and_then(Option::as_ref);
        let tag = line.next();
        let (kind, layout, values, suffix) = match tag {
            Some("GEI") => {
                let elasticity = float(line.next())?;
                let poisson = float(line.next())?;
                let height_m = float(line.next())?;
                let _ = line
                    .next()
                    .filter(|v| *v == "RO")
                    .ok_or("Нет плотности пластины")?;
                let density = float(line.next())?;
                plates.push(u32::from(id - 1));
                (
                    36u16,
                    1u32,
                    vec![density, elasticity, poisson, height_m * 100., 0., 0.],
                    SectionStyle::DEFAULT_PLATE_COLOR,
                )
            }
            Some("S0") => {
                let elasticity = float(line.next())?;
                let width = float(line.next())?;
                let height = float(line.next())?;
                let mut density_line = lines.next().ok_or("Нет плотности стержня")?;
                let mut poisson_line = lines.next().ok_or("Нет коэффициента Пуассона стержня")?;
                if density_line.next() != Some("0")
                    || density_line.next() != Some("RO")
                    || poisson_line.next() != Some("0")
                    || poisson_line.next() != Some("Mu")
                {
                    return Err("Некорректные характеристики стержня".into());
                }
                let linear_weight = float(density_line.next())?;
                let poisson = float(poisson_line.next())?;
                if !(-1. ..0.5).contains(&poisson) {
                    return Err("Некорректный коэффициент Пуассона стержня ЛИРА".into());
                }
                let stiffness = rectangle_stiffness(elasticity, poisson, width, height);
                let density = linear_weight * 1e4 / (width * height);
                if width <= 0.
                    || height <= 0.
                    || line.next().is_some()
                    || !density.is_finite()
                    || stiffness.iter().any(|v| !v.is_finite() || *v <= 0.)
                {
                    return Err("Некорректные жёсткости прямоугольного сечения ЛИРА".into());
                }
                // A standard rectangle stores its dimensions in centimetres
                // and its volumetric weight in tf/m³.
                let mut record = [0u8; 40];
                put(&mut record, 2, id.to_le_bytes());
                for (offset, value) in [8, 12, 16, 20]
                    .into_iter()
                    .zip([density, elasticity, width, height])
                {
                    put(&mut record, offset, value.to_le_bytes());
                }
                put(&mut record, 32, u16::MAX.to_le_bytes());
                record[34] = 1; // GF, includes transverse shear.
                sections.extend(record);
                append_section_style(
                    &mut sections,
                    style,
                    &format!("{} x {} мм", 10. * width, 10. * height),
                    SectionStyle::DEFAULT_BAR_COLOR,
                )?;
                sections.extend([0; 18]);
                rectangles.push(RectangleSection {
                    index: u32::from(id - 1),
                    poisson,
                    stiffness,
                });
                continue;
            }
            _ => {
                // The first float in a native DD56 section is a service value.
                let mut values = vec![0., float(tag)?];
                for _ in 0..5 {
                    values.push(float(line.next())?);
                }
                (55, 0, values, [0xc0, 0xc0, 0xc0])
            }
        };
        if line.next().is_some() || values.iter().any(|value| !value.is_finite()) {
            return Err("Некорректная запись жёсткости ЛИРА".into());
        }
        sections.extend(kind.to_le_bytes());
        sections.extend(id.to_le_bytes());
        sections.extend(layout.to_le_bytes());
        for value in values {
            sections.extend(value.to_le_bytes());
        }
        if kind == 36 {
            sections.extend([255, 255]);
        }
        append_section_style(&mut sections, style, "", suffix)?;
        if kind == 36 {
            sections.resize(sections.len() + 24, 0);
        }
    }
    let mut record = Vec::with_capacity(sections.len() + 4);
    record.extend(2u16.to_le_bytes());
    let count = counted(count)?;
    record.extend(count.to_le_bytes());
    record.extend(sections);
    Ok(Sections {
        records: record,
        count,
        rectangles,
        plates,
    })
}

fn decode_physical<'a>(
    document: &impl Fn(u8) -> &'a str,
    n_nodes: usize,
    n_elements: usize,
    n_cases: usize,
) -> Result<PhysicalData> {
    let mut data = PhysicalData::default();
    for mut row in rows(document(5)) {
        let node = index(row.next(), n_nodes)?;
        let mask = data.restraints.entry(node).or_default();
        for axis in row {
            *mask |= 1 << index(Some(axis), 7)?;
        }
    }
    for mut row in rows(document(25)) {
        let master = index(row.next(), n_nodes)?;
        data.masters.push(master as u32 + 1);
        let id = data.masters.len() as u32;
        for node in std::iter::once(Ok(master)).chain(row.map(|node| index(Some(node), n_nodes))) {
            if data.rigid_ids.insert(node?, id).is_some() {
                return Err("Узел входит в несколько групп АЖТ ЛИРА".into());
            }
        }
    }
    for doc in [9, 17] {
        for mut row in rows(document(doc)) {
            let element = index(row.next(), n_elements)?;
            data.angles.insert(element, float(row.next())?);
        }
    }
    for mut row in rows(document(19)) {
        let element = index(row.next(), n_elements)?;
        let values = [float(row.next())?, float(row.next())?];
        if row.any(|v| v.parse::<f32>() != Ok(0.)) {
            return Err(
                "В бинарном экспорте ЛИРА поддерживаются коэффициенты постели C1 и C2".into(),
            );
        }
        data.foundations.insert(element, values);
    }
    for mut row in rows(document(14)) {
        let element = index(row.next(), n_elements)?;
        match number::<u8>(row.next())? {
            0 => {
                data.plate_offsets.insert(element, float(row.next())?);
            }
            3 => {
                let mut offsets = [0.; 6];
                for offset in &mut offsets {
                    *offset = float(row.next())?;
                }
                data.bar_offsets.insert(element, offsets);
            }
            _ => return Err("Не поддерживается система координат жёсткой вставки ЛИРА".into()),
        }
        if row.next().is_some() {
            return Err("Некорректные параметры жёсткой вставки ЛИРА".into());
        }
    }
    let mut values = Vec::new();
    for mut row in rows(document(7)) {
        if number::<usize>(row.next())? != values.len() + 1 {
            return Err("Нарушена нумерация значений нагрузок ЛИРА".into());
        }
        values.push(float(row.next())?);
        if row.any(|v| v.parse::<f32>() != Ok(0.)) {
            return Err("Нагрузка ЛИРА имеет дополнительные параметры".into());
        }
    }
    for mut row in rows(document(6)) {
        let object = row.next();
        let kind = number::<u16>(row.next())?;
        let axis = number::<u16>(row.next())?;
        let value = values[index(row.next(), values.len())?];
        let case = (index(row.next(), n_cases)? + 1) as u16;
        let (map, object) = match kind {
            0 if (1..=6).contains(&axis) => (&mut data.node_loads, index(object, n_nodes)?),
            16 if (1..=3).contains(&axis) => (&mut data.element_loads, index(object, n_elements)?),
            _ => {
                return Err(format!(
                    "Не поддерживается тип нагрузки ЛИРА {kind}, направление {axis}"
                ))
            }
        };
        map.entry(object)
            .or_default()
            .push(Load { axis, case, value });
    }
    Ok(data)
}

fn bar_local_offsets(
    a: [f64; 3],
    b: [f64; 3],
    angle_deg: f32,
    global: [f32; 6],
) -> Result<[f32; 6]> {
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    let dx = std::array::from_fn(|i| b[i] - a[i]);
    let length = dot(dx, dx).sqrt();
    if !length.is_finite() || length <= 1e-12 {
        return Err("Нельзя определить оси жёсткой вставки стержня ЛИРА".into());
    }
    let x = dx.map(|v| v / length);
    let horizontal = x[0].hypot(x[1]);
    let base_y = if horizontal < 1e-10 {
        [0., -1., 0.]
    } else {
        [-x[1] / horizontal, x[0] / horizontal, 0.]
    };
    let base_z = [
        x[1] * base_y[2] - x[2] * base_y[1],
        x[2] * base_y[0] - x[0] * base_y[2],
        x[0] * base_y[1] - x[1] * base_y[0],
    ];
    let (sin, cos) = f64::from(angle_deg).to_radians().sin_cos();
    let basis = [
        x,
        std::array::from_fn(|i| cos * base_y[i] + sin * base_z[i]),
        std::array::from_fn(|i| -sin * base_y[i] + cos * base_z[i]),
    ];
    Ok(std::array::from_fn(|i| {
        let end = i % 2;
        let offset = [global[end], global[end + 2], global[end + 4]].map(f64::from);
        dot(basis[i / 2], offset) as f32
    }))
}

fn write_secondary(
    bytes: &mut Vec<u8>,
    title: &str,
    elements: &[Element],
    cases: &[&str],
    sections: &Sections,
    element_load_count: usize,
    rsn: Option<RsnTables>,
    blocks: &[u32],
) -> Result<()> {
    let element_count = elements.len();
    let single = element_count == 1;
    let shell_count = elements
        .iter()
        .filter(|element| matches!(element.kind, 42 | 44))
        .count();
    let master = unpack(if single { SINGLE } else { EMPTY })?;
    let offset = get_u32(&master, 1 + master[0] as usize);
    let mut data = master[offset + 5 + master[offset + 4] as usize..].to_vec();
    let case_offset = 50 + usize::from(single);
    let case_end = case_offset + 20 + data[case_offset + 19] as usize;
    let mut new_cases = Vec::new();
    new_cases.extend(counted(cases.len())?.to_le_bytes());
    new_cases.extend([0; 9]);
    new_cases.extend([5, 0, 3, 0]);
    for _ in cases {
        new_cases.extend([0, 0, 1, 0]);
    }
    for case in cases {
        append_string(&mut new_cases, case)?;
    }
    // Tables are in the order used by the 2021 seeds. Expand them back to
    // front so every offset continues to refer to the original seed.
    // The single-element seed already includes element-indexed defaults.
    // Its tables from the standard-section stiffness table onward are 33 bytes later.
    let late = |position: usize| position + if single { 33 } else { 0 };
    // The load editor has its own standard selector after the normative-data marker.
    // 7 is «СП 20.13330.2011/2016» in the LIRA 2021 editor.
    put(&mut data, late(8594), SP20_NORM_CODE.to_le_bytes());
    if let Some(tables) = &rsn {
        // The extension records are present only when a combination table exists.
        // A missing payload makes the reader consume the next record's marker as data.
        let position = late(8712);
        data.splice(
            position..position,
            std::iter::repeat_n(0, 4 * tables.column_count),
        );
    }
    let extra_cases = cases.len() - 1;
    if extra_cases > 0 {
        let position = late(8596);
        data.splice(
            position..position + 2,
            std::iter::repeat_n(0, 2 * cases.len()),
        );
    }
    if let Some(tables) = &rsn {
        data.splice(late(8553)..late(8553), RsnTables::norm_factors());
        let defaults = std::iter::repeat_n(0, 2 * cases.len() + 8 * tables.column_count)
            .chain([1u32, 0, 1, 1].into_iter().flat_map(u32::to_le_bytes));
        data.splice(late(8454)..late(8454), defaults);
        data.splice(
            late(8328)..late(8332),
            [1u32, 1].into_iter().flat_map(u32::to_le_bytes),
        );
        let case_types = 1u32
            .to_le_bytes()
            .into_iter()
            .chain(std::iter::repeat_n(0, 4 * cases.len()));
        data.splice(late(8211)..late(8215), case_types);
    }
    let mut elastic = sections.plates.clone();
    elastic.extend(sections.rectangles.iter().map(|section| section.index));
    elastic.sort_unstable();
    // Case-indexed selectors, followed by the optional nonlinear section defaults.
    if extra_cases > 0 {
        let position = late(8084);
        data.splice(
            position..position + 2,
            std::iter::repeat_n(0, 2 * cases.len()),
        );
    }
    let mut strip_counts = Vec::new();
    strip_counts.extend((sections.plates.len() as u32).to_le_bytes());
    for index in &sections.plates {
        strip_counts.extend(index.to_le_bytes());
        strip_counts.extend(10u32.to_le_bytes());
    }
    let position = late(7988);
    data.splice(position..position + 4, strip_counts);
    let mut iteration = Vec::new();
    iteration.extend((elastic.len() as u32).to_le_bytes());
    for index in &elastic {
        iteration.extend(index.to_le_bytes());
        iteration.extend([0; 2]);
    }
    let position = late(7885);
    data.splice(position..position + 4, iteration);
    for position in [7666, 6964] {
        let position = late(position);
        data.splice(position..position, std::iter::repeat_n(0, 4 * extra_cases));
    }
    if rsn.is_some() {
        let position = late(6792);
        data.splice(
            position..position,
            [1.0f32; 3].into_iter().flat_map(f32::to_le_bytes),
        );
    }
    // The standard shape in the primary section table has no field for ν.
    // LIRA 2021 reads it from this map before opening the section editor.
    let mut poisson = Vec::new();
    poisson.extend((sections.rectangles.len() as u32).to_le_bytes());
    for section in &sections.rectangles {
        poisson.extend(section.index.to_le_bytes());
        poisson.extend(section.poisson.to_le_bytes());
    }
    let position = late(6746);
    data.splice(position..position + 4, poisson);
    let position = late(6580);
    data.splice(
        position..position,
        std::iter::repeat_n(0, 4 * element_load_count),
    );
    let mut stiffness = Vec::new();
    stiffness.extend((elastic.len() as u32).to_le_bytes());
    for index in &elastic {
        stiffness.extend(index.to_le_bytes());
        if let Ok(i) = sections
            .rectangles
            .binary_search_by_key(index, |section| section.index)
        {
            for value in sections.rectangles[i].stiffness {
                stiffness.extend(value.to_le_bytes());
            }
            // Keep LIRA's automatic section stiffness calculation enabled.
            stiffness.extend([0; 3]);
        } else {
            for _ in 0..4 {
                stiffness.extend(1f32.to_le_bytes());
            }
            stiffness.extend([0; 2]);
        }
    }
    let position = late(6060);
    data.splice(position..position + 4, stiffness);
    if !single {
        for offset in [5765, 5595] {
            data.splice(offset..offset, std::iter::repeat_n(0, 4 * element_count));
        }
        let mut weights = Vec::with_capacity(4 + 8 * element_count);
        weights.extend((element_count as u32).to_le_bytes());
        for _ in 0..element_count {
            weights.extend(1f32.to_le_bytes());
            weights.extend([0; 4]);
        }
        data.splice(5481..5485, weights);
    }
    let mut tza = Vec::new();
    tza.extend((elastic.len() as u32).to_le_bytes());
    for index in &elastic {
        tza.extend(index.to_le_bytes());
        tza.extend([0; 4]);
    }
    let position = if single { 5335 } else { 5318 };
    data.splice(position..position + 4, tza);
    if rsn.is_some() {
        let position = if single { 5299 } else { 5282 };
        // The table descriptor has four reserved words per table, not per column.
        data.splice(position..position, [0; 16]);
    }
    if !single {
        data.splice(5143..5143, std::iter::repeat_n(0, 4 * element_count));
        let mut flags = vec![0; 8 * element_count];
        put(&mut flags, 11, (element_count as u32).to_le_bytes());
        data.splice(4289..4289, flags);
    }
    // The current RSN table set follows its empty RSU count in both seeds.
    if let Some(tables) = &rsn {
        let position = if single { 3637 } else { 3632 };
        data.splice(position..position, tables.current.iter().copied());
    }
    let position = if single { 2562 } else { 2557 };
    let load_parameters = (0..2 * extra_cases).flat_map(|_| (-1f32).to_le_bytes());
    data.splice(position..position, load_parameters);
    if !single {
        // The reinforcement parameters contain two flags per shell.
        data.splice(2339..2339, std::iter::repeat_n(0, 2 * shell_count));
    }
    // After the 4r1 marker the native table stores definitions, then a u32
    // block number for each element in document 1 order (zero = ungrouped).
    let position = 1436 + usize::from(single);
    let seed_size = 4 + if single { 4 } else { 0 };
    data.splice(
        position..position + seed_size,
        encode_blocks(blocks, element_count)?,
    );
    // LIRA 2021 also writes the old single-table record on save.
    if let Some(tables) = rsn {
        let position = 230 + usize::from(single);
        data.splice(position..position + 4, tables.legacy);
    }
    data.splice(case_offset..case_end, new_cases);
    if !single {
        put(&mut data, 46, (element_count as u32).to_le_bytes());
        data.splice(50..50, std::iter::repeat_n(0, element_count));
    }
    bytes.extend(&master[offset..offset + 4]);
    append_string(bytes, title)?;
    bytes.extend(data);
    Ok(())
}

fn encode_blocks(blocks: &[u32], element_count: usize) -> Result<Vec<u8>> {
    let ids: BTreeSet<_> = blocks.iter().copied().filter(|&id| id != 0).collect();
    let mut bytes = Vec::new();
    bytes.extend((ids.len() as u32).to_le_bytes());
    let colors = [
        [33, 250, 163, 0],
        [100, 169, 243, 0],
        [239, 161, 94, 0],
        [191, 136, 235, 0],
    ];
    for (i, id) in ids.into_iter().enumerate() {
        bytes.extend(id.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend([0; 3]);
        append_string(&mut bytes, "Блок")?;
        bytes.push(0);
        bytes.extend(colors[i % colors.len()]);
    }
    for i in 0..element_count {
        bytes.extend(blocks.get(i).copied().unwrap_or(0).to_le_bytes());
    }
    Ok(bytes)
}
/// Encode the same discretized input used by the standard LIRA TXT export.
/// This entry point is shared by the desktop and WASM apps.
pub fn write_mesh_with_progress(
    source: &str,
    title: &str,
    check_cancel: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    write_mesh_with_section_styles(source, title, &[], check_cancel)
}

/// Styles follow the section numbering used in the input document.
pub fn write_mesh_with_section_styles(
    source: &str,
    title: &str,
    styles: &[Option<SectionStyle>],
    check_cancel: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    write_mesh_with_combinations(source, title, styles, &Rsn::default(), check_cancel)
}

/// Write user-defined RSN columns in the same load case order as document 0.
pub fn write_mesh_with_combinations(
    source: &str,
    title: &str,
    styles: &[Option<SectionStyle>],
    rsn: &Rsn,
    check_cancel: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    write_mesh_with_blocks(source, title, styles, rsn, &[], check_cancel)
}

/// Constructive block IDs in document 1 order. Generated trailing springs can be omitted.
pub fn write_mesh_with_blocks(
    source: &str,
    title: &str,
    styles: &[Option<SectionStyle>],
    rsn: &Rsn,
    blocks: &[u32],
    mut check_cancel: impl FnMut() -> Result<()>,
) -> Result<Vec<u8>> {
    let mut docs = BTreeMap::new();
    let mut preamble = "";
    for part in source.split("\n(") {
        if part.starts_with("(0/") {
            preamble = part;
            continue;
        }
        let (number, content) = part.split_once("/\n").ok_or("Некорректный раздел ЛИРА")?;
        let doc = number
            .parse::<u8>()
            .map_err(|_| "Некорректный номер раздела ЛИРА")?;
        if !matches!(doc, 1 | 2 | 3 | 4 | 5 | 6 | 7 | 9 | 14 | 17 | 19 | 25) {
            return Err(format!(
                "Раздел {doc} пока не поддерживается бинарным экспортом ЛИРА. Используйте TXT"
            ));
        }
        docs.insert(doc, content.trim().trim_end_matches(')').trim());
    }
    let document = |id| docs.get(&id).copied().unwrap_or_default();
    let cases = preamble
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(':'))
        .map(|(_, name)| name.trim().trim_end_matches(';').trim())
        .collect::<Vec<_>>();
    counted(cases.len())?;
    if cases.is_empty() {
        return Err("В схеме ЛИРА нет загружений".into());
    }
    let rsn = RsnTables::encode(&cases, rsn)?;
    let coords: Vec<[f64; 3]> = rows(document(4))
        .map(|mut row| {
            let xyz = [
                number(row.next())?,
                number(row.next())?,
                number(row.next())?,
            ];
            if row.next().is_some() || xyz.iter().any(|v: &f64| !v.is_finite()) {
                return Err("Некорректная координата узла ЛИРА".into());
            }
            Ok(xyz)
        })
        .collect::<Result<_>>()?;
    let materials = decode_sections(document(3), styles)?;
    let material_count = materials.count;
    let elements: Vec<Element> = rows(document(1))
        .map(|mut row| {
            let kind = number::<u16>(row.next())?;
            let material = number::<u16>(row.next())?;
            let nodes = row
                .map(|node| index(Some(node), coords.len()).map(|v| v as u32))
                .collect::<Result<Vec<_>>>()?;
            let expected = match kind {
                10 => 2,
                42 => 3,
                44 => 4,
                56 | 57 => 1,
                _ => 0,
            };
            if expected == 0 || expected != nodes.len() || material > material_count {
                return Err(format!(
                    "Некорректная связность или жёсткость КЭ типа {kind}"
                ));
            }
            Ok(Element {
                kind,
                material,
                nodes,
            })
        })
        .collect::<Result<_>>()?;
    if coords.is_empty() || elements.is_empty() {
        return Err("В схеме ЛИРА нет узлов или конечных элементов".into());
    }
    if !blocks.is_empty()
        && (blocks.len() > elements.len()
            || elements[blocks.len()..]
                .iter()
                .any(|e| !matches!(e.kind, 56 | 57)))
    {
        return Err("Число назначений конструктивных блоков не совпадает с числом КЭ ЛИРА".into());
    }
    check_cancel()?;
    let physical = decode_physical(&document, coords.len(), elements.len(), cases.len())?;
    let mut releases = BTreeMap::<usize, [u16; 2]>::new();
    for mut row in rows(document(2)) {
        let member = index(row.next(), elements.len())?;
        let end = index(row.next(), 2)?;
        let axis = index(row.next(), 6)?;
        let stiffness: f64 = number(row.next())?;
        if row.next().is_some() || elements[member].kind != 10 || stiffness != 0. {
            return Err("Поддерживаются только идеальные концевые шарниры стержней".into());
        }
        releases.entry(member).or_default()[end] |= 1 << axis;
    }
    let title = document_name(title);
    let seed = unpack(MIXED)?;
    let mut bytes = seed[..HEADER_END].to_vec();
    for xyz in &coords {
        for v in xyz {
            bytes.extend(v.to_le_bytes());
        }
        bytes.extend(1u32.to_le_bytes());
    }
    for element in &elements {
        for index in 0..8 {
            bytes.extend(element.nodes.get(index).unwrap_or(&0).to_le_bytes());
        }
        let profile = match element.kind {
            10 => 0u16,
            42 => 1,
            44 => 2,
            _ => 3,
        };
        bytes.extend(profile.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
    }
    bytes.extend(&seed[GEOMETRY_END..GEOMETRY_END + 2]);
    append_string(&mut bytes, &title)?;
    let prefix = &seed[GEOMETRY_END + 13..NODE_START];
    bytes.extend(&prefix[..29]);
    bytes.extend((coords.len() as u32).to_le_bytes());
    bytes.extend((elements.len() as u32).to_le_bytes());
    bytes.push(prefix[37]);
    bytes.push(if blocks.iter().any(|&id| id != 0) {
        1
    } else {
        prefix[38]
    });
    bytes.extend((physical.masters.len() as u32).to_le_bytes());
    for (id, node) in physical.masters.iter().enumerate() {
        bytes.extend(node.to_le_bytes());
        bytes.extend((id as u32).to_le_bytes());
    }
    bytes.extend(&prefix[43..]);
    for (i, xyz) in coords.iter().enumerate() {
        if i % 4096 == 0 {
            check_cancel()?;
        }
        let mut record: [u8; NODE_SIZE] =
            seed[NODE_START..NODE_START + NODE_SIZE].try_into().unwrap();
        put(&mut record, 0, (i as u32).to_le_bytes());
        for (axis, value) in xyz.iter().enumerate() {
            put(&mut record, 8 + 8 * axis, value.to_le_bytes());
        }
        put(
            &mut record,
            36,
            physical.restraints.get(&i).unwrap_or(&0).to_le_bytes(),
        );
        let loads = physical
            .node_loads
            .get(&i)
            .map(Vec::as_slice)
            .unwrap_or_default();
        put(&mut record, 38, counted(loads.len())?.to_le_bytes());
        put(
            &mut record,
            44,
            physical.rigid_ids.get(&i).unwrap_or(&0).to_le_bytes(),
        );
        bytes.extend(&record[..40]);
        for load in loads {
            bytes.extend(load.axis.to_le_bytes());
            bytes.extend(load.case.to_le_bytes());
            bytes.extend(load.value.to_le_bytes());
            bytes.extend([0; 2]);
        }
        bytes.extend(&record[40..]);
    }
    bytes.extend(&seed[NODE_END..ELEMENT_START]);
    for (i, element) in elements.iter().enumerate() {
        if i % 4096 == 0 {
            check_cancel()?;
        }
        let range = match element.kind {
            10 => 3158..3273,
            42 => 3273..3362,
            44 => 3362..3455,
            56 => 3455..3512,
            57 => 3512..3569,
            _ => unreachable!(),
        };
        let mut record = [0; 115];
        let record = &mut record[..range.len()];
        record.copy_from_slice(&seed[range]);
        let nodes = record.len() - 4 * element.nodes.len();
        put(record, 2, (i as u32).to_le_bytes());
        for (j, node) in element.nodes.iter().enumerate() {
            put(record, nodes + 4 * j, node.to_le_bytes());
        }
        let angle = *physical.angles.get(&i).unwrap_or(&0.);
        if element.kind == 10 {
            put(record, nodes - 38, angle.to_le_bytes());
            if let Some(&offsets) = physical.bar_offsets.get(&i) {
                let local = bar_local_offsets(
                    coords[element.nodes[0] as usize],
                    coords[element.nodes[1] as usize],
                    angle,
                    offsets,
                )?;
                for (j, value) in local.iter().enumerate() {
                    put(record, 45 + 4 * j, value.to_le_bytes());
                }
            }
        } else if matches!(element.kind, 42 | 44) {
            put(record, 41, angle.to_le_bytes());
            if let Some([c1, c2]) = physical.foundations.get(&i) {
                put(record, 49, c1.to_le_bytes());
                put(record, 53, c2.to_le_bytes());
            }
            if let Some(offset) = physical.plate_offsets.get(&i) {
                put(record, 73, offset.to_le_bytes());
            }
        }
        let loads = physical
            .element_loads
            .get(&i)
            .map(Vec::as_slice)
            .unwrap_or_default();
        put(record, 23, counted(loads.len())?.to_le_bytes());
        bytes.extend(&record[..25]);
        for load in loads {
            // LIRA 2021 uses start and length fractions for a bar load.
            // The compact record has only one parameter after the pressure.
            let is_bar = element.kind == 10;
            let tag = if is_bar { 2u16 } else { 12u16 };
            bytes.extend(tag.to_le_bytes());
            bytes.extend((160 + load.axis).to_le_bytes());
            bytes.extend(load.case.to_le_bytes());
            bytes.extend([0; 2]);
            bytes.extend(load.value.to_le_bytes());
            if is_bar {
                bytes.extend(0f32.to_le_bytes());
            }
            bytes.extend(1f32.to_le_bytes());
        }
        if let Some(masks) = releases.get(&i) {
            // Each end with releases stores six f32 stiffnesses after the two masks.
            bytes.extend(&record[25..41]);
            for mask in masks {
                bytes.extend(mask.to_le_bytes());
            }
            for _ in masks.iter().filter(|&&mask| mask != 0) {
                bytes.extend([0; 24]);
            }
            bytes.extend(&record[45..]);
        } else {
            bytes.extend(&record[25..]);
        }
    }
    bytes.extend(&seed[3569..MATERIAL_START]);
    bytes.extend_from_slice(&materials.records);
    bytes.extend([0, 0, 255, 255]);
    for element in &elements {
        bytes.extend(element.material.wrapping_sub(1).to_le_bytes());
    }
    bytes.resize(bytes.len() + elements.len() * 2, 255);
    let secondary: u32 = bytes
        .len()
        .try_into()
        .map_err(|_| "Файл ЛИРА превышает 4 ГБ")?;
    let header = 1 + bytes[0] as usize;
    for (field, value) in [
        (0, secondary),
        (3, coords.len() as u32),
        (5, elements.len() as u32),
        (6, cases.len() as u32),
    ] {
        put(&mut bytes, header + 4 * field, value.to_le_bytes());
    }
    let element_load_count = physical.element_loads.values().map(Vec::len).sum();
    write_secondary(
        &mut bytes,
        &title,
        &elements,
        &cases,
        &materials,
        element_load_count,
        rsn,
        blocks,
    )?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ideal_hinges_roundtrip_on_either_or_both_ends() {
        let source = "(0/1; Hinges/2; 5/33;M 1 CM 100 T 1 C 1/39;\n1: P;\n/)\n(4/\n0 0 0/\n3 0 0/\n6 0 0/\n9 0 0/\n)\n(1/\n10 1 1 2/\n10 1 2 3/\n10 1 3 4/\n)\n(2/\n1 1 5 0/\n2 2 6 0/\n3 1 5 0/\n3 2 6 0/\n)\n(3/\n1 S0 900000 100 20/\n0 RO 0.55/\n0 Mu 0.2/\n)\n";
        let data = write_mesh_with_progress(source, "Hinges", || Ok(())).unwrap();
        let model = lir_asp_parser::read_model(&data).unwrap();
        assert_eq!(
            model.bar_end_releases,
            BTreeMap::from([(1, [16, 0]), (2, [0, 32]), (3, [16, 32])])
        );
    }

    #[test]
    fn spring_stiffness_starts_after_service_float() {
        let sections = decode_sections("1 11 12 13 14 15 16/", &[]).unwrap();
        assert_eq!(&sections.records[..4], &[2, 0, 1, 0]);
        assert_eq!(get_u32(&sections.records, 12), 0);
        for (i, expected) in [11., 12., 13., 14., 15., 16.].into_iter().enumerate() {
            let offset = 16 + i * 4;
            assert_eq!(
                f32::from_le_bytes(sections.records[offset..offset + 4].try_into().unwrap()),
                expected
            );
        }
    }

    #[test]
    fn native_title_removes_embedded_dots() {
        assert_eq!(document_name("Проект.схема (20)"), "Проект_схема _20_");
    }

    #[test]
    fn section_style_preserves_the_rgb_bytes_after_the_name() {
        let name = "Перекрытие";
        let style = SectionStyle {
            color: [12, 90, 165],
            name: name.into(),
        };
        let result = decode_sections("1 GEI 3e6 0.2 0.2 RO 2.5/", &[Some(style)]).unwrap();
        assert_eq!(result.records[38], name.chars().count() as u8);
        let color_offset = 39 + name.chars().count();
        assert_eq!(
            result.records[color_offset..color_offset + 4],
            [12, 90, 165, 0]
        );
    }

    #[test]
    fn rectangle_has_native_shape_and_editable_centimetre_dimensions() {
        let sections = decode_sections("1 S0 1.8e6 25 75/\n0 RO 0.46875/\n0 Mu 0.2/", &[]).unwrap();
        assert_eq!(&sections.records[4..6], &0u16.to_le_bytes());
        assert_eq!(sections.rectangles[0].poisson, 0.2);
        for (offset, expected) in [(8, 2.5), (12, 1.8e6), (16, 25.), (20, 75.)] {
            let start = 4 + offset;
            assert_eq!(
                f32::from_le_bytes(sections.records[start..start + 4].try_into().unwrap()),
                expected
            );
        }
    }

    #[test]
    fn rectangle_poisson_values_follow_section_ids_with_multiple_load_cases() {
        let sections = decode_sections(
            "1 S0 3e6 30 50/\n0 RO 0.375/\n0 Mu 0.19/\n\
             2 GEI 3e6 0.2 0.2 RO 2.5/\n\
             3 S0 3e6 40 50/\n0 RO 0.5/\n0 Mu 0.27/",
            &[],
        )
        .unwrap();
        let elements = [
            Element {
                kind: 10,
                material: 1,
                nodes: vec![0, 1],
            },
            Element {
                kind: 42,
                material: 2,
                nodes: vec![0, 1, 2],
            },
            Element {
                kind: 10,
                material: 3,
                nodes: vec![0, 2],
            },
        ];
        let mut bytes = Vec::new();
        write_secondary(
            &mut bytes,
            "Проверка",
            &elements,
            &["Постоянное загружение", "Ветер слева"],
            &sections,
            2,
            None,
            &[],
        )
        .unwrap();
        let label = WINDOWS_1251
            .encode("Коэф.надежн. по ответственности (РСН)")
            .0;
        let end = bytes
            .windows(label.len())
            .position(|w| w == label.as_ref())
            .unwrap();
        let start = end - 24;
        assert_eq!(get_u32(&bytes, start), 2);
        assert_eq!(get_u32(&bytes, start + 4), 0);
        assert_eq!(get_u32(&bytes, start + 8), 0.19f32.to_bits() as usize);
        assert_eq!(get_u32(&bytes, start + 12), 2);
        assert_eq!(get_u32(&bytes, start + 16), 0.27f32.to_bits() as usize);
    }

    #[test]
    fn constructive_blocks_and_sp20_match_both_native_record_layouts() {
        for blocks in [&[9][..], &[9, 9, 4][..]] {
            let mut source = String::from("(0/1; Blocks/2; 5/33;M 1 CM 100 T 1 C 1/39;\n1: Dead;\n2: Wind;\n/)\n(4/\n0 0 0/\n3 0 0/\n6 0 0/\n9 0 0/\n)\n(1/\n");
            for i in 1..=blocks.len() {
                source.push_str(&format!("10 1 {i} {}/\n", i + 1));
            }
            source.push_str(")\n(3/\n1 S0 900000 100 20/\n0 RO 0.55/\n0 Mu 0.2/\n)\n");
            let bytes =
                write_mesh_with_blocks(&source, "Blocks", &[], &Rsn::default(), blocks, || Ok(()))
                    .unwrap();
            let secondary = get_u32(&bytes, 1 + bytes[0] as usize);
            let data = &bytes[secondary + 5 + bytes[secondary + 4] as usize..];
            let table = data.windows(5).position(|w| w == b"4r1:\0").unwrap() + 5;
            let ids: BTreeSet<_> = blocks.iter().copied().collect();
            assert_eq!(get_u32(data, table), ids.len());
            for (i, &id) in ids.iter().enumerate() {
                assert_eq!(get_u32(data, table + 4 + 25 * i), id as usize);
            }
            for (i, &id) in blocks.iter().enumerate() {
                assert_eq!(
                    get_u32(data, table + 4 + 25 * ids.len() + 4 * i),
                    id as usize
                );
            }
            let label = WINDOWS_1251.encode("норматив").0;
            let norms = data
                .windows(label.len())
                .rposition(|w| w == label.as_ref())
                .unwrap()
                + label.len()
                + 1;
            assert_eq!(&data[norms..norms + 2], &7u16.to_le_bytes());
        }
    }

    #[test]
    fn sp20_record_follows_complete_combination_extensions() {
        for (case_count, column_count, element_count) in [(3, 4, 1), (7, 4, 2), (11, 8, 2)] {
            let case_names: Vec<_> = (1..=case_count).map(|i| format!("Case {i}")).collect();
            let cases: Vec<_> = case_names.iter().map(String::as_str).collect();
            let rsn = Rsn {
                columns: (1..=column_count)
                    .map(|i| crate::LoadCombination {
                        name: format!("Combination {i}"),
                        factors: vec![1.0; case_count],
                    })
                    .collect(),
                case_factors: (0..case_count)
                    .map(|_| crate::LoadCaseFactors {
                        reliability: 1.4,
                        duration_fraction: 0.5,
                    })
                    .collect(),
            };
            let elements: Vec<_> = (0..element_count)
                .map(|_| Element {
                    kind: 10,
                    material: 1,
                    nodes: vec![0, 1],
                })
                .collect();
            let sections =
                decode_sections("1 S0 900000 100 20/\n0 RO 0.55/\n0 Mu 0.2/", &[]).unwrap();
            let mut data = Vec::new();
            write_secondary(
                &mut data,
                "Combinations",
                &elements,
                &cases,
                &sections,
                0,
                RsnTables::encode(&cases, &rsn).unwrap(),
                &[],
            )
            .unwrap();
            let record = |name| {
                let label = WINDOWS_1251.encode(name).0;
                data.windows(label.len())
                    .rposition(|w| w == label.as_ref())
                    .unwrap()
                    + label.len()
                    + 1
            };
            let supplemental = record("дaнныe PСHoв");
            let table = record("Наборы таблиц РСУ и РСН") + 4;
            let legacy = data
                .windows(28)
                .position(|w| w == &data[table..table + 28])
                .unwrap();
            assert!(legacy < table);
            for start in [legacy, table] {
                assert_eq!(get_u32(&data, start + 4), 7);
                assert_eq!(get_u32(&data, start + 20), column_count);
                assert_eq!(get_u32(&data, start + 24), case_count);
                assert_eq!(
                    &data[start + 36 + 8..start + 36 + 12],
                    &0.95_f32.to_le_bytes()
                );
            }
            let table_name = WINDOWS_1251.encode("СП 20.13330.2011/2016_1").0;
            assert!(data
                .windows(table_name.len())
                .any(|window| window == table_name.as_ref()));
            let priority = record("Приоритетность_нелин._парам._из_ТЗА");
            let priority_label_len = "Приоритетность_нелин._парам._из_ТЗА".chars().count() + 1;
            assert_eq!(priority - priority_label_len - supplemental, 16);
            let combination_extensions = record("Новые РСН по Казах нормам");
            let nonlinear = record("Нелинейные законы для сечения 295_296");
            let nonlinear_label_len = "Нелинейные законы для сечения 295_296".chars().count() + 1;
            assert_eq!(
                nonlinear - nonlinear_label_len - combination_extensions,
                2 * case_count + 8 * column_count + 16 + 34
            );
            let norm_factors = record("Новые2 РСН по Казах нормам");
            let standard = record("Данные по видам загружений и их норматив");
            let standard_label_len = "Данные по видам загружений и их норматив".chars().count() + 1;
            assert_eq!(standard - standard_label_len - norm_factors, 260);
            assert_eq!(&data[standard..standard + 2], &7u16.to_le_bytes());
        }
    }

    #[test]
    fn uniform_loads_use_native_bar_and_plate_records() {
        let source = "\
(0/1; Loads/2; 5/39;
1: First;
2: Second;
/)
(4/
0 0 0/
3 0 0/
0 3 0/
)
(1/
10 1 1 2/
42 2 1 2 3/
)
(3/
1 S0 3e6 30 50/
0 RO 0.375/
0 Mu 0.2/
2 GEI 3e6 0.2 0.2 RO 2.5/
)
(6/
1 16 1 1 1/
2 16 3 2 2/
)
(7/
1 -2.5 0 0 0/
2 0.3 0 0 0/
)";
        let bytes = write_mesh_with_progress(source, "Loads", || Ok(())).unwrap();
        for (tag, axis, case, value) in [(2u16, 161u16, 1u16, -2.5f32), (12, 163, 2, 0.3)] {
            let mut record = Vec::new();
            for field in [tag, axis, case, 0] {
                record.extend(field.to_le_bytes());
            }
            record.extend(value.to_le_bytes());
            if tag == 2 {
                record.extend(0f32.to_le_bytes());
            }
            record.extend(1f32.to_le_bytes());
            assert_eq!(
                bytes
                    .windows(record.len())
                    .filter(|row| *row == record)
                    .count(),
                1
            );
        }
    }
}
