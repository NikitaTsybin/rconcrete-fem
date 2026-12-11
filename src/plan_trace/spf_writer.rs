//! Physical source model -> SAPFIR 2021 SPF. Native/WASM byte writer only.
//! Measured native class defaults are retained; every exported model list is rebuilt.
use std::collections::{BTreeMap, BTreeSet};
#[path = "spf_writer_tables.rs"]
pub mod tables;
pub use tables::{Case, Combination, Material};
type R<T> = Result<T, String>;
pub type P = [f64; 3];
const BASE: &[u8] = include_bytes!("../../assets/spf_2021/base.spf");
const BEGIN: &[u8] = b"TagSyncBegin";
const END: &[u8] = b"TagSyncEnd  ";
#[derive(Clone, Debug)]
pub struct Floor {
    pub id: u64,
    pub name: String,
    pub level: f64,
    pub height: f64,
}
#[derive(Clone, Debug)]
pub enum Geometry {
    Slab {
        points: Vec<P>,
        thickness: f64,
        holes: Vec<Vec<P>>,
    },
    Wall {
        axis: [P; 2],
        top: f64,
        thickness: f64,
        holes: Vec<Vec<P>>,
    },
    Bar {
        axis: [P; 2],
        width: f64,
        height: f64,
        angle: f64,
        column: bool,
    },
}
#[derive(Clone, Debug)]
pub struct Element {
    pub floor: u64,
    pub name: String,
    pub material: usize,
    pub geometry: Geometry,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Point,
    Moment,
    Line,
    Area,
}
#[derive(Clone, Debug)]
pub struct Load {
    pub floor: u64,
    pub name: String,
    pub case: u32,
    pub shape: Shape,
    pub points: Vec<P>,
    pub holes: Vec<Vec<P>>,
    pub value: f64,
    pub direction: P,
}
pub struct Scene {
    pub name: String,
    pub floors: Vec<Floor>,
    pub materials: Vec<Material>,
    pub elements: Vec<Element>,
    pub loads: Vec<Load>,
    pub cases: Vec<Case>,
    pub combinations: Vec<Combination>,
}
#[derive(Clone, Debug)]
struct Node {
    start: usize,
    end: usize,
    kind: u32,
    children: Vec<usize>,
}
#[derive(Clone, Debug)]
struct Text {
    start: usize,
    end: usize,
    value: String,
}
fn u32v(d: &[u8], p: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        d.get(p..p + 4)
            .ok_or("SPF: truncated u32")?
            .try_into()
            .unwrap(),
    ))
}
fn set32(d: &mut [u8], p: usize, v: u32) -> R<()> {
    d.get_mut(p..p + 4)
        .ok_or("SPF: write u32")?
        .copy_from_slice(&v.to_le_bytes());
    Ok(())
}
fn number(v: f64) -> R<Vec<u8>> {
    if !v.is_finite() || v.abs() > 1e12 {
        return Err("SPF: invalid number".into());
    }
    Ok(v.to_le_bytes().to_vec())
}
fn text_at(d: &[u8], p: usize) -> R<Text> {
    if d.get(p..p + 3) != Some(&[255, 254, 255]) {
        return Err("SPF: CString marker".into());
    }
    let mut q = p + 3;
    let mut n = *d.get(q).ok_or("SPF: CString length")? as usize;
    q += 1;
    if n == 255 {
        n = u16::from_le_bytes(
            d.get(q..q + 2)
                .ok_or("SPF: CString u16")?
                .try_into()
                .unwrap(),
        ) as usize;
        q += 2;
        if n == 65535 {
            n = u32v(d, q)? as usize;
            q += 4;
        }
    }
    if n > 65536 {
        return Err("SPF: CString too long".into());
    }
    let end = q + n * 2;
    let words = d
        .get(q..end)
        .ok_or("SPF: CString bytes")?
        .chunks_exact(2)
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect::<Vec<_>>();
    Ok(Text {
        start: p,
        end,
        value: String::from_utf16(&words).map_err(|_| "SPF: UTF16")?,
    })
}
fn text(v: &str) -> R<Vec<u8>> {
    let words: Vec<_> = v.encode_utf16().collect();
    if words.len() > 4096 || v.contains('\0') {
        return Err("SPF: invalid name".into());
    }
    let mut d = vec![255, 254, 255];
    if words.len() < 255 {
        d.push(words.len() as u8);
    } else {
        d.push(255);
        d.extend_from_slice(&(words.len() as u16).to_le_bytes());
    }
    d.extend(words.into_iter().flat_map(u16::to_le_bytes));
    Ok(d)
}
fn texts(d: &[u8], a: usize, z: usize) -> Vec<Text> {
    let mut r = Vec::new();
    let mut p = a;
    while p + 4 <= z {
        if let Ok(s) = text_at(d, p) {
            if s.end <= z {
                p = s.end;
                r.push(s);
                continue;
            }
        }
        p += 1;
    }
    r
}
fn nodes(d: &[u8]) -> R<Vec<Node>> {
    let mut out: Vec<Node> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let mut p = 0;
    while p + 16 <= d.len() {
        let begin = &d[p..p + 12] == BEGIN;
        let end = &d[p..p + 12] == END;
        if !begin && !end {
            p += 1;
            continue;
        }
        let kind = u32v(d, p + 12)?;
        if begin && kind == 777 && p + 16 == d.len() {
            break;
        }
        if begin {
            let i = out.len();
            if let Some(&parent) = stack.last() {
                out[parent].children.push(i);
            }
            out.push(Node {
                start: p,
                end: 0,
                kind,
                children: vec![],
            });
            stack.push(i);
        } else {
            let i = stack.pop().ok_or("SPF: unpaired block")?;
            if out[i].kind != kind {
                return Err("SPF: mismatched block".into());
            }
            out[i].end = p + 16;
        }
        p += 16;
    }
    if !stack.is_empty() {
        return Err("SPF: unclosed block".into());
    }
    Ok(out)
}
fn trim(d: &[u8]) -> &[u8] {
    let n = d.iter().rposition(|v| *v != b'_').map_or(0, |i| i + 1);
    &d[..n]
}
fn pad(d: &mut Vec<u8>) {
    while d.len() % 16 != 0 {
        d.push(b'_');
    }
}
fn block(kind: u32, mut body: Vec<u8>) -> Vec<u8> {
    let mut d = BEGIN.to_vec();
    d.extend_from_slice(&kind.to_le_bytes());
    d.append(&mut body);
    pad(&mut d);
    d.extend_from_slice(END);
    d.extend_from_slice(&kind.to_le_bytes());
    d
}
fn name(d: &[u8], n: &Node, nn: &[Node]) -> R<Text> {
    let end = n.children.first().map_or(n.end - 16, |&i| nn[i].start);
    texts(d, n.start + 16, end)
        .into_iter()
        .find(|s| {
            s.start >= 12
                && d.get(s.start - 12..s.start - 4).is_some_and(|b| {
                    let id = u64::from_le_bytes(b.try_into().unwrap());
                    id > 0 && id < 1_000_000_000
                })
                && u32v(d, s.start - 4).is_ok_and(|v| v < 1_000_000)
        })
        .ok_or("SPF: model name not found".into())
}
#[derive(Clone)]
struct Edit {
    a: usize,
    z: usize,
    bytes: Vec<u8>,
}
fn edit(a: usize, z: usize, bytes: Vec<u8>) -> Edit {
    Edit { a, z, bytes }
}
fn num(p: usize, v: f64) -> R<Edit> {
    Ok(edit(p, p + 8, number(v)?))
}
fn i32e(p: usize, v: u32) -> Edit {
    edit(p, p + 4, v.to_le_bytes().to_vec())
}
fn apply(d: &[u8], mut changes: Vec<Edit>) -> R<Vec<u8>> {
    changes.sort_by_key(|e| e.a);
    let mut out = Vec::new();
    let mut p = 0;
    for e in changes {
        if e.a < p || e.z < e.a || e.z > d.len() {
            return Err("SPF: overlapping field writes".into());
        }
        out.extend_from_slice(&d[p..e.a]);
        out.extend(e.bytes);
        p = e.z;
    }
    out.extend_from_slice(&d[p..]);
    Ok(out)
}
fn identity(d: &[u8], nn: &[Node], id: u32, label: &str, material: Option<&str>) -> R<Vec<Edit>> {
    let n = &nn[0];
    let s = name(d, n, nn)?;
    let mut e = vec![
        edit(
            s.start - 12,
            s.start - 4,
            u64::from(id).to_le_bytes().to_vec(),
        ),
        edit(s.start, s.end, text(label)?),
    ];
    let end = n.children.first().map_or(n.end - 16, |&i| nn[i].start);
    let ss = texts(d, 16, end);
    if let Some(mat) = material {
        let old = ss
            .iter()
            .find(|v| {
                v.start > s.start && v.value.len() == 36 && v.value.as_bytes().get(8) == Some(&b'-')
            })
            .ok_or("SPF: material reference missing")?;
        e.push(edit(old.start, old.end, text(mat)?));
    }
    // The native SAF-created templates may contain an external GUID BSTR.
    if let Some(key) = ss.iter().find(|v| v.value == "M_EXT_GUID") {
        let q = key.end;
        if d.get(q..q + 2) == Some(&[8, 0]) && u32v(d, q + 2)? == 72 {
            let bytes = guid(id as u64)
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            e.push(edit(q + 6, q + 78, bytes));
        }
    }
    Ok(e)
}
pub fn guid(id: u64) -> String {
    format!("fef02021-0000-4000-8000-{id:012x}")
}
fn polygons(d: &[u8], a: usize, z: usize) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut p = a;
    while p + 82 <= z {
        if u32v(d, p).ok() == Some(4) && u32v(d, p + 4).ok() == Some(2) {
            let n = u32v(d, p + 66).unwrap_or(0) as usize;
            if n > 0
                && n < 100000
                && p + 72 + n * 128 <= z
                && d.get(p + 70..p + 82) == Some(&[1, 0, 0, 0, 7, 0, 0, 0, 2, 0, 0, 0])
            {
                out.push((p, n));
                p += 72 + n * 128;
                continue;
            }
        }
        p += 1;
    }
    out
}
fn poly(d: &[u8], p: usize, old_n: usize, points: &[P], closed: bool) -> R<Edit> {
    let n = if closed {
        points.len()
    } else {
        points.len().checked_sub(1).ok_or("SPF: empty axis")?
    };
    if n == 0 || n > 100000 {
        return Err("SPF: invalid polyline count".into());
    }
    let mut out = d[p..p + 70].to_vec();
    let flags = u32v(d, p + 38)?;
    set32(&mut out, 38, (flags & !1) | u32::from(closed))?;
    set32(&mut out, 66, n as u32)?;
    for i in 0..n {
        let mut segment = d[p + 70..p + 198].to_vec();
        for (off, point) in [(30, points[i]), (54, points[(i + 1) % points.len()])] {
            for (axis, v) in point.into_iter().enumerate() {
                segment[off + axis * 8..off + axis * 8 + 8].copy_from_slice(&number(v)?);
            }
        }
        out.extend(segment);
    }
    out.extend_from_slice(&d[p + 70 + old_n * 128..p + 72 + old_n * 128]);
    Ok(edit(p, p + 72 + old_n * 128, out))
}
fn local(points: &[P], base: f64) -> Vec<P> {
    points.iter().map(|p| [p[0], p[1], p[2] - base]).collect()
}
fn axis_point(v: P) -> R<Vec<u8>> {
    let mut r = Vec::new();
    for x in v {
        r.extend(number(x)?);
    }
    Ok(r)
}
fn finish(d: &[u8], changes: Vec<Edit>) -> R<Vec<u8>> {
    let n = nodes(d)?;
    let mut body = apply(&d[..n[0].end - 16], changes)?;
    body = trim(&body).to_vec();
    Ok(block(n[0].kind, body[16..].to_vec()))
}
fn rebuild(
    d: &[u8],
    n: &Node,
    nn: &[Node],
    mut changes: Vec<Edit>,
    children: Vec<Vec<u8>>,
) -> R<Vec<u8>> {
    let first = n
        .children
        .first()
        .map(|&i| nn[i].start)
        .ok_or("SPF: expected container template")?;
    let last = nn[*n.children.last().unwrap()].end;
    let prefix = trim(&d[n.start..first]);
    let count = prefix.len() - 4;
    changes.push(i32e(n.start + count, children.len() as u32));
    // Edits are measured in the original template; apply before changing lengths.
    let mut full = apply(
        &d[n.start..n.start + prefix.len()],
        changes
            .into_iter()
            .map(|mut e| {
                e.a -= n.start;
                e.z -= n.start;
                e
            })
            .collect(),
    )?;
    // Alignment precedes an actual child marker, not an empty child array.
    // Padding an empty array shifts the parent's own fields and aborts native
    // loading after this object even though marker scanning still succeeds.
    if !children.is_empty() {
        pad(&mut full);
    }
    for child in children {
        full.extend(child);
    }
    full.extend_from_slice(trim(&d[last..n.end - 16]));
    Ok(block(n.kind, full[16..].to_vec()))
}
fn hole(id: u32, label: &str, points: &[P], wall: Option<[P; 2]>, thickness: f64) -> R<Vec<u8>> {
    let d: &[u8] = if wall.is_some() {
        include_bytes!("../../assets/spf_2021/wall_hole.bin")
    } else {
        include_bytes!("../../assets/spf_2021/slab_hole.bin")
    };
    let nn = nodes(d)?;
    let s = name(d, &nn[0], &nn)?;
    let c = texts(d, 16, nn[0].end - 16)
        .into_iter()
        .find(|v| v.start > s.start)
        .ok_or("SPF: hole transform")?;
    let a = c.end;
    let p = a + 114;
    let mut e = identity(d, &nn, id, label, None)?;
    let mut pts = if let Some(axis) = wall {
        let dx = axis[1][0] - axis[0][0];
        let dy = axis[1][1] - axis[0][1];
        let len = dx.hypot(dy);
        if len < 1e-9 {
            return Err("SPF: zero wall".into());
        }
        points
            .iter()
            .map(|q| {
                [
                    ((q[0] - axis[0][0]) * dx + (q[1] - axis[0][1]) * dy) / len,
                    q[2] - axis[0][2],
                    0.,
                ]
            })
            .collect()
    } else {
        points.iter().map(|q| [q[0], q[1], 0.]).collect::<Vec<_>>()
    };
    if pts.len() < 3 {
        return Err("SPF: пустое отверстие".into());
    }
    let min_x = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let min_y = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_x = pts.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let half = if wall.is_some() {
        (max_x - min_x) / 2.
    } else {
        0.
    };
    // Native CSpObjHole normalizes its polygon to a zero-origin bounding box
    // during loading. Translation belongs in the insertion transform; walls
    // additionally place insertion at the opening centre along the wall.
    for p in &mut pts {
        p[0] -= min_x;
        p[1] -= min_y;
    }
    for off in [46, 54, 62] {
        e.push(num(a + off, 0.)?);
    }
    e.push(num(a + 30, min_x + half)?);
    e.push(num(a + 38, min_y)?);
    e.push(num(a + 78, half)?);
    e.push(num(a + 70, thickness)?);
    e.push(poly(d, p, u32v(d, p + 66)? as usize, &pts, true)?);
    finish(d, e)
}
struct Counter(u32);
impl Counter {
    fn take(&mut self) -> R<u32> {
        self.0 = self.0.checked_add(1).ok_or("SPF: ID overflow")?;
        if self.0 >= 1_000_000_000 {
            return Err("SPF: too many objects".into());
        }
        Ok(self.0)
    }
}

