use super::*;
use tables::{next_id, take_id};

#[derive(Default)]
struct Added {
    contours: usize,
    floors: usize,
    cases: usize,
    combinations: usize,
    properties: usize,
    underlays: BTreeSet<u64>,
    views: BTreeSet<u64>,
    dimensions: BTreeSet<u64>,
    skipped: usize,
}
impl Added {
    fn changed(&self) -> bool {
        self.contours
            + self.floors
            + self.cases
            + self.combinations
            + self.properties
            + self.underlays.len()
            + self.views.len()
            + self.dimensions.len()
            > 0
    }
    fn status(&self) -> String {
        let fields = [
            ("объектов", self.contours),
            ("этажей", self.floors),
            ("загружений", self.cases),
            ("сочетаний", self.combinations),
            ("свойств", self.properties),
            ("подложек", self.underlays.len()),
            ("видов", self.views.len()),
            ("размеров", self.dimensions.len()),
        ];
        let mut entries: Vec<_> = fields
            .into_iter()
            .filter(|&(_, n)| n > 0)
            .map(|(label, n)| format!("{label} {n}"))
            .collect();
        if self.skipped > 0 {
            entries.push(format!("пропущено из-за этажей: {}", self.skipped));
        }
        if entries.is_empty() {
            return "Выбранные справочники уже есть в текущем проекте".into();
        }
        format!(
            "Импорт FEM: {}{}",
            entries.join(", "),
            if self.changed() {
                ". Ctrl+Z — отменить"
            } else {
                ""
            }
        )
    }
}

pub(in crate::plan_trace::app) struct Undo {
    pub cases: Vec<LoadCase>,
    pub combinations: Vec<Combination>,
    pub stiffness: Library,
    pub underlays: BTreeSet<u64>,
    pub views: BTreeSet<u64>,
    pub dimensions: BTreeSet<u64>,
}

fn map_floors(
    source: &Building,
    target: &mut Building,
    options: &Options,
) -> Result<BTreeMap<u64, u64>, String> {
    let dst = sorted_floors(target);
    let target_count = dst.len();
    let mut missing = Vec::new();
    let mut mapping = BTreeMap::new();
    for (i, f) in sorted_floors(source).into_iter().enumerate() {
        if let Some(g) = paired_floor(f, i, &dst, options.floor_match) {
            mapping.insert(f.id, g.id);
        } else if options.add_missing {
            missing.push(f);
        }
    }
    let mut counter = next_id(target.floors.iter().map(|f| f.id))?;
    for f in missing {
        if target
            .floors
            .iter()
            .any(|g| (g.elevation_mm - f.elevation_mm).abs() < 100.)
        {
            return Err(format!("Нельзя добавить этаж «{}» на отметке {} мм: другой этаж расположен ближе 100 мм. Проверьте способ совмещения.", f.name, f.elevation_mm));
        }
        let id = take_id(&mut counter)?;
        target.floors.push(Floor { id, ..f.clone() });
        mapping.insert(f.id, id);
    }
    target.enabled |= target.floors.len() > target_count;
    target.validate()?;
    Ok(mapping)
}

fn contour_refs(c: &Contour) -> impl Iterator<Item = u64> {
    c.parent
        .into_iter()
        .chain(c.placement.rigid_link_targets.into_iter().flatten())
}

fn contour_selection(
    source: &Project,
    options: &Options,
    floors: &BTreeMap<u64, u64>,
) -> (BTreeSet<u64>, usize) {
    let eligible =
        |c: &Contour| c.kind == Kind::Axis || floors.contains_key(&source.building.owner(c.id));
    let by_id: BTreeMap<_, _> = source.contours.iter().map(|c| (c.id, c)).collect();
    let mut selected = BTreeSet::new();
    let mut skipped = 0;
    for c in source.contours.iter().filter(|c| {
        c.placement.cut_source.is_none() && options.categories.contains(&contour_category(c))
    }) {
        if !eligible(c)
            || contour_refs(c).any(|id| by_id.get(&id).is_none_or(|target| !eligible(target)))
        {
            skipped += 1;
        } else {
            selected.insert(c.id);
            selected.extend(contour_refs(c));
        }
    }
    // Importing the space and its template will regenerate this derived load.
    selected.retain(|id| {
        by_id[id].placement.space_load.is_none_or(|[space, _]| {
            !options.categories.contains(&Spaces) || !by_id.get(&space).is_some_and(|c| eligible(c))
        })
    });
    let unbound: Vec<_> = selected
        .iter()
        .copied()
        .filter(|id| contour_refs(by_id[id]).any(|r| !selected.contains(&r)))
        .collect();
    for id in unbound {
        selected.remove(&id);
    }
    (selected, skipped)
}

