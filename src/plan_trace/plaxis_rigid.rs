//! Finite-stiffness PLAXIS replacement for generated rigid bodies. No source edits.
use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct RigidExport {
    pub segments: Vec<[[f64; 3]; 2]>,
    pub material: Option<stiffness::Entry>,
}
impl RigidExport {
    pub fn build(
        all: &[Contour],
        heights: &BTreeMap<u64, Vec<f64>>,
        materials: &BTreeMap<u64, stiffness::Entry>,
        rigid_columns: bool,
        step: f64,
    ) -> Result<Self, String> {
        if !rigid_columns && !all.iter().any(|c| c.placement.wall_rigid_zones) {
            return Ok(Self::default());
        }
        // The exporter already resolves all source levels (also in legacy mode).
        // Give contact detection those exact elevations, without resolving the
        // original offsets for a second time or changing the actual model.
        let mut sources = all
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    Kind::Slab
                        | Kind::Support
                        | Kind::Beam
                        | Kind::Column
                        | Kind::Hole
                        | Kind::WallOpening
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut layout = crate::plan_trace::building_mesh::Layout::default();
        let mut settings = crate::plan_trace::fem::shell::Settings {
            rigid_columns,
            ..Default::default()
        };
        for c in &mut sources {
            if matches!(
                c.kind,
                Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
            ) {
                model::validate_candidate(all, c).map_err(|e| format!("Объект {}: {e}", c.id))?;
                let entry = materials
                    .get(&c.id)
                    .ok_or_else(|| format!("Объект {}: нет назначенной жёсткости", c.id))?;
                entry.material.validate()?;
                if c.kind == Kind::Column {
                    crate::plan_trace::fem::beam::Section {
                        material: entry.material,
                        width_mm: entry.width_mm,
                    }
                    .validate()?;
                }
            }
            if let Some(z) = heights.get(&c.id).filter(|z| !z.is_empty()) {
                if z.iter().any(|v| !v.is_finite()) {
                    return Err(format!("Объект {}: некорректные отметки АЖТ", c.id));
                }
                layout.levels.push(crate::plan_trace::building_mesh::Level {
                    id: c.id,
                    z: z[0],
                    top: *z.last().unwrap(),
                });
                layout.owners.insert(c.id, c.id);
                c.placement.slab = Default::default();
                c.placement.bottom = Default::default();
                c.placement.top = model::LevelRef {
                    anchor: model::LevelAnchor::Top,
                    offset_mm: 0.,
                };
            } else if matches!(
                c.kind,
                Kind::Column | Kind::Support | Kind::Slab | Kind::Beam
            ) {
                return Err(format!("Объект {}: не заданы отметки для АЖТ", c.id));
            }
            if let Some(entry) = materials.get(&c.id) {
                if c.kind == Kind::Column {
                    settings.columns.insert(
                        c.id,
                        crate::plan_trace::fem::beam::Section {
                            material: entry.material,
                            width_mm: entry.width_mm,
                        },
                    );
                } else if c.kind == Kind::Support {
                    settings.materials.insert(c.id, entry.material);
                }
            }
        }
        let joints = crate::plan_trace::columns::rigid_joints(
            &sources,
            &settings,
            Some(&layout),
            None,
            step,
        );
        Self::from_joints(&joints, materials)
    }

    fn from_joints(
        joints: &[crate::plan_trace::columns::Joint],
        materials: &BTreeMap<u64, stiffness::Entry>,
    ) -> Result<Self, String> {
        let mut out = Self::default();
        let mut seen = BTreeSet::new();
        for joint in joints {
            for f in &joint.footprints {
                let mut add = |a: Point, b: Point| -> Result<(), String> {
                    let pair = [a, b].map(|p| [p[0], p[1], joint.z]);
                    if pair
                        .iter()
                        .flatten()
                        .any(|v| !v.is_finite() || v.abs() > 1e12)
                    {
                        return Err("Некорректные координаты АЖТ для PLAXIS".into());
                    }
                    let mut key = pair.map(|p| p.map(|v| (v * 1e6).round() as i64));
                    key.sort();
                    if key[0] != key[1] && seen.insert(key) {
                        out.segments.push(pair);
                    }
                    Ok(())
                };
                for &corner in &f.outline {
                    add(f.master, corner)?;
                }
                // A wall footprint is one transverse arm, split at its axis.
                // Do not add a coincident full arm or a longitudinal rigid cage.
                if f.outline.len() > 2 {
                    for i in 0..f.outline.len() {
                        add(f.outline[i], f.outline[(i + 1) % f.outline.len()])?;
                    }
                }
            }
        }
        if !out.segments.is_empty() {
            let mut entry = stiffness::Library::default().entries[&3].clone();
            entry.name = "АЖТ · вспомогательные стержни PLAXIS".into();
            entry.family = stiffness::Family::Beam;
            let mut e: f64 = 0.;
            let mut size: f64 = 1000.;
            for m in materials.values() {
                m.material.validate()?;
                e = e.max(m.material.e_mpa);
                size = size.max(m.material.thickness_mm);
                if !m.family.is_plate() {
                    size = size.max(m.width_mm);
                }
            }
            // One common square section, at least 1 m, and E=1000*max(E).
            // Finite stiffness avoids imposing unsupported rigid constraints.
            entry.material.e_mpa = e * 1000.;
            entry.material.thickness_mm = size;
            entry.material.nu = 0.;
            entry.material.weight.value = 0.;
            entry.width_mm = size;
            entry.material.validate()?;
            out.material = Some(entry);
        }
        Ok(out)
    }

    pub fn extend_catalog(&self, catalog: &mut MaterialCatalog) -> Result<(), String> {
        if let Some(entry) = &self.material {
            for index in catalog.indices.values_mut() {
                *index -= 1;
            }
            let mut definition = String::new();
            material_commands(&mut definition, entry, 0, 0.)?;
            catalog
                .definitions
                .push_str(&definition.replace("\"RCF_0\"", "\"RCF_RIGID\""));
        }
        Ok(())
    }

    pub fn append(
        &self,
        text: &mut String,
        loads: &mut LineLoads,
    ) -> Result<(usize, usize), String> {
        if self.segments.is_empty() {
            return Ok((0, 0));
        }
        text.push_str("## FEM generated rigid zones: finite-stiffness, weightless beams\n");
        let mut count = (0, 0);
        for &ends in &self.segments {
            let (segments, attached) = loads.append_beam(text, ends, Some(-1), 0.)?;
            count.0 += segments;
            count.1 += attached;
        }
        Ok(count)
    }
}
