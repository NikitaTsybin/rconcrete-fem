use super::*;

fn id_after(max: u64) -> Result<u64, String> {
    max.checked_add(1)
        .filter(|&id| id < u64::MAX)
        .ok_or_else(|| "Исчерпаны идентификаторы проекта".into())
}

pub(super) fn next_id(ids: impl IntoIterator<Item = u64>) -> Result<u64, String> {
    id_after(ids.into_iter().max().unwrap_or(0))
}

pub(super) fn take_id(counter: &mut u64) -> Result<u64, String> {
    let id = *counter;
    *counter = id_after(id)?;
    Ok(id)
}

pub(super) fn copy_load_cases(
    source: &Project,
    target: &mut Project,
    requested: &BTreeSet<u64>,
    combinations: bool,
) -> Result<BTreeMap<u64, u64>, String> {
    let mut ids = BTreeMap::new();
    let mut claimed = BTreeSet::new();
    let mut counter = next_id(target.cases.iter().map(|c| c.id))?.max(target.settings.counters[1]);
    for c in source.cases.iter().filter(|c| requested.contains(&c.id)) {
        let id = if let Some(existing) = target.cases.iter().find(|e| {
            !claimed.contains(&e.id)
                && e.name == c.name
                && e.kind == c.kind
                && e.gamma_f == c.gamma_f
                && e.gamma_l == c.gamma_l
        }) {
            existing.id
        } else {
            let id = take_id(&mut counter)?;
            target.cases.push(LoadCase { id, ..c.clone() });
            for combo in &mut target.combinations {
                combo.coefficients.insert(id, 0.);
            }
            id
        };
        claimed.insert(id);
        ids.insert(c.id, id);
    }
    target.settings.counters[1] = counter;
    if combinations {
        let mut counter =
            next_id(target.combinations.iter().map(|c| c.id))?.max(target.settings.counters[2]);
        for source_combo in &source.combinations {
            let mut coefficients: BTreeMap<_, _> =
                target.cases.iter().map(|c| (c.id, 0.)).collect();
            for (&before, &after) in &ids {
                coefficients.insert(
                    after,
                    source_combo
                        .coefficients
                        .get(&before)
                        .copied()
                        .unwrap_or(1.),
                );
            }
            if !target.combinations.iter().any(|c| {
                c.name == source_combo.name
                    && c.fixed_variant == source_combo.fixed_variant
                    && coefficients.iter().all(|(case, weight)| {
                        c.coefficients.get(case).copied().unwrap_or(1.) == *weight
                    })
            }) {
                target.combinations.push(Combination {
                    id: take_id(&mut counter)?,
                    name: source_combo.name.clone(),
                    coefficients,
                    fixed_variant: source_combo.fixed_variant,
                });
            }
        }
        target.settings.counters[2] = counter;
    }
    Ok(ids)
}

pub(super) fn copy_space_types(
    source: &Project,
    target: &mut Project,
    requested: &BTreeSet<u64>,
    cases: &BTreeMap<u64, u64>,
) -> Result<BTreeMap<u64, u64>, String> {
    let mut counter = next_id(target.spaces.types.keys().copied())?.max(target.spaces.next_id);
    let mut ids = BTreeMap::new();
    for (&id, ty) in source
        .spaces
        .types
        .iter()
        .filter(|(id, _)| requested.contains(id))
    {
        let mut incoming = ty.clone();
        for load in &mut incoming.loads {
            load.case = load.case.map(|case| cases[&case]);
        }
        let existing = target
            .spaces
            .types
            .iter()
            .find_map(|(&id, value)| (*value == incoming).then_some(id));
        let new = match existing {
            Some(id) => id,
            None => {
                let id = take_id(&mut counter)?;
                target.spaces.types.insert(id, incoming);
                id
            }
        };
        ids.insert(id, new);
    }
    target.spaces.next_id = counter;
    Ok(ids)
}

