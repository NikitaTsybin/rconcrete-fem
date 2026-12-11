//! Material-region operations. Source geometry and assignments change atomically.
use super::*;
use mini_fem::geo::{
    algorithm::orient::Direction, unary_union, Area, BooleanOps, LineString, MultiPolygon, Orient,
    Polygon,
};
#[cfg(test)]
#[path = "cad_boolean_tests.rs"]
mod tests;

#[derive(Clone, Copy, PartialEq)]
pub(in super::super) enum BooleanOp {
    Union,
    Intersection,
    Difference,
    Xor,
}
impl BooleanOp {
    pub(super) fn apply(self, a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> MultiPolygon<f64> {
        match self {
            Self::Union => a.union(b),
            Self::Intersection => a.intersection(b),
            Self::Difference => a.difference(b),
            Self::Xor => a.xor(b),
        }
    }
}
fn polygon(points: &[Point]) -> Polygon<f64> {
    Polygon::new(LineString::from(points.to_vec()), vec![])
}
fn ring(r: &LineString<f64>) -> Vec<Point> {
    let mut points: Vec<_> = r.0.iter().map(|p| [p.x, p.y]).collect();
    if points.first() == points.last() {
        points.pop();
    }
    points
}
fn ordered(mut p: MultiPolygon<f64>) -> Vec<Polygon<f64>> {
    p.0.sort_by(|a, b| {
        b.unsigned_area()
            .total_cmp(&a.unsigned_area())
            .then_with(|| {
                let a = a.exterior().0[0];
                let b = b.exterior().0[0];
                a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y))
            })
    });
    p.0
}
impl App {
    pub(super) fn cad_load_slab_pair(&self, ids: &[u64]) -> Option<[u64; 2]> {
        let [a, b] = *ids else { return None };
        let a = self.view_contour(a)?;
        let b = self.view_contour(b)?;
        match (a.kind, b.kind) {
            (Kind::LoadArea | Kind::LoadLine, Kind::Slab) => Some([a.id, b.id]),
            (Kind::Slab, Kind::LoadArea | Kind::LoadLine) => Some([b.id, a.id]),
            _ => None,
        }
    }