pub fn encode(scene: &Scene) -> R<Vec<u8>> {
    if scene.floors.is_empty() || scene.elements.is_empty() {
        return Err("SPF: нет этажей или элементов".into());
    }
    if scene.floors.len() > 10000 || scene.elements.len() > 500000 || scene.loads.len() > 500000 {
        return Err("SPF: слишком большая модель".into());
    }
    let nn = nodes(BASE)?;
    let root = nn.iter().find(|n| n.kind == 2).ok_or("SPF: base root")?;
    let project = &nn[root.children[0]];
    let floor_template = &nn[project.children[0]];
    let mut ids = Counter(3);
    let mut floor_ids = BTreeMap::new();
    for f in &scene.floors {
        if !f.level.is_finite()
            || !f.height.is_finite()
            || f.height <= 0.
            || floor_ids.insert(f.id, ids.take()?).is_some()
        {
            return Err("SPF: некорректный этаж".into());
        }
    }
    let case_ids: BTreeSet<_> = scene.cases.iter().map(|c| c.id).collect();
    if case_ids.len() != scene.cases.len() {
        return Err("SPF: повторные ID загружений".into());
    }
    if scene
        .elements
        .iter()
        .any(|e| !floor_ids.contains_key(&e.floor) || e.material >= scene.materials.len())
        || scene
            .loads
            .iter()
            .any(|e| !floor_ids.contains_key(&e.floor) || !case_ids.contains(&e.case))
    {
        return Err("SPF: потеряна ссылка на этаж, материал или загружение".into());
    }
    let mut floors = Vec::new();
    let mut section_specs = Vec::<(f64, f64, Vec<(u32, u32)>)>::new();
    let mut section_index_by_size = BTreeMap::new();
    for f in &scene.floors {
        let mut models = vec![];
        for elem in scene.elements.iter().filter(|e| e.floor == f.id) {
            let id = ids.take()?;
            let mat = &scene.materials[elem.material].guid;
            let record = match &elem.geometry {
                Geometry::Slab {
                    points,
                    thickness,
                    holes,
                } => {
                    if points.len() < 3 || *thickness <= 0. {
                        return Err("SPF: некорректная плита".into());
                    }
                    let d = include_bytes!("../../assets/spf_2021/slab.bin");
                    let t = nodes(d)?;
                    let n = &t[0];
                    let end = t[n.children[0]].start;
                    let (p, k) = polygons(d, 16, end)
                        .into_iter()
                        .find(|(p, _)| u32v(d, p + 38).is_ok_and(|v| v & 0x201 == 0x201))
                        .ok_or("SPF: slab axis")?;
                    let z = points[0][2];
                    if points.iter().any(|v| (v[2] - z).abs() > 1e-8) {
                        return Err("SPF: наклонная плита пока не поддержана".into());
                    }
                    let mut e = identity(d, &t, id, &elem.name, Some(mat))?;
                    let flags = u32v(d, p - 20)?;
                    // FEM's plane is the physical top and the analytical top.
                    // Keep its world level; all thickness extends below it.
                    e.push(i32e(p - 20, ((flags | 1) & !0xc000) | 0x4000));
                    e.push(num(p - 16, z - f.level)?);
                    e.push(num(p - 8, *thickness)?);
                    let points = points.iter().map(|q| [q[0], q[1], 0.]).collect::<Vec<_>>();
                    e.push(poly(d, p, k, &points, true)?);
                    let mut hh = vec![];
                    for (i, h) in holes.iter().enumerate() {
                        hh.push(hole(
                            ids.take()?,
                            &format!("{} · отверстие {}", elem.name, i + 1),
                            h,
                            None,
                            *thickness,
                        )?);
                    }
                    rebuild(d, n, &t, e, hh)?
                }
                Geometry::Wall {
                    axis,
                    top,
                    thickness,
                    holes,
                } => {
                    if *thickness <= 0. || *top <= axis[0][2] || axis[0][2] != axis[1][2] {
                        return Err("SPF: некорректная стена".into());
                    }
                    let d = include_bytes!("../../assets/spf_2021/wall.bin");
                    let t = nodes(d)?;
                    let n = &t[0];
                    let (p, k) = polygons(d, 16, t[n.children[0]].start)
                        .into_iter()
                        .next()
                        .ok_or("SPF: wall axis")?;
                    let mut e = identity(d, &t, id, &elem.name, Some(mat))?;
                    e.push(i32e(p - 4, u32v(d, p - 4)? | 0x200000 | 0x48));
                    let q = p + 72 + k * 128;
                    for (off, v) in [
                        (0, *thickness),
                        (8, *thickness),
                        (16, top - f.level),
                        (24, top - f.level),
                        (32, axis[0][2] - f.level),
                        (40, axis[0][2] - f.level),
                    ] {
                        e.push(num(q + off, v)?);
                    }
                    e.push(poly(
                        d,
                        p,
                        k,
                        &[[axis[0][0], axis[0][1], 0.], [axis[1][0], axis[1][1], 0.]],
                        false,
                    )?);
                    let mut hh = vec![];
                    for (i, h) in holes.iter().enumerate() {
                        hh.push(hole(
                            ids.take()?,
                            &format!("{} · проём {}", elem.name, i + 1),
                            h,
                            Some(*axis),
                            *thickness,
                        )?);
                    }
                    rebuild(d, n, &t, e, hh)?
                }
                Geometry::Bar {
                    axis,
                    width,
                    height,
                    angle,
                    column,
                } => {
                    if *width <= 0.
                        || *height <= 0.
                        || axis[0]
                            .iter()
                            .zip(axis[1])
                            .map(|(a, b)| (a - b).powi(2))
                            .sum::<f64>()
                            < 1e-16
                    {
                        return Err("SPF: неверное сечение стержня".into());
                    }
                    if !width.is_finite() || !height.is_finite() {
                        return Err("SPF: неверное сечение стержня".into());
                    }
                    // Same geometry shares a library profile across floors,
                    // materials and member rolls. b/h are ordered, not swapped.
                    let key = (
                        (width * 1e9).round().to_bits(),
                        (height * 1e9).round().to_bits(),
                    );
                    let index = *section_index_by_size.entry(key).or_insert_with(|| {
                        section_specs.push((*width, *height, Vec::new()));
                        section_specs.len() - 1
                    });
                    section_specs[index].2.push((id, floor_ids[&f.id]));
                    let section_index = index as u32 + 1;
                    bar(
                        id,
                        &elem.name,
                        mat,
                        axis,
                        f.level,
                        *angle,
                        *column,
                        section_index,
                    )?
                }
            };
            models.push(record);
        }
        for load in scene.loads.iter().filter(|e| e.floor == f.id) {
            models.push(
                load_record(ids.take()?, load, f.level)
                    .map_err(|e| format!("{} · {}: {e}", f.name, load.name))?,
            );
        }
        let s = name(BASE, floor_template, &nn)?;
        let comment = texts(BASE, s.end, floor_template.start + 208)
            .into_iter()
            .next()
            .ok_or("SPF: floor comment")?;
        let p = comment.end + 20;
        let mut e = vec![
            edit(
                s.start - 12,
                s.start - 4,
                u64::from(floor_ids[&f.id]).to_le_bytes().to_vec(),
            ),
            edit(s.start, s.end, text(&f.name)?),
        ];
        for (off, v) in [
            (0, f.level),
            (8, f.height),
            (16, 0.),
            (24, f.height),
            (32, 0.),
        ] {
            e.push(num(p + off, v)?);
        }
        floors.push(rebuild(BASE, floor_template, &nn, e, models)?);
    }
    let s = name(BASE, project, &nn)?;
    let e = vec![edit(s.start, s.end, text(&scene.name)?)];
    let project_bytes = rebuild(BASE, project, &nn, e, floors)?;
    let first = nn[root.children[0]].start;
    let prefix = trim(&BASE[root.start..first]);
    let max_name = texts(BASE, root.start + 16, first)
        .into_iter()
        .next()
        .ok_or("SPF: document header")?;
    let e = vec![
        i32e(root.start + prefix.len() - 4, 1),
        i32e(max_name.end + 8, ids.0),
    ];
    let mut r = apply(
        &BASE[root.start..root.start + prefix.len()],
        e.into_iter()
            .map(|mut e| {
                e.a -= root.start;
                e.z -= root.start;
                e
            })
            .collect(),
    )?;
    pad(&mut r);
    r.extend(project_bytes);
    r.extend_from_slice(trim(
        &BASE[nn[*root.children.last().unwrap()].end..root.end - 16],
    ));
    let root_bytes = block(2, r[16..].to_vec());
    let material_section = tables::materials(BASE, &scene.materials)?;
    let case_section = tables::cases(BASE, &scene.cases, &scene.combinations)?;
    let sections = section_specs
        .iter()
        .enumerate()
        .map(|(i, (w, h, owners))| section(owners, *w, *h, i as u32 + 1))
        .collect::<R<Vec<_>>>()?;
    let catalog = nn.iter().find(|n| n.kind == 8).ok_or("SPF: library")?;
    let mut body = BASE[catalog.start + 16..catalog.end - 16].to_vec();
    set32(&mut body, 12, sections.len() as u32)?;
    let insert = sections.into_iter().flatten().collect::<Vec<_>>();
    body.splice(16..16, insert);
    let catalog_bytes = block(8, trim(&body).to_vec());
    let replacements = [
        (root.start, root.end, root_bytes),
        (catalog.start, catalog.end, catalog_bytes),
        {
            let n = nn
                .iter()
                .find(|n| n.kind == 1)
                .ok_or("SPF: material section")?;
            (n.start, n.end, material_section)
        },
        {
            let n = nn
                .iter()
                .find(|n| n.kind == 14)
                .ok_or("SPF: cases section")?;
            (n.start, n.end, case_section)
        },
    ];
    let out = apply(
        BASE,
        replacements
            .into_iter()
            .map(|(a, z, bytes)| edit(a, z, bytes))
            .collect(),
    )?;
    nodes(&out)?;
    Ok(out)
}