fn project_extent(p: &Project, floor: u64) -> [f64; 2] {
    if p.building.enabled {
        p.building.extent(floor)
    } else {
        [0., p.building.floors[0].height_mm]
    }
}

fn preserve_existing_levels(target: &mut Project, before: &Building) {
    for c in &mut target.contours {
        if c.kind == Kind::Axis {
            continue;
        }
        let floor = before.owner(c.id);
        let old = if before.enabled {
            before.extent(floor)
        } else {
            [0., before.floors[0].height_mm]
        };
        let new = if target.building.enabled {
            target.building.extent(floor)
        } else {
            old
        };
        if old == new && before.enabled == target.building.enabled {
            continue;
        }
        let placement = &mut c.placement;
        if !before.enabled
            && (c.kind == Kind::Column || c.kind == Kind::Support && placement.levels_default())
        {
            let [bottom, top] = target.settings.support_height.extent();
            placement.bottom = model::LevelRef {
                anchor: model::LevelAnchor::Bottom,
                offset_mm: bottom - new[0],
            };
            placement.top = model::LevelRef {
                anchor: model::LevelAnchor::Top,
                offset_mm: top - new[1],
            };
        } else {
            placement.bottom.offset_mm += placement.bottom.z(old) - placement.bottom.z(new);
            placement.top.offset_mm += placement.top.z(old) - placement.top.z(new);
        }
        if let Some(top) = &mut placement.space_top {
            top.offset_mm += top.z(old) - top.z(new);
        }
        let slab_z = if !before.enabled && !matches!(c.kind, Kind::Beam | Kind::Space) {
            0.
        } else {
            placement.slab.z(old)
        };
        placement.slab.offset_mm += slab_z - placement.slab.z(new);
    }
}

fn copy_contours(
    source: &Project,
    target: &mut Project,
    selected: BTreeSet<u64>,
    floor_ids: &BTreeMap<u64, u64>,
    cases: &BTreeMap<u64, u64>,
    space_types: &BTreeMap<u64, u64>,
    options: &Options,
) -> Result<usize, String> {
    let mut counter =
        next_id(target.contours.iter().map(|c| c.id))?.max(target.settings.counters[0]);
    let ids: BTreeMap<_, _> = selected
        .iter()
        .map(|&id| Ok((id, take_id(&mut counter)?)))
        .collect::<Result<_, String>>()?;
    let mapped = |id| {
        ids.get(&id)
            .copied()
            .ok_or_else(|| format!("Не удалось сопоставить связанный объект № {id}"))
    };
    let mut groups = BTreeMap::<u64, (u64, usize)>::new();
    for c in source.contours.iter().filter(|c| selected.contains(&c.id)) {
        if let Some(group) = c.placement.floor_group {
            groups.entry(group).or_insert((ids[&c.id], 0)).1 += 1;
        }
    }
    for c in source.contours.iter().filter(|c| selected.contains(&c.id)) {
        let mut imported = c.clone();
        imported.id = ids[&c.id];
        imported.parent = c.parent.map(mapped).transpose()?;
        imported.placement.floor_group = c.placement.floor_group.and_then(|g| {
            let (first, count) = groups[&g];
            (count > 1).then_some(first)
        });
        imported.placement.rigid_link_targets =
            if let Some([column, wall]) = c.placement.rigid_link_targets {
                Some([mapped(column)?, mapped(wall)?])
            } else {
                None
            };
        imported.placement.space_load = None;
        imported.placement.automatic_wind = false;
        imported.placement.space_type_id = c
            .placement
            .space_type_id
            .and_then(|id| space_types.get(&id).copied());
        if let Some(load) = &mut imported.load {
            load.case_id = cases[&load.case_id];
        }
        if c.kind != Kind::Axis {
            let old_floor = source.building.owner(c.id);
            let new_floor = floor_ids[&old_floor];
            let old = project_extent(source, old_floor);
            let new = project_extent(target, new_floor);
            let delta = new[0] - old[0];
            if let Some(z) = &mut imported.placement.beam_z_mm {
                z.iter_mut().for_each(|z| *z += delta);
            }
            if !source.building.enabled && target.building.enabled {
                if c.kind == Kind::Column || c.kind == Kind::Support && c.placement.levels_default()
                {
                    let [bottom, top] = source.settings.support_height.extent();
                    imported.placement.bottom.offset_mm = bottom;
                    imported.placement.top.offset_mm = top - (new[1] - new[0]);
                    imported.placement.bottom.anchor = model::LevelAnchor::Bottom;
                    imported.placement.top.anchor = model::LevelAnchor::Top;
                }
                if !matches!(c.kind, Kind::Beam | Kind::Space) {
                    imported.placement.slab = Default::default();
                }
            }
            target
                .building
                .contour_floors
                .insert(imported.id, new_floor);
        }
        target.contours.push(imported);
    }
    target.settings.counters[0] = counter;
    let library = target.stiffnesses.get_or_insert_with(Library::default);
    tables::copy_stiffness(
        source
            .stiffnesses
            .as_ref()
            .ok_or("В архиве не подготовлены жёсткости")?,
        library,
        &ids,
        options,
    )?;
    target.materials = library.resolve(&target.contours, Kind::Slab);
    target.settings.support_height.materials = library.resolve(&target.contours, Kind::Support);
    Ok(ids.len())
}

