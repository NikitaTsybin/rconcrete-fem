//! Ribbon CAD operations; preview never changes the model, commit is one undo.
use super::*;
#[path = "cad_boolean.rs"]
mod boolean_ops;
pub(super) use boolean_ops::BooleanOp;
#[path = "cad_geometry.rs"]
mod geometry_ops;
#[cfg(test)]
#[path = "cad_split_inheritance_tests.rs"]
mod split_tests;
#[cfg(test)]
#[path = "cad_edit_tests.rs"]
mod tests;
#[path = "cad_edit_ui.rs"]
mod ui;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tool {
    Fillet,
    Offset,
    RemoveVertices,
}
#[derive(Clone, Copy)]
pub(super) struct Hit {
    id: u64,
    segment: usize,
    point: Point,
    z: f64,
}
#[derive(Clone)]
pub(super) struct Operation {
    tool: Tool,
    first: Option<Hit>,
}
pub(super) struct State {
    pub operation: Option<Operation>,
    radius: f64,
    distance: f64,
    copy: bool,
    boolean_base: Option<u64>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            operation: None,
            radius: 0.,
            distance: 100.,
            copy: true,
            boolean_base: None,
        }
    }
}
fn linear_kind(k: Kind) -> bool {
    matches!(
        k,
        Kind::Support
            | Kind::Beam
            | Kind::Auxiliary
            | Kind::Axis
            | Kind::LoadLine
            | Kind::Restraint
            | Kind::Triangulation
    )
}