fn section(owners: &[(u32, u32)], width: f64, height: f64, code: u32) -> R<Vec<u8>> {
    let &(id, _) = owners.first().ok_or("SPF: section without owners")?;
    let d = include_bytes!("../../assets/spf_2021/section.bin");
    let n = nodes(d)?;
    let ss = texts(d, 16, n[0].end - 16);
    let mut e = vec![];
    for (key, value) in [("b", width), ("h", height)] {
        let s = ss
            .iter()
            .find(|s| s.value == key)
            .ok_or("SPF: section parameter")?;
        e.push(num(s.end + 2, value)?);
    }
    let points = [
        [-width / 2., -height / 2., 0.],
        [width / 2., -height / 2., 0.],
        [width / 2., height / 2., 0.],
        [-width / 2., height / 2., 0.],
    ];
    e.push(poly(d, 32, 4, &points, true)?);
    let link = d
        .windows(6)
        .rposition(|v| v == [7, 0, 0, 0, 3, 0])
        .ok_or("SPF: section owner")?;
    if u32v(d, link - 4)? != 1 {
        return Err("SPF: section reference template".into());
    }
    // Native shared sections carry a counted list of 28-byte owner references.
    let mut refs = (owners.len() as u32).to_le_bytes().to_vec();
    for &(model, floor) in owners {
        let mut reference = d[link..link + 28].to_vec();
        set32(&mut reference, 6, model)?;
        set32(&mut reference, 10, floor)?;
        set32(&mut reference, 14, 3)?;
        refs.extend(reference);
    }
    e.push(edit(link - 4, link + 28, refs));
    if let Some(s) = ss.last() {
        // CMultiContour has a library Code independent of its owning model ID.
        // Reusing code 1 makes later bar references silently fall back to 200x200.
        e.push(i32e(s.start - 12, code));
        e.push(edit(
            s.start,
            s.end,
            text(&format!(
                "{}×{} [FEM {}]",
                width * 1000.,
                height * 1000.,
                id
            ))?,
        ));
    }
    if let Some(s) = ss.iter().find(|s| s.value == "M_GUID") {
        if u32v(d, s.end + 2)? == 72 {
            e.push(edit(
                s.end + 6,
                s.end + 78,
                guid(0x10000000 + id as u64)
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            ));
        }
    }
    finish(d, e)
}
fn bar(
    id: u32,
    label: &str,
    mat: &str,
    axis: &[P; 2],
    base: f64,
    angle: f64,
    column: bool,
    section: u32,
) -> R<Vec<u8>> {
    let d: &[u8] = if column {
        include_bytes!("../../assets/spf_2021/column.bin")
    } else {
        include_bytes!("../../assets/spf_2021/beam.bin")
    };
    let nn = nodes(d)?;
    let mut e = identity(d, &nn, id, label, Some(mat))?;
    if column {
        if axis[0][0] != axis[1][0] || axis[0][1] != axis[1][1] || axis[1][2] <= axis[0][2] {
            return Err("SPF: наклонная колонна не поддержана".into());
        }
        let marker = [0xcd, 0xcc, 0x4c, 0x3e, 0xcd, 0xcc, 0x4c, 0x3e, 1, 0, 0, 0];
        let p = d
            .windows(12)
            .position(|v| v == marker)
            .ok_or("SPF: column origin")?
            - 24;
        e.push(i32e(p - 52, (u32v(d, p - 52)? & !3) | 1));
        e.push(num(p - 44, axis[1][2] - base)?);
        e.push(num(p - 36, 0.)?);
        e.push(num(p - 8, angle)?);
        e.push(edit(
            p,
            p + 24,
            axis_point([axis[0][0], axis[0][1], axis[0][2] - base])?,
        ));
        e.push(i32e(p + 36, section));
    } else {
        let pp = polygons(d, 16, nn[0].end - 16);
        let (p, k) = *pp.first().ok_or("SPF: beam axis")?;
        e.push(num(p - 40, angle)?);
        e.push(num(p - 24, 0.)?);
        e.push(i32e(p + 72 + k * 128 + 4, section));
        let pts = local(axis, base);
        for (p, k) in pp {
            e.push(poly(d, p, k, &pts, false)?);
        }
    }
    finish(d, e)
}
// Boolean operations can leave adjacent vertices less than a nanometre
// apart. Pack only load copies; do not alter source objects or load intensity.
const LOAD_POINT_EPS_M: f64 = 1e-8;
fn load_path(points: &[P], closed: bool) -> R<Vec<P>> {
    let distance2 = |a: P, b: P| a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f64>();
    let mut packed = Vec::<P>::with_capacity(points.len());
    for &p in points {
        if p.iter().any(|v| !v.is_finite()) {
            return Err("SPF: неконечная координата нагрузки".into());
        }
        if packed
            .last()
            .is_none_or(|&last| distance2(last, p) > LOAD_POINT_EPS_M.powi(2))
        {
            packed.push(p);
        }
    }
    if closed {
        while packed.len() > 1
            && distance2(packed[0], *packed.last().unwrap()) <= LOAD_POINT_EPS_M.powi(2)
        {
            packed.pop();
        }
        let area = |ps: &[P]| -> f64 {
            if ps.len() < 3 {
                return 0.;
            }
            let o = ps[0];
            ps.windows(2)
                .map(|p| (p[0][0] - o[0]) * (p[1][1] - o[1]) - (p[0][1] - o[1]) * (p[1][0] - o[0]))
                .sum::<f64>()
                * 0.5
        };
        let perimeter = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&a, &b)| distance2(a, b).sqrt())
            .sum::<f64>();
        if (area(points) - area(&packed)).abs()
            > perimeter * LOAD_POINT_EPS_M + 1e-12 * area(points).abs().max(1.)
        {
            return Err("SPF: очистка повторных вершин изменила площадь нагрузки".into());
        }
    }
    if packed.len() < if closed { 3 } else { 2 } {
        return Err("SPF: вырожденная граница нагрузки".into());
    }
    Ok(packed)
}
fn load_record(id: u32, load: &Load, base: f64) -> R<Vec<u8>> {
    if load.shape != Shape::Area && !load.holes.is_empty() {
        return Err("SPF: отверстия допустимы только у площадной нагрузки".into());
    }
    let d: &[u8] = match load.shape {
        Shape::Point => include_bytes!("../../assets/spf_2021/point.bin"),
        Shape::Moment => include_bytes!("../../assets/spf_2021/moment.bin"),
        Shape::Line => include_bytes!("../../assets/spf_2021/line.bin"),
        Shape::Area => include_bytes!("../../assets/spf_2021/area.bin"),
    };
    let nn = nodes(d)?;
    let s = name(d, &nn[0], &nn)?;
    let empty = texts(d, s.end, nn[0].end - 16)
        .into_iter()
        .filter(|s| s.value.is_empty())
        .collect::<Vec<_>>();
    let q = empty.get(1).ok_or("SPF: load payload")?.end;
    let mut e = identity(d, &nn, id, &load.name, None)?;
    if load.shape == Shape::Line {
        // The measured line constructor was attached to a beam. CConnectObj
        // lives in the common header, independently of the explicit polygon.
        // Retaining it makes SAPFIR move a load onto an unrelated new model
        // that happens to reuse the template's host ID. Emit the native free
        // header (zero connection presence) instead.
        e.push(edit(s.end + 4, s.end + 82, vec![0, 0]));
    }
    e.push(num(q, load.value)?);
    e.push(num(q + 8, load.value)?);
    e.push(num(q + 16, 0.)?);
    e.push(num(q + 24, 0.)?);
    e.push(i32e(q + 32, load.case));
    e.push(edit(q + 96, q + 120, axis_point(load.direction)?));
    let path = if matches!(load.shape, Shape::Line | Shape::Area) {
        load_path(&load.points, load.shape == Shape::Area)?
    } else {
        load.points.clone()
    };
    let pts = local(&path, base);
    if matches!(load.shape, Shape::Point | Shape::Moment) {
        if pts.len() != 1 {
            return Err("SPF: неверная точечная нагрузка".into());
        }
        e.push(edit(q + 48, q + 72, axis_point(pts[0])?));
    } else {
        if pts.len() < if load.shape == Shape::Area { 3 } else { 2 }
            || pts.windows(2).any(|v| {
                v[0].iter()
                    .zip(v[1])
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    < 1e-16
            })
        {
            return Err("SPF: вырожденная граница нагрузки".into());
        }
        let (p, k) = polygons(d, 16, nn[0].end - 16)
            .into_iter()
            .next()
            .ok_or("SPF: load boundary")?;
        let mut boundary = poly(d, p, k, &pts, load.shape == Shape::Area)?;
        if load.shape == Shape::Area {
            if u32v(d, p - 8)? != 2 || u32v(d, p - 4)? != 1 {
                return Err("SPF: area contour list template".into());
            }
            let count = 1usize
                .checked_add(load.holes.len())
                .filter(|n| *n <= 100000)
                .ok_or("SPF: слишком много отверстий нагрузки")?;
            e.push(i32e(p - 4, count as u32));
            for hole in &load.holes {
                let hole = load_path(hole, true)?;
                if hole.iter().any(|q| (q[2] - path[0][2]).abs() > 1e-8) {
                    return Err("SPF: отверстие нагрузки вне её плоскости".into());
                }
                let mut h = poly(d, p, k, &local(&hole, base), true)?.bytes;
                let flags = u32v(&h, 38)?;
                set32(&mut h, 38, flags | 0x80)?; // Native HoleCont flag, measured in SAPFIR 2021.
                boundary.bytes.extend(h);
            }
        }
        e.push(boundary);
    }
    finish(d, e)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control_scene() -> Scene {
        Scene {
            name: "SPF load holes and shared sections".into(),
            floors: vec![
                Floor {
                    id: 1,
                    name: "Lower".into(),
                    level: -3.,
                    height: 3.,
                },
                Floor {
                    id: 2,
                    name: "Upper".into(),
                    level: 0.,
                    height: 3.,
                },
            ],
            materials: vec![Material {
                id: 100,
                guid: guid(100),
                name: "Elastic".into(),
                e_mpa: 30000.,
                nu: 0.2,
                density: 2500.,
                alpha: 1e-5,
            }],
            elements: vec![Element {
                floor: 1,
                name: "Slab".into(),
                material: 0,
                geometry: Geometry::Slab {
                    points: vec![[0., 0., -3.], [6., 0., -3.], [6., 4., -3.], [0., 4., -3.]],
                    thickness: 0.2,
                    holes: vec![],
                },
            }],
            loads: vec![],
            cases: vec![Case {
                id: 1,
                name: "Case".into(),
                action: 6,
                gamma: 1.3,
                long_factor: 1.,
            }],
            combinations: vec![],
        }
    }
    #[test]
    fn free_line_polyline_keeps_all_segments_after_native_byte_roundtrip() {
        let mut scene = control_scene();
        let points = vec![[0., 0., -3.], [3., 0., -3.], [3., 4., -3.], [0., 0., -3.]];
        scene.loads.push(Load {
            floor: 1,
            name: "Bent line".into(),
            case: 1,
            shape: Shape::Line,
            points: points.clone(),
            holes: vec![],
            value: 2.,
            direction: [0., 0., -1.],
        });
        let bytes = encode(&scene).unwrap();
        let decoded = super::super::spf_reader::decode(&bytes).unwrap();
        assert_eq!(decoded.loads.len(), 1);
        assert_eq!(
            decoded.loads[0]
                .points_m
                .iter()
                .map(|p| [p.x, p.y, p.z])
                .collect::<Vec<_>>(),
            points
        );
        assert_eq!(decoded.loads[0].intensity_1_tf, 2.);
    }
    #[test]
    fn area_holes_are_native_rings_and_preserve_levels_and_directions() {
        for z in [-2.8, 0., 4.2] {
            for axis in 0..3 {
                let mut scene = control_scene();
                let mut direction = [0.; 3];
                direction[axis] = if axis == 2 { -1. } else { 1. };
                let points = vec![[0., 0., z], [6., 0., z], [6., 4., z], [0., 4., z]];
                let holes = vec![
                    vec![[1., 1., z], [2., 1., z], [2., 2., z], [1., 2., z]],
                    vec![[4., 2., z], [5., 2., z], [5., 3., z], [4., 3., z]],
                ];
                scene.loads.push(Load {
                    floor: 1,
                    name: "Perforated load".into(),
                    case: 1,
                    shape: Shape::Area,
                    points: points.clone(),
                    holes: holes.clone(),
                    value: 2.,
                    direction,
                });
                let bytes = encode(&scene).unwrap();
                let nn = nodes(&bytes).unwrap();
                let load = nn
                    .iter()
                    .find(|n| n.kind == 6 && u32v(&bytes, n.start + 16).unwrap() == 21)
                    .unwrap();
                let rings = polygons(&bytes, load.start, load.end);
                assert_eq!(rings.len(), 3);
                assert_eq!(u32v(&bytes, rings[0].0 - 4).unwrap(), 3);
                assert_eq!(u32v(&bytes, rings[0].0 + 38).unwrap() & 0x80, 0);
                assert!(rings[1..]
                    .iter()
                    .all(|&(p, _)| u32v(&bytes, p + 38).unwrap() & 0x80 != 0));
                let decoded = super::super::spf_reader::decode(&bytes).unwrap();
                assert_eq!(decoded.loads.len(), 1);
                let restored = &decoded.loads[0];
                assert_eq!(
                    restored
                        .points_m
                        .iter()
                        .map(|p| [p.x, p.y, p.z])
                        .collect::<Vec<_>>(),
                    points
                );
                assert_eq!(
                    restored
                        .holes_m
                        .iter()
                        .map(|r| r.iter().map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>())
                        .collect::<Vec<_>>(),
                    holes
                );
                assert_eq!(restored.direction, direction);
                assert_eq!(restored.intensity_1_tf, 2.);
            }
        }
    }
    #[test]
    fn near_duplicate_boolean_vertices_are_packed_without_force_or_hole_loss() {
        let mut scene = control_scene();
        scene.loads.push(Load {
            floor: 1,
            name: "Packed load".into(),
            case: 1,
            shape: Shape::Area,
            points: vec![
                [0., 0., 0.],
                [6., 0., 0.],
                [6., 4., 0.],
                [6. + 1e-10, 4., 0.],
                [0., 4., 0.],
            ],
            holes: vec![vec![
                [1., 1., 0.],
                [2., 1., 0.],
                [2., 2., 0.],
                [2. + 1e-10, 2., 0.],
                [1., 2., 0.],
            ]],
            value: 2.,
            direction: [0., 0., -1.],
        });
        let bytes = encode(&scene).unwrap();
        let p = super::super::spf_reader::decode(&bytes).unwrap();
        assert_eq!(p.loads.len(), 1);
        assert_eq!(p.loads[0].points_m.len(), 4);
        assert_eq!(p.loads[0].holes_m.len(), 1);
        assert_eq!(p.loads[0].holes_m[0].len(), 4);
        assert_eq!(p.loads[0].intensity_1_tf, 2.);
        assert_eq!(
            load_path(&[[0.; 3], [0.; 3]], false).unwrap_err(),
            "SPF: вырожденная граница нагрузки"
        );
    }
    #[test]
    fn identical_rectangles_share_one_profile_and_all_owner_links_across_floors() {
        let mut scene = control_scene();
        for i in 0..6 {
            let floor = if i % 2 == 0 { 1 } else { 2 };
            let z = if floor == 1 { -3. } else { 0. };
            let column = i % 2 == 1;
            let axis = if column {
                [[i as f64, 0., z], [i as f64, 0., z + 3.]]
            } else {
                [[0., i as f64, z], [6., i as f64, z]]
            };
            let (width, height) = if i == 5 {
                (0.7, 0.4)
            } else {
                (0.4 + if i == 4 { 1e-12 } else { 0. }, 0.7)
            };
            scene.elements.push(Element {
                floor,
                name: format!("Member {i}"),
                material: 0,
                geometry: Geometry::Bar {
                    axis,
                    width,
                    height,
                    angle: if i == 2 { 0.4 } else { 0. },
                    column,
                },
            });
        }
        let bytes = encode(&scene).unwrap();
        let nn = nodes(&bytes).unwrap();
        let sections = nn
            .iter()
            .filter(|n| n.kind == 6 && u32v(&bytes, n.start + 16).unwrap() == 83)
            .collect::<Vec<_>>();
        assert_eq!(
            sections.len(),
            2,
            "ordered b/h dimensions define the shared profile, not floor or roll"
        );
        let reference_counts = sections
            .iter()
            .map(|n| {
                let link = bytes[n.start..n.end]
                    .windows(6)
                    .position(|p| p == [7, 0, 0, 0, 3, 0])
                    .unwrap()
                    + n.start;
                u32v(&bytes, link - 4).unwrap()
            })
            .collect::<Vec<_>>();
        assert_eq!(reference_counts, vec![5, 1]);
        let restored = super::super::spf_reader::decode(&bytes).unwrap();
        assert_eq!(restored.elements.len(), 7);
        assert!(restored
            .elements
            .iter()
            .filter(|e| matches!(
                e.geometry,
                super::super::spf_reader::Geometry::Column { .. }
                    | super::super::spf_reader::Geometry::Beam { .. }
            ))
            .all(|e| match &e.geometry {
                super::super::spf_reader::Geometry::Column { section, .. }
                | super::super::spf_reader::Geometry::Beam { section, .. } => section.is_some(),
                _ => false,
            }));
    }
    #[test]
    fn spf_slab_analytical_top_keeps_source_level_at_any_floor_and_thickness() {
        for (base, z, thickness) in [(-3.1, -2.9, 0.2), (0., 0., 0.2), (3.7, 4.2, 0.65)] {
            let scene = Scene {
                name: "Top plane".into(),
                floors: vec![Floor {
                    id: 1,
                    name: "Floor".into(),
                    level: base,
                    height: 3.,
                }],
                materials: vec![Material {
                    id: 100,
                    guid: guid(100),
                    name: "Elastic".into(),
                    e_mpa: 30000.,
                    nu: 0.2,
                    density: 2500.,
                    alpha: 1e-5,
                }],
                elements: vec![Element {
                    floor: 1,
                    name: "Slab".into(),
                    material: 0,
                    geometry: Geometry::Slab {
                        points: vec![[0., 0., z], [6., 0., z], [6., 4., z], [0., 4., z]],
                        thickness,
                        holes: vec![],
                    },
                }],
                loads: vec![],
                cases: vec![Case {
                    id: 1,
                    name: "Case".into(),
                    action: 6,
                    gamma: 1.,
                    long_factor: 1.,
                }],
                combinations: vec![],
            };
            let data = encode(&scene).unwrap();
            let blocks = nodes(&data).unwrap();
            let slab = blocks
                .iter()
                .find(|n| n.kind == 6 && u32v(&data, n.start + 16).unwrap() == 11)
                .unwrap();
            let (p, _) = polygons(&data, slab.start + 16, slab.end - 16)
                .into_iter()
                .next()
                .unwrap();
            // Native M_ANLEVEL=Top and physical top=source Z, as verified
            // independently by SAPFIR's M_ANLEVEL/M_LEVEL/GetBox getters.
            assert_eq!((u32v(&data, p - 20).unwrap() >> 14) & 3, 1);
            let top = f64::from_le_bytes(data[p - 16..p - 8].try_into().unwrap());
            assert!((base + top - z).abs() < 1e-12);
        }
    }
}