    fn cad_boolean_compatible(
        &self,
        a: &Contour,
        b: &Contour,
        op: BooleanOp,
    ) -> Result<(), String> {
        if a.kind != b.kind
            || self.building.owner(a.id) != self.building.owner(b.id)
            || (self.source_heights(a)[0] - self.source_heights(b)[0]).abs() > 1e-6
        {
            return Err("Нужны области одного типа, этажа и уровня".into());
        }
        if op == BooleanOp::Difference {
            return Ok(());
        }
        let normalize = |c: &Contour| {
            let mut c = c.clone();
            c.id = 0;
            c.name.clear();
            c.points.clear();
            c.curves.clear();
            c.placement.floor_group = None;
            if let Some(load) = &mut c.load {
                load.name.clear();
            }
            c
        };
        let section = |id| {
            self.stiffnesses.resolved_entry_for(id, 0).map(|mut e| {
                e.name.clear();
                e.family = e.family.section_family();
                e.width_mm = 0.;
                e
            })
        };
        if normalize(a) != normalize(b)
            || section(a.id) != section(b.id)
            || self.stiffnesses.material_id(a.id) != self.stiffnesses.material_id(b.id)
            || self.stiffnesses.design_id(a.id) != self.stiffnesses.design_id(b.id)
        {
            return Err("Для этой операции свойства областей должны совпадать: сечение, материал, загружение, направление и интенсивность. Разность сохраняет свойства A".into());
        }
        Ok(())
    }
    pub(super) fn cad_boolean(&mut self, ids: &[u64], op: BooleanOp) -> Result<(), String> {
        if !self.cad_ready() {
            return Err("Завершите текущую операцию".into());
        }
        if op != BooleanOp::Union && ids.len() != 2 {
            return Err("Для этой операции выберите ровно две области".into());
        }
        let trim = self.cad_load_slab_pair(ids);
        if trim.is_some() && op != BooleanOp::Intersection {
            return Err("Для подрезки нагрузки по плите используйте «Пересечение»".into());
        }
        let ids = trim.as_ref().map_or(ids, |pair| pair.as_slice());
        let mut groups = std::collections::BTreeSet::new();
        let mut roots = Vec::new();
        for &id in ids {
            let c = self
                .contours
                .iter()
                .find(|c| c.id == id && self.selectable(c))
                .ok_or("Выберите видимые плиты или площадные нагрузки")?;
            if groups.insert(c.placement.floor_group.unwrap_or(c.id)) {
                roots.push(id);
            }
        }
        let [base, _, ..] = roots.as_slice() else {
            return Err("Выберите две или больше разных областей".into());
        };
        let floors = if let Some([load, slab]) = trim {
            let slabs = self.cad_members(slab)?;
            self.cad_members(load)?
                .into_iter()
                .map(|load| {
                    let floor = self.building.owner(load.id);
                    let slab = slabs
                        .iter()
                        .find(|s| self.building.owner(s.id) == floor)
                        .ok_or("На каждом связанном этаже нагрузки нужна плита для подрезки")?;
                    model::valid(&slab.points)?;
                    Ok((load.id, vec![load, slab.clone()]))
                })
                .collect::<Result<BTreeMap<_, _>, String>>()?
        } else {
            self.cad_members_by_floor(*base, &roots[1..])?
        };
        if trim.is_some() && floors[base][0].kind == Kind::LoadLine {
            return self.cad_trim_line_load(*base, floors);
        }
        let mut removed = std::collections::BTreeSet::new();
        for areas in floors.values() {
            let a = &areas[0];
            for root in areas
                .iter()
                .take(if trim.is_some() { 1 } else { areas.len() })
            {
                self.cad_editable(root, false)?;
                if !matches!(root.kind, Kind::Slab | Kind::LoadArea) || root.parent.is_some() {
                    return Err("Выберите плиты или площадные нагрузки".into());
                }
                model::validate_candidate(&self.contours, root)?;
                if root.id != a.id {
                    self.cad_boolean_compatible(a, root, op)?;
                }
                removed.insert(root.id);
                for child in self.contours.iter().filter(|c| c.parent == Some(root.id)) {
                    if child.kind
                        != if root.kind == Kind::Slab {
                            Kind::Hole
                        } else {
                            Kind::LoadHole
                        }
                    {
                        return Err("У области есть зависимые объекты. Сначала перенесите области КЭ, сбора нагрузок и другие вложенные объекты".into());
                    }
                    self.cad_editable(child, false)?;
                    removed.insert(child.id);
                }
            }
        }
        if self.contours.iter().any(|c| {
            c.placement
                .cut_source
                .is_some_and(|id| removed.contains(&id))
                || c.placement
                    .rigid_link_targets
                    .is_some_and(|ids| ids.iter().any(|id| removed.contains(id)))
                || (!removed.contains(&c.id) && c.parent.is_some_and(|id| removed.contains(&id)))
        }) {
            return Err("На области или их отверстия ссылаются другие объекты".into());
        }
        let mut candidate: Vec<_> = self
            .contours
            .iter()
            .filter(|c| !removed.contains(&c.id))
            .cloned()
            .collect();
        let mut next = self.next_id;
        let mut assignments = Vec::new();
        let mut selected = Vec::new();
        let mut group_ids = std::collections::BTreeMap::new();
        let mut expected_shape = None;
        let mut linked_geometry: Option<Vec<(Kind, bool, Polygon<f64>)>> = None;
        for areas in floors.values() {
            let a = &areas[0];
            let start = candidate.len();
            let root_ids = areas
                .iter()
                .take(if trim.is_some() { 1 } else { areas.len() })
                .map(|c| c.id)
                .collect::<std::collections::BTreeSet<_>>();
            let children: Vec<_> = self
                .contours
                .iter()
                .filter(|c| c.parent.is_some_and(|id| root_ids.contains(&id)))
                .collect();
            let material = |c: &Contour| {
                if c.kind == Kind::LoadArea {
                    return model::load_area_material(&self.contours, c);
                }
                model::slab_material(
                    c,
                    children
                        .iter()
                        .copied()
                        .filter(|h| h.parent == Some(c.id) && !h.placement.ignore_opening),
                )
            };
            let result = if let [a, b] = areas.as_slice() {
                if trim.is_some() {
                    material(a).intersection(&polygon(&b.points))
                } else {
                    op.apply(&material(a), &material(b))
                }
            } else {
                let polygons: Vec<_> = areas
                    .iter()
                    .flat_map(|c| material(c).0)
                    .map(|p| p.orient(Direction::Default))
                    .collect();
                unary_union(&polygons)
            };
            let result = ordered(result);
            if trim.is_some() && result.is_empty() {
                return Err("Нагрузка и контур плиты не имеют общей площади".into());
            }
            let mut shape = Vec::new();
            for (index, poly) in result.iter().enumerate() {
                let mut root = a.clone();
                if index != 0 {
                    root.id = next;
                    next += 1;
                    assignments.push((root.id, a.id));
                }
                root.points = ring(poly.exterior());
                root.curves.clear();
                if floors.len() > 1 && index != 0 {
                    root.placement.floor_group =
                        Some(*group_ids.entry((index, 0)).or_insert(root.id));
                }
                if a.id == *base {
                    selected.push(root.id);
                }
                let root_id = root.id;
                candidate.push(root);
                let mut holes = Vec::new();
                for r in poly.interiors() {
                    let points = ring(r);
                    let matching = children.iter().find(|h| {
                        !h.placement.ignore_opening
                            && polygon(&h.points).xor(&polygon(&points)).unsigned_area() < 1e-6
                    });
                    let mut h = matching.map(|h| (**h).clone()).unwrap_or_else(|| {
                        let mut h = a.clone();
                        h.kind = if a.kind == Kind::Slab {
                            Kind::Hole
                        } else {
                            Kind::LoadHole
                        };
                        h.name.clear();
                        h.placement.floor_group = None;
                        h
                    });
                    h.id = next;
                    next += 1;
                    if let Some(old) = matching {
                        assignments.push((h.id, old.id));
                    }
                    h.points = points;
                    h.curves.clear();
                    h.placement.ignore_opening = false;
                    holes.push(h);
                }
                // Inactive openings remain inactive metadata, clipped to their surviving area.
                let inactive_openings = areas
                    .iter()
                    .filter(|c| c.id == a.id || trim.is_none() && op != BooleanOp::Difference)
                    .flat_map(|c| {
                        children
                            .iter()
                            .copied()
                            .filter(|h| h.placement.ignore_opening && h.parent == Some(c.id))
                    });
                for old in inactive_openings {
                    for piece in ordered(polygon(&old.points).intersection(poly)) {
                        if !piece.interiors().is_empty() {
                            return Err("Не удалось сохранить отключённое отверстие: сложная вложенная геометрия".into());
                        }
                        let mut h = old.clone();
                        h.id = next;
                        next += 1;
                        assignments.push((h.id, old.id));
                        h.points = ring(piece.exterior());
                        h.curves.clear();
                        holes.push(h);
                    }
                }
                shape.push(holes.len());
                for (hole_index, mut h) in holes.into_iter().enumerate() {
                    h.parent = Some(root_id);
                    h.placement.floor_group = if floors.len() > 1 {
                        Some(*group_ids.entry((index, hole_index + 1)).or_insert(h.id))
                    } else {
                        None
                    };
                    candidate.push(h);
                }
            }
            if expected_shape.as_ref().is_some_and(|s| s != &shape) {
                return Err("На связанных этажах получилась разная топология. Сначала разделите связь этажей".into());
            }
            let geometry: Vec<_> = candidate[start..]
                .iter()
                .map(|c| (c.kind, c.placement.ignore_opening, polygon(&c.points)))
                .collect();
            if linked_geometry.as_ref().is_some_and(|old| {
                old.iter()
                    .zip(&geometry)
                    .any(|(a, b)| a.0 != b.0 || a.1 != b.1 || a.2.xor(&b.2).unsigned_area() > 1e-6)
            }) {
                return Err("На связанных этажах получилась разная геометрия. Сначала разделите связь этажей".into());
            }
            linked_geometry = Some(geometry);
            expected_shape = Some(shape);
        }
        self.cad_edit.operation = None;
        self.cad_commit(candidate, &assignments, next, selected)?;
        self.status = format!(
            "{}: областей на этаже — {}. Ctrl+Z — отменить",
            if trim.is_some() {
                "Подрезка нагрузки"
            } else {
                "Булева операция"
            },
            expected_shape.map_or(0, |s| s.len())
        );
        Ok(())
    }