impl App {
    fn cad_shape_editable(&self, c: &Contour) -> bool {
        !self.generator_readonly(c.id)
            && !self.is_kind_locked(c.kind)
            && c.placement.cut_source.is_none()
            && c.placement.rigid_link_targets.is_none()
            && c.grid.is_none()
            && c.points.len() >= 2
            && !matches!(
                c.kind,
                Kind::Column
                    | Kind::RigidLink
                    | Kind::WallOpening
                    | Kind::Foundation
                    | Kind::LoadPoint
                    | Kind::PointRestraint
            )
    }
    fn cad_ready(&self) -> bool {
        !self.input_locked
            && self.analysis_job.is_none()
            && self.mesh_job.is_none()
            && self.drag.is_none()
            && self.mode.is_none()
            && self.arc_placement.is_none()
            && self.scaling_op.is_none()
            && self.clipboard_op.is_none()
            && self.property_copy.is_none()
            && !self.measurements.active
    }
    fn cad_editable(&self, c: &Contour, topology: bool) -> Result<(), String> {
        if self.input_locked || self.analysis_job.is_some() || self.mesh_job.is_some() {
            return Err("Исходные данные заблокированы".into());
        }
        if !self.cad_shape_editable(c)
            || self.is_kind_locked(c.kind)
            || self.movement_locked_contours().contains(&c.id)
        {
            return Err("Объект или его перемещение заблокированы".into());
        }
        if c.grid.is_some()
            || c.points.len() < 2
            || matches!(
                c.kind,
                Kind::Column
                    | Kind::RigidLink
                    | Kind::WallOpening
                    | Kind::Foundation
                    | Kind::LoadPoint
                    | Kind::PointRestraint
            )
        {
            return Err("Операция недоступна для этого типа объекта".into());
        }
        if topology
            && (!linear_kind(c.kind)
                || self.contours.iter().any(|d| {
                    d.parent == Some(c.id)
                        || d.placement.cut_source == Some(c.id)
                        || d.placement
                            .rigid_link_targets
                            .is_some_and(|ids| ids.contains(&c.id))
                }))
        {
            return Err(
                "Для этой операции нужен линейный объект без зависимых отверстий или АЖТ".into(),
            );
        }
        Ok(())
    }
    fn cad_members(&self, id: u64) -> Result<Vec<Contour>, String> {
        let source = self
            .contours
            .iter()
            .find(|c| c.id == id)
            .ok_or("Объект удалён")?;
        Ok(self
            .contours
            .iter()
            .filter(|c| {
                c.id == id
                    || source
                        .placement
                        .floor_group
                        .is_some_and(|g| c.placement.floor_group == Some(g))
            })
            .cloned()
            .collect())
    }
    fn cad_pair_members(&self, a: u64, b: u64) -> Result<Vec<(Contour, Contour)>, String> {
        if a == b {
            return Err("Выберите два разных объекта".into());
        }
        let a = self.cad_members(a)?;
        let b = self.cad_members(b)?;
        if a.len() != b.len() {
            return Err("У объединяемых объектов должны совпадать списки этажей".into());
        }
        a.into_iter()
            .map(|a| {
                let matches = b
                    .iter()
                    .filter(|b| self.building.owner(a.id) == self.building.owner(b.id))
                    .collect::<Vec<_>>();
                if matches.len() != 1 {
                    return Err("У объединяемых объектов должны совпадать списки этажей".into());
                }
                Ok((a, matches[0].clone()))
            })
            .collect()
    }
    fn cad_members_by_floor(
        &self,
        primary: u64,
        others: &[u64],
    ) -> Result<BTreeMap<u64, Vec<Contour>>, String> {
        let mut by_floor = BTreeMap::new();
        for &id in others {
            for (a, b) in self.cad_pair_members(primary, id)? {
                by_floor.entry(a.id).or_insert_with(|| vec![a]).push(b);
            }
        }
        Ok(by_floor)
    }
    fn cad_compatible(&self, a: &Contour, b: &Contour) -> Result<(), String> {
        self.cad_editable(a, true)?;
        self.cad_editable(b, true)?;
        self.cad_join_properties(a, b)
    }
    fn cad_join_properties(&self, a: &Contour, b: &Contour) -> Result<(), String> {
        if a.kind != b.kind || a.closed() || b.closed() {
            return Err("Выберите незамкнутые объекты одного типа".into());
        }
        if self.building.owner(a.id) != self.building.owner(b.id) {
            return Err("Объекты должны находиться на одном этаже".into());
        }
        let mut pa = a.placement.clone();
        let mut pb = b.placement.clone();
        pa.floor_group = None;
        pb.floor_group = None;
        if a.is_free_beam() && b.is_free_beam() {
            pa.beam_z_mm = None;
            pb.beam_z_mm = None;
            pa.slab = pb.slab;
        }
        let section = |id| {
            self.stiffnesses.resolved_entry_for(id, 0).map(|e| {
                let mut e = e.clone();
                e.name.clear();
                e.family = e.family.section_family();
                if e.family.is_plate() {
                    e.width_mm = 0.;
                }
                e
            })
        };
        let load = |c: &Contour| {
            c.load.clone().map(|mut l| {
                l.name.clear();
                l
            })
        };
        if pa != pb
            || a.parent != b.parent
            || a.mesh_size_mm != b.mesh_size_mm
            || a.column_angle != b.column_angle
            || a.restraint_mask != b.restraint_mask
            || a.calculate_effective_length != b.calculate_effective_length
            || a.refinement != b.refinement
            || a.auxiliary_style != b.auxiliary_style
            || load(a) != load(b)
            || section(a.id) != section(b.id)
            || self.stiffnesses.material_id(a.id) != self.stiffnesses.material_id(b.id)
            || self.stiffnesses.design_id(a.id) != self.stiffnesses.design_id(b.id)
        {
            return Err("Сечения, материалы или свойства объектов различаются".into());
        }
        Ok(())
    }
    fn cad_commit(
        &mut self,
        candidate: Vec<Contour>,
        new_sources: &[(u64, u64)],
        next: u64,
        selection: Vec<u64>,
    ) -> Result<(), String> {
        let original = self
            .contours
            .iter()
            .map(|c| (c.id, c))
            .collect::<BTreeMap<_, _>>();
        let changed = candidate
            .iter()
            .filter(|c| original.get(&c.id).copied() != Some(*c))
            .map(|c| c.id)
            .collect::<std::collections::BTreeSet<_>>();
        for c in candidate
            .iter()
            .filter(|c| changed.contains(&c.id) || c.parent.is_some_and(|p| changed.contains(&p)))
        {
            model::validate_candidate(&candidate, c)?;
        }
        if candidate == self.contours {
            return Ok(());
        }
        let assignments = new_sources
            .iter()
            .map(|&(id, source)| {
                (
                    id,
                    self.building.owner(source),
                    [
                        self.stiffnesses.assignments.get(&source).copied(),
                        self.stiffnesses.contour_materials.get(&source).copied(),
                        self.stiffnesses.contour_designs.get(&source).copied(),
                    ],
                )
            })
            .collect::<Vec<_>>();
        self.push_contour_property_undo();
        self.contours = candidate;
        self.next_id = next;
        let ids = self
            .contours
            .iter()
            .map(|c| c.id)
            .collect::<std::collections::BTreeSet<_>>();
        for map in [
            &mut self.stiffnesses.assignments,
            &mut self.stiffnesses.contour_materials,
            &mut self.stiffnesses.contour_designs,
        ] {
            map.retain(|id, _| ids.contains(id));
        }
        for (id, floor, values) in assignments {
            if self.building.enabled {
                self.building.contour_floors.insert(id, floor);
            }
            for (map, value) in [
                &mut self.stiffnesses.assignments,
                &mut self.stiffnesses.contour_materials,
                &mut self.stiffnesses.contour_designs,
            ]
            .into_iter()
            .zip(values)
            {
                if let Some(value) = value {
                    map.insert(id, value);
                }
            }
        }
        self.building_sync.floor_instances.clear();
        self.sync_building_objects();
        self.clear_mesh();
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        self.spatial.cache_reset();
        self.rebuild_index();
        self.select_ids(selection, egui::Modifiers::NONE);
        self.status = "Операция выполнена. Ctrl+Z — отменить".into();
        Ok(())
    }
    pub(super) fn cad_join_selected(&mut self) -> Result<(), String> {
        if !self.cad_ready() {
            return Err("Завершите текущее редактирование".into());
        }
        self.cad_edit.operation = None;
        let selected = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected)
            .collect::<std::collections::BTreeSet<_>>();
        let mut ids = Vec::new();
        let mut seen_groups = std::collections::BTreeSet::new();
        for id in selected {
            let contour = self
                .contours
                .iter()
                .find(|c| c.id == id && self.selectable(c))
                .ok_or("Скрытые или отфильтрованные объекты не участвуют в выборе")?;
            if contour
                .placement
                .floor_group
                .is_none_or(|group| seen_groups.insert(group))
            {
                ids.push(id);
            }
        }
        let [primary, _, ..] = ids.as_slice() else {
            return Err("Выделите два или больше разных незамкнутых объектов".into());
        };
        let contours_by_floor = self.cad_members_by_floor(*primary, &ids[1..])?;
        let mut replacements = BTreeMap::new();
        for mut paths in contours_by_floor.into_values() {
            for c in &paths {
                self.cad_editable(c, true)?;
                if c.kind != paths[0].kind || c.closed() {
                    return Err("Выберите незамкнутые объекты одного типа".into());
                }
            }
            let order = contour_merge::chain_order(paths.iter().map(|c| {
                if c.kind == Kind::Beam {
                    let p = self.source_beam_path(c);
                    [p[0], *p.last().unwrap()]
                } else {
                    [c.points[0], *c.points.last().unwrap()].map(|p| [p[0], p[1], 0.])
                }
            }))?;
            for &(i, reverse) in &order {
                if reverse {
                    geometry_ops::reverse(&mut paths[i]);
                }
            }
            let first = &paths[0];
            for c in &paths[1..] {
                self.cad_join_properties(first, c)?;
                replacements.insert(c.id, None);
            }
            let merged = contour_merge::joined_paths(first, order.iter().map(|&(i, _)| &paths[i]))?;
            replacements.insert(first.id, Some(merged));
        }
        let candidate = self
            .contours
            .iter()
            .filter_map(|c| {
                replacements
                    .remove(&c.id)
                    .unwrap_or_else(|| Some(c.clone()))
            })
            .collect();
        self.cad_commit(candidate, &[], self.next_id, vec![*primary])
    }
    fn cad_split_selected(&mut self) -> Result<(), String> {
        if !self.cad_ready() {
            return Err("Завершите текущее редактирование".into());
        }
        self.cad_edit.operation = None;
        let selected = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected)
            .collect::<std::collections::BTreeSet<_>>();
        if selected.is_empty() {
            return Err("Выделите объекты для разбиения".into());
        }
        if selected.iter().any(|id| {
            self.contours
                .iter()
                .find(|c| c.id == *id)
                .is_none_or(|c| !self.selectable(c))
        }) {
            return Err("Скрытые или отфильтрованные объекты не участвуют в выборе".into());
        }
        let mut sources = BTreeMap::new();
        for &id in &selected {
            for c in self.cad_members(id)? {
                sources.insert(c.id, c);
            }
        }
        let mut candidate = self.contours.clone();
        let mut new_sources = vec![];
        let mut next = self.next_id;
        let mut selection = vec![];
        let mut groups = BTreeMap::new();
        for c in sources.values() {
            self.cad_editable(c, true)?;
            let mut parts = geometry_ops::split(c)?;
            for (i, p) in parts.iter_mut().enumerate() {
                p.id = if i == 0 {
                    c.id
                } else {
                    let id = next;
                    next = next.checked_add(1).ok_or("Исчерпаны номера объектов")?;
                    new_sources.push((id, c.id));
                    id
                };
                if let Some(group) = c.placement.floor_group {
                    p.placement.floor_group =
                        Some(*groups.entry((group, i)).or_insert(if i == 0 {
                            group
                        } else {
                            p.id
                        }));
                }
                if selected.contains(&c.id) {
                    selection.push(p.id);
                }
            }
            let index = candidate.iter().position(|p| p.id == c.id).unwrap();
            candidate.splice(index..=index, parts);
        }
        self.cad_commit(candidate, &new_sources, next, selection)
    }
    fn cad_fillet_pair(&self, a: Hit, b: Hit) -> Result<Vec<(u64, u64, Contour)>, String> {
        if [a.id, b.id].into_iter().any(|id| {
            self.contours
                .iter()
                .find(|c| c.id == id)
                .is_none_or(|c| !self.selectable(c))
        }) {
            return Err("Выберите видимые объекты, разрешённые фильтром".into());
        }
        if a.id == b.id {
            return self
                .cad_members(a.id)?
                .into_iter()
                .map(|c| {
                    self.cad_editable(&c, false)?;
                    let rounded = geometry_ops::fillet_corner(
                        &c,
                        a.segment,
                        b.segment,
                        self.cad_edit.radius,
                    )?;
                    Ok((c.id, c.id, rounded))
                })
                .collect();
        }
        let mut out = vec![];
        for (a_source, b_source) in self.cad_pair_members(a.id, b.id)? {
            self.cad_editable(&a_source, true)?;
            self.cad_editable(&b_source, true)?;
            let za = self.source_heights(&a_source);
            let zb = self.source_heights(&b_source);
            if a_source.kind != Kind::Beam
                && (za.len() != zb.len() || za.iter().zip(&zb).any(|(a, b)| (a - b).abs() > 1e-6))
            {
                return Err("Для сопряжения нужны одинаковые уровни объектов".into());
            }
            if a_source.kind == Kind::Beam
                && (self.source_beam_path(&a_source)[0][2] - self.source_beam_path(&b_source)[0][2])
                    .abs()
                    > 1e-6
            {
                return Err("Для сопряжения нужны одинаковые уровни балок".into());
            }
            for c in [&a_source, &b_source] {
                if c.is_free_beam() {
                    let z = c.placement.beam_z_mm.as_ref().unwrap();
                    if z.iter().any(|v| (v - z[0]).abs() > 1e-6) {
                        return Err("Сопряжение работает в плоскости XY; наклонную свободную балку сначала разбейте на сегменты".into());
                    }
                }
            }
            let (first, second, prepend) = geometry_ops::fillet(
                &a_source,
                a.segment,
                a.point,
                &b_source,
                b.segment,
                b.point,
                self.cad_edit.radius,
            )?;
            self.cad_compatible(&first, &second)?;
            let merged = contour_merge::joined_path(&first, &second, prepend)?;
            out.push((first.id, second.id, merged));
        }
        Ok(out)
    }
    fn cad_apply_fillet(&mut self, a: Hit, b: Hit) -> Result<(), String> {
        let changes = self.cad_fillet_pair(a, b)?;
        let mut candidate = self.contours.clone();
        for (keep, remove, c) in changes {
            *candidate.iter_mut().find(|c| c.id == keep).unwrap() = c;
            if remove != keep {
                candidate.retain(|c| c.id != remove);
            }
        }
        if candidate == self.contours {
            self.status = "Угол уже соответствует заданному сопряжению".into();
            return Ok(());
        }
        self.cad_commit(candidate, &[], self.next_id, vec![a.id])
    }
    fn cad_vertex_contours<'a>(
        &'a self,
        locked: &'a std::collections::BTreeSet<u64>,
    ) -> impl Iterator<Item = &'a Contour> {
        self.contours.iter().filter(|c| {
            self.is_selected(c.id)
                && self.selectable(c)
                && self.contour_editable(c.id)
                && !locked.contains(&c.id)
        })
    }
    fn cad_can_remove_vertices(&self) -> bool {
        let locked = self.movement_locked_contours();
        let mut selected = self.cad_vertex_contours(&locked);
        selected.any(|c| (0..c.handles().len()).any(|index| c.can_remove(index)))
    }
    fn cad_remove_vertex(&mut self, id: u64, index: usize) -> Result<(), String> {
        let locked = self.movement_locked_contours();
        if !self.cad_ready() || !self.cad_vertex_contours(&locked).any(|c| c.id == id) {
            return Err("Выберите доступную вершину выделенного контура".into());
        }
        let mut members = self.cad_members(id)?;
        for c in &mut members {
            if locked.contains(&c.id)
                || self.generator_readonly(c.id)
                || self.is_kind_locked(c.kind)
                || c.placement.cut_source.is_some()
                || c.placement.rigid_link_targets.is_some()
            {
                return Err("Контур или связанный экземпляр заблокирован".into());
            }
            if !c.can_remove(index) {
                return Err("Эту вершину нельзя удалить".into());
            }
            let old_foundation = (c.kind == Kind::Foundation).then(|| c.clone());
            c.change_handle(index, false)?;
            if let Some(old) = old_foundation {
                c.foundation = Some(crate::plan_trace::foundation::remap_values(
                    &old,
                    c,
                    self.gravity,
                    self.load_units,
                ));
            }
        }
        let mut replacements = members
            .into_iter()
            .map(|c| (c.id, c))
            .collect::<BTreeMap<_, _>>();
        let candidate = self
            .contours
            .iter()
            .map(|c| replacements.remove(&c.id).unwrap_or_else(|| c.clone()))
            .collect();
        let selection = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected)
            .collect();
        self.cad_commit(candidate, &[], self.next_id, selection)?;
        self.status = format!("Объект {id}: вершина удалена. Ctrl+Z — отменить");
        Ok(())
    }
    fn cad_apply_offset(&mut self, hit: Hit, d: f64) -> Result<(), String> {
        if self
            .contours
            .iter()
            .find(|c| c.id == hit.id)
            .is_none_or(|c| !self.selectable(c))
        {
            return Err("Исходный объект скрыт или отфильтрован".into());
        }
        let members = self.cad_members(hit.id)?;
        let mut candidate = self.contours.clone();
        let mut next = self.next_id;
        let mut additions = vec![];
        let mut selected = vec![];
        let mut groups = BTreeMap::new();
        for c in members {
            self.cad_editable(&c, false)?;
            let mut result = geometry_ops::offset(&c, d)?;
            if self.cad_edit.copy {
                // Include nested openings; their coordinates stay fixed for an
                // offset of the outer boundary, just as for a separate polyline.
                let mut descendants = std::collections::BTreeSet::from([c.id]);
                loop {
                    let old = descendants.len();
                    for child in &self.contours {
                        if child.parent.is_some_and(|id| descendants.contains(&id)) {
                            descendants.insert(child.id);
                        }
                    }
                    if old == descendants.len() {
                        break;
                    }
                }
                let mut idmap = BTreeMap::new();
                for id in descendants {
                    let new = next;
                    next = next.checked_add(1).ok_or("Исчерпаны номера объектов")?;
                    idmap.insert(id, new);
                    additions.push((new, id));
                }
                result.id = idmap[&c.id];
                if let Some(group) = c.placement.floor_group {
                    result.placement.floor_group = Some(*groups.entry(group).or_insert(result.id));
                }
                if c.id == hit.id {
                    selected.push(result.id);
                }
                let mut old_copies = vec![];
                let mut new_copies = vec![];
                for source in self.contours.iter().filter(|p| idmap.contains_key(&p.id)) {
                    let mut old = source.clone();
                    old.id = idmap[&source.id];
                    if let Some(parent) = old.parent {
                        old.parent = idmap.get(&parent).copied().or(Some(parent));
                    }
                    old.placement.floor_group = source
                        .placement
                        .floor_group
                        .map(|g| *groups.entry(g).or_insert(old.id));
                    let new = if source.id == c.id {
                        result.clone()
                    } else {
                        old.clone()
                    };
                    old_copies.push(old);
                    new_copies.push(new);
                }
                self.remap_wall_opening_children(&old_copies, &mut new_copies)?;
                candidate.extend(new_copies);
            } else {
                *candidate.iter_mut().find(|p| p.id == c.id).unwrap() = result;
                if c.id == hit.id {
                    selected.push(c.id);
                }
            }
        }
        if !self.cad_edit.copy {
            self.remap_wall_opening_children(&self.contours, &mut candidate)?;
        }
        self.cad_commit(candidate, &additions, next, selected)
    }
    pub(super) fn cad_tool(&self) -> Option<Tool> {
        self.cad_edit.operation.as_ref().map(|op| op.tool)
    }

    pub(super) fn run_cad_command(&mut self, command: command_line::Command) {
        use command_line::Command;
        if !self.cad_ready() {
            return;
        }
        self.cad_edit.operation = None;
        self.note_command(command);
        let result = match command {
            Command::Join => self.cad_join_selected(),
            Command::Split => self.cad_split_selected(),
            Command::Area(op) => {
                let ids = self
                    .selection_ids
                    .iter()
                    .copied()
                    .chain(self.selected)
                    .collect::<std::collections::BTreeSet<_>>();
                let base = self
                    .cad_edit
                    .boolean_base
                    .filter(|id| ids.contains(id))
                    .or_else(|| ids.first().copied());
                let ordered = base
                    .into_iter()
                    .chain(ids.into_iter().filter(|id| Some(*id) != base))
                    .collect::<Vec<_>>();
                self.cad_boolean(&ordered, op)
            }
            _ => unreachable!(),
        };
        if let Err(error) = result {
            self.status = error;
        }
        self.command_log(self.status.clone());
    }

    pub(super) fn cad_begin(&mut self, tool: Tool) {
        if tool != Tool::RemoveVertices
            && self
                .editing_view_frame()
                .is_some_and(|f| f.n[2].abs() < 0.5)
        {
            self.status = "Фаска и смещение этих контуров выполняются в плане XY".into();
            return;
        }
        if self.input_locked {
            self.status = "Исходные данные заблокированы".into();
            return;
        }
        if tool == Tool::RemoveVertices && !self.cad_can_remove_vertices() {
            self.status = "Выделите контуры с вершинами, которые можно удалить".into();
            return;
        }
        let ids = self
            .selection_ids
            .iter()
            .copied()
            .chain(self.selected)
            .collect::<Vec<_>>();
        self.cancel();
        self.select_ids(ids, egui::Modifiers::NONE);
        self.cad_edit.operation = Some(Operation { tool, first: None });
        self.ribbon_tab = RibbonTab::Edit;
        self.status = match tool {
            Tool::Fillet => "Фаска: выберите первый прямой сегмент",
            Tool::Offset => "Смещение: выберите объект, затем сторону",
            Tool::RemoveVertices => {
                "Щёлкайте по вершинам выделенных контуров. Enter/Esc — завершить"
            }
        }
        .into();
        self.note_command(match tool {
            Tool::Fillet => command_line::Command::Fillet,
            Tool::Offset => command_line::Command::Offset,
            Tool::RemoveVertices => command_line::Command::RemoveVertices,
        });
    }
}