pub(super) fn copy_stiffness(
    source: &Library,
    target: &mut Library,
    contours: &BTreeMap<u64, u64>,
    options: &Options,
) -> Result<(), String> {
    let all = |kind| options.categories.contains(&kind);
    let sections: BTreeSet<_> = if all(Sections) {
        source.entries.keys().copied().collect()
    } else {
        contours
            .keys()
            .filter_map(|id| source.assignments.get(id).copied())
            .collect()
    };
    let material_ids: BTreeSet<_> = if all(Materials) {
        source.elastic.keys().copied().collect()
    } else {
        sections
            .iter()
            .filter_map(|id| source.elastic_assignments.get(id))
            .chain(
                contours
                    .keys()
                    .filter_map(|id| source.contour_materials.get(id)),
            )
            .copied()
            .collect()
    };
    let design_ids: BTreeSet<_> = if all(Designs) {
        source.designs.keys().copied().collect()
    } else {
        sections
            .iter()
            .filter_map(|id| source.design_assignments.get(id))
            .chain(
                contours
                    .keys()
                    .filter_map(|id| source.contour_designs.get(id)),
            )
            .copied()
            .collect()
    };
    let mut materials = BTreeMap::new();
    let mut designs = BTreeMap::new();
    let mut section_map = BTreeMap::new();
    let mut counter = next_id(target.elastic.keys().copied())?;
    for (id, value) in material_ids
        .into_iter()
        .filter_map(|id| source.elastic.get(&id).map(|value| (id, value)))
    {
        let color = source.material_colors.get(&id).copied();
        let existing = target.elastic.iter().find_map(|(&k, v)| {
            (v == value && target.material_colors.get(&k).copied() == color).then_some(k)
        });
        let new = match existing {
            Some(id) => id,
            None => {
                let id = take_id(&mut counter)?;
                target.elastic.insert(id, value.clone());
                if let Some(color) = color {
                    target.material_colors.insert(id, color);
                }
                id
            }
        };
        materials.insert(id, new);
    }
    let mut counter = next_id(target.designs.keys().copied())?;
    for (id, value) in design_ids
        .into_iter()
        .filter_map(|id| source.designs.get(&id).map(|value| (id, value)))
    {
        let existing = target
            .designs
            .iter()
            .find_map(|(&k, v)| (v == value).then_some(k));
        let new = match existing {
            Some(id) => id,
            None => {
                let id = take_id(&mut counter)?;
                target.designs.insert(id, value.clone());
                id
            }
        };
        designs.insert(id, new);
    }
    let mut counter = next_id(target.entries.keys().copied())?.max(target.next_id);
    for &id in &sections {
        let value = &source.entries[&id];
        let color = source.colors.get(&id);
        let alternate = source.alternatives.get(&id);
        let material = source
            .elastic_assignments
            .get(&id)
            .and_then(|m| materials.get(m))
            .copied();
        let design = source
            .design_assignments
            .get(&id)
            .and_then(|m| designs.get(m))
            .copied();
        let existing = target.entries.iter().find_map(|(&k, v)| {
            (v == value
                && target.colors.get(&k) == color
                && target.alternatives.get(&k) == alternate
                && target.elastic_assignments.get(&k).copied() == material
                && target.design_assignments.get(&k).copied() == design)
                .then_some(k)
        });
        let new = match existing {
            Some(id) => id,
            None => {
                let id = take_id(&mut counter)?;
                target.entries.insert(id, value.clone());
                if let Some(color) = color {
                    target.colors.insert(id, *color);
                }
                if let Some(alternate) = alternate {
                    target.alternatives.insert(id, alternate.clone());
                }
                if let Some(material) = material {
                    target.elastic_assignments.insert(id, material);
                }
                if let Some(design) = design {
                    target.design_assignments.insert(id, design);
                }
                id
            }
        };
        section_map.insert(id, new);
    }
    target.next_id = counter;
    for (&old, &new) in contours {
        if let Some(&h) = source.plate_thickness_mm.get(&old) {
            target.plate_thickness_mm.insert(new, h);
            if let Some(&color) = source.thickness_colors.get(&h.to_string()) {
                target
                    .thickness_colors
                    .entry(h.to_string())
                    .or_insert(color);
            }
        }
        if let Some(section) = source
            .assignments
            .get(&old)
            .and_then(|id| section_map.get(id))
        {
            target.assignments.insert(new, *section);
        }
        if let Some(material) = source
            .contour_materials
            .get(&old)
            .and_then(|id| materials.get(id))
        {
            target.contour_materials.insert(new, *material);
        }
        if let Some(design) = source
            .contour_designs
            .get(&old)
            .and_then(|id| designs.get(id))
        {
            target.contour_designs.insert(new, *design);
        }
    }
    Ok(())
}