fn copy_annotations(
    source: &Project,
    target: &mut Project,
    floors: &BTreeMap<u64, u64>,
    options: &Options,
    added: &mut Added,
    underlay_minimum: u64,
) -> Result<(), String> {
    let mut required_views = BTreeSet::new();
    if options.categories.contains(&Underlays) {
        required_views.extend(source.building.underlay_views.values().copied());
    }
    let mut view_map = BTreeMap::new();
    let mut counter = next_id(target.settings.editing_views.items.iter().map(|v| v.id))?;
    for view in source
        .settings
        .editing_views
        .items
        .iter()
        .filter(|v| required_views.contains(&v.id) || options.categories.contains(&Views))
    {
        let id = take_id(&mut counter)?;
        target
            .settings
            .editing_views
            .items
            .push(editing_views::Definition { id, ..view.clone() });
        view_map.insert(view.id, id);
        added.views.insert(id);
    }
    if options.categories.contains(&Underlays) {
        let mut counter = next_id(target.underlays.iter().map(|u| u.id))?.max(underlay_minimum);
        for u in &source.underlays {
            let view = source
                .building
                .underlay_views
                .get(&u.id)
                .map(|id| view_map[id]);
            let src_floor = source
                .building
                .underlay_floors
                .get(&u.id)
                .copied()
                .unwrap_or(source.building.floors[0].id);
            let floor = floors.get(&src_floor).copied();
            if floor.is_none() && view.is_none() {
                added.skipped += 1;
                continue;
            }
            let id = take_id(&mut counter)?;
            target.underlays.push(Underlay { id, ..u.clone() });
            added.underlays.insert(id);
            if let Some(floor) = floor {
                target.building.underlay_floors.insert(id, floor);
            }
            if let Some(view) = view {
                target.building.underlay_views.insert(id, view);
            }
            if let Some(&z) = source.building.underlay_offsets.get(&u.id) {
                target.building.underlay_offsets.insert(id, z);
            }
            let prefix = format!("#{} · ", u.id);
            for (name, style) in source
                .layers
                .range(prefix.clone()..)
                .take_while(|(name, _)| name.starts_with(&prefix))
            {
                target
                    .layers
                    .insert(format!("#{id} · {}", &name[prefix.len()..]), style.clone());
            }
        }
    }
    if options.categories.contains(&Dimensions) {
        let mut counter = next_id(target.measurements.iter().map(|m| m.id))?;
        let source_levels = sorted_floors(&source.building);
        for m in &source.measurements {
            let mut m = m.clone();
            if let Some(spatial) = &mut m.spatial {
                let owner = source_levels
                    .iter()
                    .rev()
                    .find(|f| f.elevation_mm <= spatial.z[0] + 1e-5)
                    .copied()
                    .unwrap_or(source_levels[0]);
                let Some(&floor) = floors.get(&owner.id) else {
                    added.skipped += 1;
                    continue;
                };
                let delta = project_extent(target, floor)[0] - project_extent(source, owner.id)[0];
                spatial.z.iter_mut().for_each(|z| *z += delta);
            }
            m.id = take_id(&mut counter)?;
            added.dimensions.insert(m.id);
            target.measurements.push(m);
        }
    }
    Ok(())
}