    fn cad_trim_line_load(
        &mut self,
        primary: u64,
        floors: BTreeMap<u64, Vec<Contour>>,
    ) -> Result<(), String> {
        let mut candidate = self.contours.clone();
        let mut assignments = Vec::new();
        let mut next = self.next_id;
        let mut selected = Vec::new();
        let mut groups = Vec::new();
        let mut previous = None;
        for pair in floors.values() {
            let load = &pair[0];
            self.cad_editable(load, true)?;
            let mask = polygon(&pair[1].points);
            let closed = load.closed();
            let mut path = load.points.clone();
            if closed {
                path.push(path[0]);
            }
            let mut pieces: Vec<Vec<Point>> = Vec::new();
            for edge in path.windows(2) {
                for [a, b] in
                    crate::plan_trace::intersections::clip_segment(&mask, [edge[0], edge[1]])
                {
                    if let Some(last) = pieces.last_mut().filter(|part| part.last() == Some(&a)) {
                        last.push(b);
                    } else {
                        pieces.push(vec![a, b]);
                    }
                }
            }
            if pieces.is_empty() {
                return Err("Линейная нагрузка не пересекает контур плиты".into());
            }
            if closed
                && pieces.len() > 1
                && pieces[0].first() == pieces.last().and_then(|part| part.last())
            {
                let first = pieces.remove(0);
                pieces.last_mut().unwrap().extend(first.into_iter().skip(1));
                pieces.rotate_right(1);
            }
            if previous.as_ref().is_some_and(|old| old != &pieces) {
                return Err("На связанных этажах получилась разная геометрия. Сначала разделите связь этажей".into());
            }
            previous = Some(pieces.clone());
            let unmodified = pieces.len() == 1 && pieces[0] == path;
            for (i, mut points) in pieces.into_iter().enumerate() {
                let mut part = load.clone();
                if !unmodified {
                    let closed = points.len() > 2 && points.first() == points.last();
                    if closed {
                        points.pop();
                    }
                    part.points = points;
                    part.curves.clear();
                    part.load
                        .as_mut()
                        .ok_or("У линии не заданы параметры нагрузки")?
                        .closed = closed;
                }
                if i == 0 {
                    *candidate.iter_mut().find(|c| c.id == load.id).unwrap() = part;
                } else {
                    part.id = next;
                    next += 1;
                    if floors.len() > 1 {
                        if groups.len() < i {
                            groups.push(part.id);
                        }
                        part.placement.floor_group = Some(groups[i - 1]);
                    }
                    assignments.push((part.id, load.id));
                    candidate.push(part);
                }
                if load.id == primary {
                    selected.push(if i == 0 { load.id } else { next - 1 });
                }
            }
        }
        self.cad_edit.operation = None;
        self.cad_commit(candidate, &assignments, next, selected)
    }
}
