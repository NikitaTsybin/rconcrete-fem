//! Decode original DWG coordinates without flattening, hiding layers or sampling arcs.
//! Map only the FEM exchange primitives to the common in-memory record validator.
use super::*;
use mini_fem_dwg_reader::{self as cad, EntitySpace};

fn triple(r: &mut Record, code: i16, point: [f64; 3]) {
    for (delta, v) in [0, 10, 20].into_iter().zip(point) {
        r.tag(code + delta, v);
    }
}

fn polyline(poly: &cad::LwPolyline) -> Record {
    let mut r = record("LWPOLYLINE", vec![]);
    r.tag(70, u8::from(poly.closed()));
    r.tag(38, poly.elevation);
    r.tag(43, poly.constant_width);
    triple(&mut r, 210, poly.extrusion);
    for v in &poly.vertices {
        r.tag(10, v.point[0]);
        r.tag(20, v.point[1]);
        if v.bulge != 0. {
            r.tag(42, v.bulge);
        }
        if v.start_width != 0. {
            r.tag(40, v.start_width);
        }
        if v.end_width != 0. {
            r.tag(41, v.end_width);
        }
    }
    r
}

pub(super) fn read(bytes: &[u8]) -> Result<Prepared, String> {
    let limits = cad::Limits {
        max_vertices: MAX_POINTS,
        ..Default::default()
    };
    let cad::FemExchange {
        drawing,
        points,
        mut tags,
        manifest,
    } = cad::read_fem_exchange(bytes, &limits).map_err(|error| match error.context {
        "missing FEM dictionary entry" | "missing FEM APPID" | "missing FEM XRECORD" => {
            "В DWG нет паспорта внешнего редактора FEM. Выберите чертёж с сохранёнными данными FEM."
                .to_owned()
        }
        _ if error.kind == cad::ErrorKind::UnsupportedVersion => {
            "Сохраните DWG в формате 2000, 2007, 2010, 2013 или 2018.".to_owned()
        }
        _ => format!("Ошибка чтения DWG: {error}"),
    })?;
    if drawing.header.units.insunits != 4 {
        return Err("Единицы DWG должны быть миллиметрами (INSUNITS=4)".into());
    }
    let mut records = vec![record("SECTION", vec![(2, "BLOCKS".into())])];
    let mut entities = Vec::new();
    let needed = drawing
        .inserts
        .iter()
        .filter(|i| tags.contains_key(&i.info.handle))
        .map(|i| i.block_handle)
        .collect::<BTreeSet<_>>();
    let mut blocks = BTreeMap::<u64, Vec<(u64, Record)>>::new();
    let mut push = |handle: u64, space: EntitySpace, r: Record| -> Result<(), String> {
        if let Some(tag) = tags.remove(&handle) {
            if space != EntitySpace::Model {
                return Err("Объект FEM перемещён из пространства модели DWG".into());
            }
            let mut r = r;
            r.tag(1001, APPID);
            r.tag(1000, tag);
            entities.push(r);
        } else if let EntitySpace::OwnedBy(owner) = space {
            if needed.contains(&owner) {
                blocks.entry(owner).or_default().push((handle, r));
            }
        }
        Ok(())
    };
    let mut links = BTreeMap::new();
    for p in &drawing.polylines {
        if let EntitySpace::OwnedBy(owner) = p.info.space {
            links.insert(owner, &p.info);
        }
        push(p.info.handle, p.info.space, polyline(p))?;
    }
    for p in points {
        let mut r = record("POINT", vec![]);
        triple(&mut r, 10, p.position);
        triple(&mut r, 210, p.extrusion);
        push(p.info.handle, p.info.space, r)?;
    }
    for l in &drawing.lines {
        let mut r = record("LINE", vec![]);
        triple(&mut r, 10, l.start);
        triple(&mut r, 11, l.end);
        triple(&mut r, 210, l.extrusion);
        push(l.handle, l.space, r)?;
    }
    for i in &drawing.inserts {
        let mut r = record("INSERT", vec![]);
        r.tag(2, i.block_handle);
        triple(&mut r, 10, i.position);
        triple(&mut r, 210, i.extrusion);
        for (code, value) in [41, 42, 43].into_iter().zip(i.scale) {
            r.tag(code, value);
        }
        r.tag(50, i.rotation.to_degrees());
        r.tag(70, i.columns);
        r.tag(71, i.rows);
        push(i.info.handle, i.info.space, r)?;
    }
    for handle in needed {
        let block = drawing.blocks.get(&handle).ok_or("Нет блока колонны DWG")?;
        let members = blocks.remove(&handle).unwrap_or_default();
        // Reject extra/unsupported block geometry, even when the scene reader skipped it.
        let matches = if let Some(ids) = &block.owned_entities {
            ids.len() == 2 && members.len() == 2 && members.iter().all(|(id, _)| ids.contains(id))
        } else {
            members.len() == 2
                && block.first_entity != block.last_entity
                && members.iter().all(|(id, _)| {
                    Some(*id) == block.first_entity || Some(*id) == block.last_entity
                })
                && links.get(&handle).is_some_and(|p| {
                    if Some(p.handle) == block.first_entity {
                        p.next_entity.or_else(|| p.handle.checked_add(1)) == block.last_entity
                    } else {
                        p.previous_entity.or_else(|| p.handle.checked_sub(1)) == block.first_entity
                    }
                })
        };
        if !matches || block.is_xref {
            return Err("Изменено определение блока колонны DWG".into());
        }
        let mut r = record("BLOCK", vec![(2, handle.to_string())]);
        triple(&mut r, 10, block.base);
        records.push(r);
        records.extend(members.into_iter().map(|(_, r)| r));
        records.push(record("ENDBLK", vec![]));
    }
    if !tags.is_empty() {
        return Err(
            "В DWG есть объекты с ID FEM неподдерживаемого типа. Сохраните исходные типы объектов."
                .into(),
        );
    }
    records.push(record("SECTION", vec![(2, "ENTITIES".into())]));
    records.extend(entities);
    prepare(&manifest, &records)
}