impl App {
    pub(super) fn merge_fem_project(
        &mut self,
        source: &Project,
        options: &Options,
    ) -> Result<String, String> {
        if !self.project_merge_ready() {
            return Err("Завершите текущую операцию и снимите блокировку исходных данных".into());
        }
        let mut target = self.project_snapshot();
        target.settings.counters[0] =
            target.settings.counters[0].max(next_id([self.generator.max_reserved_id()])?);
        let old_building = target.building.clone();
        let mut added = Added::default();
        let floors = map_floors(&source.building, &mut target.building, options)?;
        added.floors = target.building.floors.len() - old_building.floors.len();
        preserve_existing_levels(&mut target, &old_building);
        let (selected, skipped) = contour_selection(source, options, &floors);
        added.skipped = skipped;
        if !target.building.enabled
            && source.building.enabled
            && source
                .contours
                .iter()
                .any(|c| c.kind != Kind::Axis && selected.contains(&c.id))
        {
            target.building.enabled = true;
            preserve_existing_levels(&mut target, &old_building);
        }
        let selected_contours = source.contours.iter().filter(|c| selected.contains(&c.id));
        let invalidate_mesh = added.floors > 0
            || old_building.enabled != target.building.enabled
            || selected_contours
                .clone()
                .any(|c| c.kind == Kind::Space || c.kind.affects_calculation());
        let mut space_types: BTreeSet<_> = selected_contours
            .clone()
            .filter(|c| c.kind == Kind::Space)
            .filter_map(|c| c.placement.space_type_id)
            .collect();
        if options.categories.contains(&SpaceTypes) {
            space_types.extend(source.spaces.types.keys().copied());
        }
        let mut cases: BTreeSet<_> = selected_contours
            .filter_map(|c| c.load.as_ref().map(|l| l.case_id))
            .collect();
        cases.extend(
            space_types
                .iter()
                .flat_map(|id| source.spaces.types[id].loads.iter().filter_map(|l| l.case)),
        );
        let copy_combos = options.categories.contains(&Combinations);
        if copy_combos || options.categories.contains(&Cases) {
            cases.extend(source.cases.iter().map(|c| c.id));
        }
        let case_ids = tables::copy_load_cases(source, &mut target, &cases, copy_combos)?;
        let type_ids = tables::copy_space_types(source, &mut target, &space_types, &case_ids)?;
        let props_count = |library: &Library| {
            library.entries.len() + library.elastic.len() + library.designs.len()
        };
        let old_count =
            props_count(target.stiffnesses.as_ref().unwrap()) + self.spaces.data.types.len();
        added.contours = copy_contours(
            source,
            &mut target,
            selected,
            &floors,
            &case_ids,
            &type_ids,
            options,
        )?;
        copy_annotations(
            source,
            &mut target,
            &floors,
            options,
            &mut added,
            next_id([self.generator.max_underlay_reference()])?,
        )?;
        added.properties = props_count(target.stiffnesses.as_ref().unwrap())
            + target.spaces.types.len()
            - old_count;
        added.cases = target.cases.len() - self.load_cases.len();
        added.combinations = target.combinations.len() - self.combinations.len();
        let status = added.status();
        if !added.changed() {
            return Ok(status);
        }
        target.validate_source()?;
        let has_underlays = !added.underlays.is_empty();
        self.push_fem_import_undo(
            Undo {
                cases: self.load_cases.clone(),
                combinations: self.combinations.clone(),
                stiffness: self.stiffnesses.clone(),
                underlays: added.underlays,
                views: added.views,
                dimensions: added.dimensions,
            },
            !invalidate_mesh && added.cases == 0,
        );
        self.contours = target.contours;
        self.building = target.building;
        self.load_cases = target.cases;
        self.combinations = target.combinations;
        self.stiffnesses = target.stiffnesses.unwrap();
        self.spaces.data = target.spaces;
        self.underlays = target.underlays;
        self.layers = target.layers;
        self.measurements.replace_items(target.measurements);
        self.editing_views.data = target.settings.editing_views;
        [
            self.next_id,
            self.next_load,
            self.next_combination,
            self.next_region,
        ] = target.settings.counters;
        self.building_sync.floor_instances.clear();
        self.sync_slab_cuts();
        self.sync_building_objects();
        self.sync_stiffness_sources();
        if has_underlays {
            self.sync_underlays();
        }
        if invalidate_mesh || added.cases > 0 {
            self.clear_mesh();
        } else if added.combinations > 0 {
            self.combination_cache = None;
        }
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        self.spatial.cache_reset();
        self.prune_selection();
        Ok(status)
    }

    pub(in crate::plan_trace::app) fn undo_fem_import(&mut self, undo: Undo) {
        self.load_cases = undo.cases;
        self.combinations = undo.combinations;
        self.combination_cache = None;
        if !self.load_cases.iter().any(|c| c.id == self.active_load) {
            self.active_load = self.load_cases[0].id;
        }
        if !self
            .combinations
            .iter()
            .any(|c| c.id == self.active_combination)
        {
            self.active_combination = self.combinations.first().map_or(0, |c| c.id);
        }
        if self.combinations.is_empty() {
            self.result_by_combinations = false;
        }
        self.stiffnesses = undo.stiffness;
        if self
            .editing_views
            .active
            .is_some_and(|v| undo.views.contains(&v))
        {
            self.close_editing_view();
        }
        self.editing_views
            .data
            .items
            .retain(|v| !undo.views.contains(&v.id));
        self.underlays.retain(|u| !undo.underlays.contains(&u.id));
        self.measurements
            .items
            .retain(|m| !undo.dimensions.contains(&m.id));
        self.measurements
            .selected
            .retain(|id| !undo.dimensions.contains(id));
        if !undo.underlays.is_empty() {
            self.sync_underlays();
        }
        self.building_sync.floor_instances.clear();
    }
}
