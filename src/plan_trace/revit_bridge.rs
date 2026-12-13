use super::*;
use crate::plan_trace::stiffness::Family;
use serde::{Deserialize, Serialize};

#[cfg(target_arch = "wasm32")]
#[path = "revit_bridge_web.rs"]
mod web;
#[cfg(target_arch = "wasm32")]
pub(super) use web::State;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Model {
    version: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document_id: Option<String>,
    levels: Vec<Level>,
    slabs: Vec<Slab>,
    walls: Vec<Wall>,
    holes: Vec<Hole>,
    #[serde(default)]
    beams: Vec<Member>,
    #[serde(default)]
    columns: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    #[serde(default)]
    sync: SyncInfo,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct SyncInfo {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    direction: String,
    #[serde(default)]
    source_ids: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    deleted: Vec<DeletedLink>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct DeletedLink {
    kind: String,
    id: String,
    revit_id: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Level {
    id: String,
    name: String,
    z_mm: f64,
    top_mm: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Slab {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revit_id: Option<String>,
    level_id: String,
    z_mm: f64,
    thickness_mm: f64,
    points: Vec<Point>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Wall {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revit_id: Option<String>,
    level_id: String,
    bottom_z_mm: f64,
    top_z_mm: f64,
    thickness_mm: f64,
    points: Vec<Point>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Hole {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revit_id: Option<String>,
    slab_id: String,
    points: Vec<Point>,
}

/// A straight member axis in millimetres; dimensions are a solid rectangle.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Member {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revit_id: Option<String>,
    level_id: String,
    points: [[f64; 3]; 2],
    width_mm: f64,
    height_mm: f64,
    angle_rad: f64,
    #[serde(default)]
    section_name: String,
    #[serde(default)]
    material_name: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Links(BTreeMap<u64, String>);

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Identity {
    project_id: String,
    #[serde(default)]
    document_id: Option<String>,
    #[serde(default)]
    links: Links,
}

impl Default for Identity {
    fn default() -> Self {
        #[cfg(target_arch = "wasm32")]
        let project_id = format!(
            "{:016x}{:016x}",
            (js_sys::Math::random() * u64::MAX as f64) as u64,
            (js_sys::Math::random() * u64::MAX as f64) as u64
        );
        #[cfg(not(target_arch = "wasm32"))]
        let project_id = {
            use std::hash::{BuildHasher, Hasher};
            let random = || {
                std::collections::hash_map::RandomState::new()
                    .build_hasher()
                    .finish()
            };
            format!("{:016x}{:016x}", random(), random())
        };
        Self {
            project_id,
            document_id: None,
            links: Links::default(),
        }
    }
}

impl Identity {
    pub(super) fn project_id(&self) -> &str {
        &self.project_id
    }
}

impl Model {
    fn from_app(app: &App, links: &Links) -> (Self, usize) {
        let levels = app
            .building
            .floors
            .iter()
            .map(|f| Level {
                id: f.id.to_string(),
                name: f.name.clone(),
                z_mm: f.elevation_mm,
                top_mm: app.building.extent(f.id)[1],
            })
            .collect();
        let mut out = Self {
            version: 1,
            project_id: app.revit_identity.project_id.clone(),
            document_id: app.revit_identity.document_id.clone(),
            levels,
            slabs: vec![],
            walls: vec![],
            holes: vec![],
            beams: vec![],
            columns: vec![],
            warnings: vec![],
            sync: SyncInfo {
                version: 1,
                ..Default::default()
            },
        };
        for c in &app.contours {
            let key = match c.kind {
                Kind::Slab => "slabs",
                Kind::Support => "walls",
                Kind::Hole => "holes",
                Kind::Beam => "beams",
                Kind::Column => "columns",
                _ => continue,
            };
            out.sync
                .source_ids
                .entry(key.into())
                .or_default()
                .push(c.id.to_string());
        }
        for key in ["slabs", "walls", "holes", "beams", "columns"] {
            out.sync.source_ids.entry(key.into()).or_default();
        }
        let mut skipped = 0;
        let polygon = |c: &Contour| c.points.len() >= 3 && model::valid(&c.points).is_ok();
        let straight = |c: &Contour| c.curves.iter().all(|c| matches!(c, model::Curve::Line(..)));
        for c in &app.contours {
            let level_id = app.building.owner(c.id).to_string();
            let revit_id = || links.0.get(&c.id).cloned();
            let thickness = |default| {
                app.stiffnesses
                    .resolved_entry(c.id)
                    .map_or(default, |entry| entry.material.thickness_mm)
            };
            match c.kind {
                Kind::Slab if straight(c) && polygon(c) => {
                    out.slabs.push(Slab {
                        id: c.id.to_string(),
                        revit_id: revit_id(),
                        level_id,
                        z_mm: app.source_heights(c)[0],
                        thickness_mm: thickness(200.),
                        points: c.points.clone(),
                    });
                }
                Kind::Support if straight(c) && !c.closed() && c.points.len() == 2 => {
                    let z = app.source_heights(c);
                    if z[1] - z[0] <= 0. {
                        skipped += 1;
                        continue;
                    }
                    out.walls.push(Wall {
                        id: c.id.to_string(),
                        revit_id: revit_id(),
                        level_id,
                        bottom_z_mm: z[0],
                        top_z_mm: z[1],
                        thickness_mm: thickness(200.),
                        points: c.points.clone(),
                    });
                }
                Kind::Beam | Kind::Column
                    if straight(c)
                        && (c.kind != Kind::Beam || !c.closed())
                        && c.points.len() == if c.kind == Kind::Column { 1 } else { 2 } =>
                {
                    let Some(section) = app.stiffnesses.resolved_entry(c.id) else {
                        skipped += 1;
                        out.warnings.push(format!(
                            "{} FEM {}: не назначено прямоугольное сечение",
                            c.kind.label(),
                            c.id
                        ));
                        continue;
                    };
                    let points = if c.kind == Kind::Column {
                        let z = app.source_heights(c);
                        [z[0], z[1]].map(|z| [c.points[0][0], c.points[0][1], z])
                    } else {
                        app.source_beam_path(c).try_into().unwrap()
                    };
                    let member = Member {
                        id: c.id.to_string(),
                        revit_id: revit_id(),
                        level_id,
                        points,
                        width_mm: section.width_mm,
                        height_mm: section.material.thickness_mm,
                        angle_rad: c.column_angle,
                        section_name: section.name,
                        material_name: app
                            .stiffnesses
                            .material_id(c.id)
                            .and_then(|id| app.stiffnesses.elastic.get(&id))
                            .map_or_else(String::new, |m| m.name.clone()),
                    };
                    if c.kind == Kind::Column {
                        out.columns.push(member);
                    } else {
                        out.beams.push(member);
                    }
                }
                Kind::Slab | Kind::Support | Kind::Beam | Kind::Column => {
                    skipped += 1;
                    out.warnings.push(format!("{} FEM {}: поддерживаются прямые оси из двух точек (для колонны одна точка XY) и прямолинейные границы плит", c.kind.label(), c.id));
                }
                _ => {}
            }
        }
        let slabs: std::collections::BTreeSet<_> = out.slabs.iter().map(|c| c.id.clone()).collect();
        for c in app.contours.iter().filter(|c| c.kind == Kind::Hole) {
            if c.placement.cut_source.is_some() || c.placement.ignore_opening {
                continue;
            }
            let slab_id = c.parent.map(|id| id.to_string()).unwrap_or_default();
            if straight(c) && slabs.contains(&slab_id) && polygon(c) {
                out.holes.push(Hole {
                    id: c.id.to_string(),
                    revit_id: links.0.get(&c.id).cloned(),
                    slab_id,
                    points: c.points.clone(),
                });
            } else {
                skipped += 1;
            }
        }
        (out, skipped)
    }

    fn bindings(&self) -> impl Iterator<Item = (&str, Kind, Option<&str>)> {
        self.slabs
            .iter()
            .map(|x| (x.id.as_str(), Kind::Slab, x.revit_id.as_deref()))
            .chain(
                self.walls
                    .iter()
                    .map(|x| (x.id.as_str(), Kind::Support, x.revit_id.as_deref())),
            )
            .chain(
                self.holes
                    .iter()
                    .map(|x| (x.id.as_str(), Kind::Hole, x.revit_id.as_deref())),
            )
            .chain(
                self.beams
                    .iter()
                    .map(|x| (x.id.as_str(), Kind::Beam, x.revit_id.as_deref())),
            )
            .chain(
                self.columns
                    .iter()
                    .map(|x| (x.id.as_str(), Kind::Column, x.revit_id.as_deref())),
            )
    }

    fn without_bindings(&self) -> Self {
        let mut m = self.clone();
        m.document_id = None;
        m.sync = SyncInfo::default();
        m.warnings.clear();
        for x in &mut m.slabs {
            x.revit_id = None;
        }
        for x in &mut m.walls {
            x.revit_id = None;
        }
        for x in &mut m.holes {
            x.revit_id = None;
        }
        for x in &mut m.beams {
            x.revit_id = None;
        }
        for x in &mut m.columns {
            x.revit_id = None;
        }
        m
    }
}

#[derive(Clone, Copy)]
enum Shape {
    Slab {
        floor: u64,
        z: f64,
        thickness: f64,
    },
    Wall {
        floor: u64,
        z: [f64; 2],
        thickness: f64,
    },
    Hole {
        slab: u64,
        floor: u64,
    },
    Member {
        kind: Kind,
        floor: u64,
        z: [f64; 2],
        width: f64,
        height: f64,
        angle: f64,
    },
}

struct Update {
    id: u64,
    revit_id: Option<String>,
    points: Vec<Point>,
    shape: Shape,
}

fn same_points(a: &[Point], b: &[Point], closed: bool) -> bool {
    let near = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-4;
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    if !closed {
        return a.iter().zip(b).all(|(&p, &q)| near(p, q))
            || a.iter().zip(b.iter().rev()).all(|(&p, &q)| near(p, q));
    }
    let n = a.len();
    b.iter().enumerate().any(|(start, &p)| {
        near(a[0], p)
            && (a
                .iter()
                .enumerate()
                .all(|(i, &p)| near(p, b[(start + i) % n]))
                || a.iter()
                    .enumerate()
                    .all(|(i, &p)| near(p, b[(start + n - i) % n])))
    })
}

fn new_contour(id: u64, kind: Kind) -> Contour {
    Contour {
        auxiliary_style: None,
        name: String::new(),
        placement: Default::default(),
        mesh_size_mm: 0.,
        column_angle: 0.,
        calculate_effective_length: false,
        restraint_mask: 4,
        use_foundation: false,
        foundation: None,
        grid: None,
        support_open: matches!(kind, Kind::Support | Kind::Beam),
        load: None,
        refinement: None,
        id,
        parent: None,
        kind,
        points: vec![],
        curves: vec![],
    }
}

fn fit_elevation(reference: &mut model::LevelRef, extent: [f64; 2], z: f64) {
    if (reference.z(extent) - z).abs() >= 1e-4 {
        let base = model::LevelRef {
            offset_mm: 0.,
            ..*reference
        }
        .z(extent);
        reference.offset_mm = z - base;
    }
}

impl App {
    fn merge_revit_geometry(
        &mut self,
        published: &Model,
        incoming: Model,
        links: &mut Links,
    ) -> Result<usize, String> {
        if incoming.version != 1 {
            return Err("Версия геометрии Revit не поддерживается".into());
        }
        if !incoming.project_id.is_empty() && incoming.project_id != self.revit_identity.project_id
        {
            return Err("Изменения относятся к другому проекту FEM".into());
        }
        if self
            .revit_identity
            .document_id
            .as_ref()
            .zip(incoming.document_id.as_ref())
            .is_some_and(|(a, b)| a != b)
        {
            return Err("Проект FEM уже связан с другим документом Revit".into());
        }
        let document_id = incoming.document_id.clone();
        if !matches!(
            incoming.sync.direction.as_str(),
            "" | "fem2revit" | "revit2fem"
        ) {
            return Err("Неизвестное направление обмена Revit".into());
        }
        if incoming.sync.direction == "fem2revit" {
            if !incoming.sync.deleted.is_empty()
                || incoming.without_bindings() != published.without_bindings()
            {
                return Err("FEM2Revit: обратное подтверждение может менять только связи, а не геометрию FEM".into());
            }
            let mut next = links.clone();
            let mut seen = std::collections::BTreeSet::new();
            for (key, _, remote) in incoming.bindings() {
                let id = key
                    .parse::<u64>()
                    .map_err(|_| "Некорректный ID связи Revit")?;
                if let Some(remote) = remote {
                    if remote.is_empty() || remote.len() > 128 || !seen.insert(remote) {
                        return Err("Неоднозначное подтверждение связей Revit".into());
                    }
                    next.0.insert(id, remote.into());
                }
            }
            let mut owners = std::collections::BTreeSet::new();
            if next.0.values().any(|uid| !owners.insert(uid)) {
                return Err("UniqueId Revit уже принадлежит другому элементу FEM".into());
            }
            if incoming.document_id.is_some() {
                self.revit_identity.document_id = incoming.document_id;
            }
            *links = next;
            return Ok(0);
        }
        if !incoming.sync.deleted.is_empty() && incoming.sync.direction != "revit2fem" {
            return Err("Удаления Revit требуют режима Revit2FEM".into());
        }
        let mut removed = std::collections::BTreeSet::new();
        for deletion in &incoming.sync.deleted {
            let kind = match deletion.kind.as_str() {
                "slabs" => Kind::Slab,
                "walls" => Kind::Support,
                "holes" => Kind::Hole,
                "beams" => Kind::Beam,
                "columns" => Kind::Column,
                _ => return Err("Неизвестный тип удаляемого элемента Revit".into()),
            };
            let id = deletion
                .id
                .parse::<u64>()
                .map_err(|_| "Некорректный ID удаления Revit")?;
            let record = published
                .bindings()
                .find(|(key, k, _)| *key == deletion.id && *k == kind);
            let expected = record
                .and_then(|(_, _, uid)| uid)
                .or_else(|| links.0.get(&id).map(String::as_str));
            if expected != Some(deletion.revit_id.as_str())
                || deletion.revit_id.is_empty()
                || self.contours.iter().any(|c| c.id == id && c.kind != kind)
            {
                return Err(format!(
                    "Удаление FEM {id} не подтверждено сохранённой связью Revit"
                ));
            }
            removed.insert(id);
        }
        loop {
            let extra: Vec<_> = self
                .contours
                .iter()
                .filter(|c| {
                    c.parent.is_some_and(|p| removed.contains(&p))
                        || c.placement
                            .rigid_link_targets
                            .is_some_and(|targets| targets.iter().any(|id| removed.contains(id)))
                })
                .map(|c| c.id)
                .collect();
            let before = removed.len();
            removed.extend(extra);
            if removed.len() == before {
                break;
            }
        }
        for c in self.contours.iter().filter(|c| removed.contains(&c.id)) {
            if self.is_kind_locked(c.kind)
                || c.placement.movement_locked
                || self.generator_readonly(c.id)
            {
                return Err(format!("Удаление: элемент {} заблокирован в FEM", c.id));
            }
        }
        let mut floor_ids = BTreeMap::new();
        for level in incoming.levels {
            if !level.z_mm.is_finite() || level.z_mm.abs() > 1e8 {
                return Err("Некорректная отметка уровня Revit".into());
            }
            let floor = self
                .building
                .floors
                .iter()
                .find(|f| f.id.to_string() == level.id)
                .unwrap_or_else(|| {
                    self.building
                        .floors
                        .iter()
                        .filter(|f| f.elevation_mm <= level.z_mm + 1e-4)
                        .max_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm))
                        .unwrap_or_else(|| {
                            self.building
                                .floors
                                .iter()
                                .min_by(|a, b| a.elevation_mm.total_cmp(&b.elevation_mm))
                                .unwrap()
                        })
                });
            if floor_ids.insert(level.id, floor.id).is_some() {
                return Err("Повторяющийся уровень Revit".into());
            }
        }
        let floor_id = |key: &str| {
            floor_ids
                .get(key)
                .copied()
                .ok_or_else(|| format!("Уровень Revit {key} отсутствует"))
        };
        let indices: BTreeMap<_, _> = self
            .contours
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect();
        let mut next_id = self.next_id;
        let mut next_links = links.clone();
        let mut used = std::collections::BTreeSet::new();
        let mut reverse_links: BTreeMap<_, _> =
            links.0.iter().map(|(&id, key)| (key.clone(), id)).collect();
        let mut resolve = |key: &str, remote: Option<&str>, kind, allowed: bool| {
            let id = if let Ok(id) = key.parse::<u64>() {
                if !allowed {
                    return Err(format!("Элемент FEM {key} не участвовал в обмене"));
                }
                id
            } else if let Some(remote) = remote.filter(|v| key.strip_prefix("revit:") == Some(*v)) {
                *reverse_links.entry(remote.to_owned()).or_insert_with(|| {
                    let id = next_id;
                    next_id += 1;
                    id
                })
            } else {
                return Err(format!("Некорректный идентификатор Revit {key}"));
            };
            if !used.insert(id)
                || indices
                    .get(&id)
                    .is_some_and(|&i| self.contours[i].kind != kind)
            {
                return Err(format!(
                    "Повторяющийся идентификатор или изменённый тип {key}"
                ));
            }
            if let Some(remote) = remote {
                if remote.is_empty()
                    || remote.len() > 128
                    || reverse_links
                        .get(remote)
                        .is_some_and(|&linked| linked != id)
                    || next_links.0.get(&id).is_some_and(|linked| linked != remote)
                {
                    return Err(format!("Противоречивое соответствие Revit для {key}"));
                }
                reverse_links.insert(remote.to_owned(), id);
                next_links.0.insert(id, remote.to_owned());
            }
            Ok(id)
        };
        let known_slabs: std::collections::BTreeSet<_> =
            published.slabs.iter().map(|v| v.id.as_str()).collect();
        let known_walls: std::collections::BTreeSet<_> =
            published.walls.iter().map(|v| v.id.as_str()).collect();
        let known_holes: std::collections::BTreeSet<_> =
            published.holes.iter().map(|v| v.id.as_str()).collect();
        let known_beams: std::collections::BTreeSet<_> =
            published.beams.iter().map(|v| v.id.as_str()).collect();
        let known_columns: std::collections::BTreeSet<_> =
            published.columns.iter().map(|v| v.id.as_str()).collect();
        let mut updates = Vec::new();
        let mut hosts: BTreeMap<_, _> = published
            .slabs
            .iter()
            .filter_map(|s| {
                let id = s.id.parse::<u64>().ok()?;
                Some((s.id.clone(), (id, self.building.owner(id))))
            })
            .collect();
        for slab in incoming.slabs {
            let id = resolve(
                &slab.id,
                slab.revit_id.as_deref(),
                Kind::Slab,
                known_slabs.contains(slab.id.as_str()),
            )?;
            let floor = floor_id(&slab.level_id)?;
            hosts.insert(slab.id, (id, floor));
            updates.push(Update {
                id,
                revit_id: slab.revit_id,
                points: slab.points,
                shape: Shape::Slab {
                    floor,
                    z: slab.z_mm,
                    thickness: slab.thickness_mm,
                },
            });
        }
        for wall in incoming.walls {
            let id = resolve(
                &wall.id,
                wall.revit_id.as_deref(),
                Kind::Support,
                known_walls.contains(wall.id.as_str()),
            )?;
            updates.push(Update {
                id,
                revit_id: wall.revit_id,
                points: wall.points,
                shape: Shape::Wall {
                    floor: floor_id(&wall.level_id)?,
                    z: [wall.bottom_z_mm, wall.top_z_mm],
                    thickness: wall.thickness_mm,
                },
            });
        }
        for hole in incoming.holes {
            let id = resolve(
                &hole.id,
                hole.revit_id.as_deref(),
                Kind::Hole,
                known_holes.contains(hole.id.as_str()),
            )?;
            let &(slab, floor) = hosts
                .get(&hole.slab_id)
                .ok_or_else(|| format!("Не найдена плита для отверстия {}", hole.id))?;
            updates.push(Update {
                id,
                revit_id: hole.revit_id,
                points: hole.points,
                shape: Shape::Hole { slab, floor },
            });
        }
        for (kind, members, known) in [
            (Kind::Beam, incoming.beams, known_beams),
            (Kind::Column, incoming.columns, known_columns),
        ] {
            for member in members {
                let id = resolve(
                    &member.id,
                    member.revit_id.as_deref(),
                    kind,
                    known.contains(member.id.as_str()),
                )?;
                if member
                    .points
                    .iter()
                    .flatten()
                    .any(|v| !v.is_finite() || v.abs() > 1e9)
                    || !member.angle_rad.is_finite()
                    || ![member.width_mm, member.height_mm]
                        .iter()
                        .all(|v| v.is_finite() && (1. ..=100_000.).contains(v))
                    || member.section_name.len() > 1024
                    || member.material_name.len() > 1024
                {
                    return Err(format!("Некорректные параметры стержня {id}"));
                }
                let [a, b] = member.points;
                if (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt() < 1e-4
                    || kind == Kind::Column
                        && ((a[0] - b[0]).hypot(a[1] - b[1]) > 1e-4 || b[2] <= a[2])
                {
                    return Err(format!("Некорректная ось стержня {id}: колонна должна быть вертикальной, длина положительной"));
                }
                updates.push(Update {
                    id,
                    revit_id: member.revit_id,
                    points: if kind == Kind::Column {
                        vec![[a[0], a[1]]]
                    } else {
                        vec![[a[0], a[1]], [b[0], b[1]]]
                    },
                    shape: Shape::Member {
                        kind,
                        floor: floor_id(&member.level_id)?,
                        z: [a[2], b[2]],
                        width: member.width_mm,
                        height: member.height_mm,
                        angle: member.angle_rad,
                    },
                });
            }
        }
        let mut contours = self.contours.clone();
        let mut building = self.building.clone();
        let mut stiffness = self.stiffnesses.clone();
        let mut changed = Vec::new();
        for Update {
            id,
            revit_id,
            points,
            shape,
        } in updates
        {
            if removed.contains(&id) {
                return Err(format!(
                    "Элемент FEM {id} одновременно изменяется и удаляется"
                ));
            }
            if points
                .iter()
                .flatten()
                .any(|v| !v.is_finite() || v.abs() > 1e9)
            {
                return Err(format!("Некорректные координаты элемента {id}"));
            }
            let (kind, floor, parent, thickness) = match shape {
                Shape::Slab {
                    floor, thickness, ..
                } => (Kind::Slab, floor, None, Some(thickness)),
                Shape::Wall {
                    floor, thickness, ..
                } => (Kind::Support, floor, None, Some(thickness)),
                Shape::Hole { slab, floor } => (Kind::Hole, floor, Some(slab), None),
                Shape::Member {
                    kind,
                    floor,
                    height,
                    ..
                } => (kind, floor, None, Some(height)),
            };
            let i = indices.get(&id).copied();
            let mut c = i.map_or_else(|| new_contour(id, kind), |i| contours[i].clone());
            if !same_points(
                &c.points,
                &points,
                !matches!(kind, Kind::Support | Kind::Beam),
            ) || kind == Kind::Beam && c.points != points
            {
                c.points = points;
                c.curves.clear();
            }
            c.parent = parent;
            let extent = building.extent(floor);
            match shape {
                Shape::Slab { z, .. } if z.is_finite() => {
                    fit_elevation(&mut c.placement.slab, extent, z)
                }
                Shape::Wall { z, .. }
                    if z.iter().all(|v| v.is_finite()) && z[1] > z[0] && c.points.len() == 2 =>
                {
                    fit_elevation(&mut c.placement.bottom, extent, z[0]);
                    fit_elevation(&mut c.placement.top, extent, z[1]);
                }
                Shape::Hole { .. } => (),
                Shape::Member { z, angle, .. } => {
                    c.column_angle = if (c.column_angle - angle).sin().abs() < 1e-8 {
                        c.column_angle
                    } else {
                        angle
                    };
                    if kind == Kind::Column {
                        fit_elevation(&mut c.placement.bottom, extent, z[0]);
                        fit_elevation(&mut c.placement.top, extent, z[1]);
                    } else {
                        c.support_open = true;
                        if c.is_free_beam() || (z[1] - z[0]).abs() > 1e-4 {
                            // A straight anchored beam may have a Line curve.
                            // Free beam DOFs live at the explicit XYZ vertices.
                            c.curves.clear();
                            c.placement.beam_z_mm = Some(z.to_vec());
                        } else {
                            fit_elevation(&mut c.placement.slab, extent, z[0]);
                        }
                    }
                }
                _ => return Err(format!("Некорректная отметка или геометрия элемента {id}")),
            }
            c.placement.validate()?;
            let thickness_changed = thickness.is_some_and(|h| {
                stiffness
                    .resolved_entry(id)
                    .is_none_or(|entry| (entry.material.thickness_mm - h).abs() >= 1e-4)
            });
            let width_changed = match shape {
                Shape::Member { width, .. } => stiffness
                    .resolved_entry(id)
                    .is_none_or(|entry| (entry.width_mm - width).abs() >= 1e-4),
                _ => false,
            };
            if i.is_some_and(|i| c == contours[i] && floor == building.owner(id))
                && !thickness_changed
                && !width_changed
            {
                continue;
            }
            if self.is_kind_locked(kind)
                || c.placement.movement_locked
                || self.generator_readonly(id)
            {
                return Err(format!("Элемент {id} заблокирован в FEM"));
            }
            if let Some(h) = thickness.filter(|_| thickness_changed || width_changed) {
                if !h.is_finite() || !(0.1..=100_000.).contains(&h) {
                    return Err(format!("Некорректная толщина элемента {id}"));
                }
                let family = match kind {
                    Kind::Slab => Family::Slab,
                    Kind::Beam => Family::Beam,
                    Kind::Column => Family::Column,
                    _ => Family::Wall,
                };
                if family.is_plate() {
                    stiffness.plate_thickness_mm.insert(id, h);
                } else {
                    let previous = stiffness
                        .assignments
                        .get(&id)
                        .and_then(|key| stiffness.entries.get(key))
                        .cloned();
                    let design = stiffness.design_id(id);
                    let elastic = stiffness.material_id(id).or_else(|| {
                        stiffness
                            .assignments
                            .get(&id)
                            .and_then(|section| stiffness.elastic_assignments.get(section))
                            .copied()
                    });
                    let mut material = previous.as_ref().map_or_else(
                        || {
                            if kind == Kind::Slab {
                                Default::default()
                            } else {
                                crate::plan_trace::fem::element::Material::wall_default()
                            }
                        },
                        |entry| entry.material,
                    );
                    material.thickness_mm = h;
                    let width = match shape {
                        Shape::Member { width, .. } => width,
                        _ => 200.,
                    };
                    let section = stiffness
                        .entries
                        .iter()
                        .find_map(|(&key, entry)| {
                            ((if family.is_plate() {
                                entry.family.is_plate()
                            } else {
                                entry.family == family
                                    && (entry.width_mm - width).abs() < 1e-4
                                    && stiffness.design_assignments.get(&key).copied() == design
                            }) && entry.material == material)
                                .then_some(key)
                        })
                        .unwrap_or_else(|| {
                            let id = stiffness.add(family, material);
                            if !family.is_plate() {
                                let entry = stiffness.entries.get_mut(&id).unwrap();
                                entry.width_mm = width;
                                if let Some(previous) = &previous {
                                    entry.reinforcement = previous.reinforcement;
                                }
                                if let Some(design) = design {
                                    stiffness.design_assignments.insert(id, design);
                                }
                            }
                            id
                        });
                    stiffness.assignments.insert(id, section);
                    if let Some(elastic) = elastic {
                        stiffness.contour_materials.insert(id, elastic);
                    }
                }
            }
            if i.is_none() && revit_id.is_some() {
                c.name = format!("{} Revit {id}", kind.label());
            }
            let index = i.unwrap_or(contours.len());
            if let Some(i) = i {
                contours[i] = c;
            } else {
                contours.push(c);
            }
            building.contour_floors.insert(id, floor);
            changed.push(index);
        }
        for &i in &changed {
            model::validate_candidate(&contours, &contours[i])
                .map_err(|e| format!("Элемент {}: {e}", contours[i].id))?;
        }
        let removal_count = contours.iter().filter(|c| removed.contains(&c.id)).count();
        if removal_count > 0 {
            contours.retain(|c| !removed.contains(&c.id));
            building
                .contour_floors
                .retain(|id, _| !removed.contains(id));
            stiffness.assignments.retain(|id, _| !removed.contains(id));
            stiffness
                .plate_thickness_mm
                .retain(|id, _| !removed.contains(id));
            stiffness
                .contour_materials
                .retain(|id, _| !removed.contains(id));
            stiffness
                .contour_designs
                .retain(|id, _| !removed.contains(id));
        }
        // Retain identity tombstones outside geometry Undo. If a receiver-side
        // Undo restores this FEM ID, the master can reconcile it by the same UID.
        if !changed.is_empty() || removal_count > 0 {
            self.push_contour_property_undo();
            if removal_count > 0 {
                self.select_only(None);
            }
            self.contours = contours;
            self.building = building;
            self.stiffnesses = stiffness;
            self.next_id = next_id;
            self.sync_building_objects();
            self.sync_slab_cuts();
            self.sync_stiffness_sources();
            self.slab_cache = None;
            self.clear_mesh();
        }
        *links = next_links;
        if document_id.is_some() {
            self.revit_identity.document_id = document_id;
        }
        Ok(changed.len() + removal_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authority_app() -> App {
        let mut app = App::new_project();
        app.building.enabled = true;
        let mut slab = new_contour(1, Kind::Slab);
        slab.points = rectangle(0., 0., 6000.);
        let mut hole = new_contour(2, Kind::Hole);
        hole.parent = Some(1);
        hole.points = rectangle(200., 200., 500.);
        let mut wall = new_contour(3, Kind::Support);
        wall.points = vec![[0., 0.], [6000., 0.]];
        app.contours = vec![slab, hole, wall];
        app.next_id = 4;
        app.sync_stiffness_sources();
        app
    }

    #[test]
    fn authority_ack_changes_only_bindings_and_checks_other_owners() {
        let mut app = authority_app();
        let mut links = Links::default();
        let (published, _) = Model::from_app(&app, &links);
        let mut ack = published.clone();
        ack.sync.direction = "fem2revit".into();
        ack.slabs[0].revit_id = Some("floor-uid".into());
        assert_eq!(
            app.merge_revit_geometry(&published, ack.clone(), &mut links),
            Ok(0)
        );
        assert!(app.history.is_empty());
        ack.slabs[0].points[0][0] += 10.;
        assert!(app
            .merge_revit_geometry(&published, ack, &mut links)
            .is_err());
        let mut ack = published.clone();
        ack.sync.direction = "fem2revit".into();
        ack.slabs[0].revit_id = Some("restored-floor-uid".into());
        assert_eq!(
            app.merge_revit_geometry(&published, ack.clone(), &mut links),
            Ok(0)
        );
        links.0.insert(999, "restored-floor-uid".into());
        assert!(app
            .merge_revit_geometry(&published, ack, &mut links)
            .is_err());
        assert_eq!(app.contours.len(), 3);
    }

    #[test]
    fn authority_deletion_is_bound_atomic_undoable_and_keeps_unrelated_wall() {
        let mut app = authority_app();
        let mut links = Links::default();
        links.0.insert(1, "floor-uid".into());
        links.0.insert(2, "opening-uid".into());
        let (published, _) = Model::from_app(&app, &links);
        let mut incoming = published.clone();
        incoming.sync.direction = "revit2fem".into();
        incoming.sync.deleted = vec![DeletedLink {
            kind: "slabs".into(),
            id: "1".into(),
            revit_id: "wrong-uid".into(),
        }];
        incoming.slabs.clear();
        incoming.holes.clear();
        assert!(app
            .merge_revit_geometry(&published, incoming.clone(), &mut links)
            .is_err());
        assert_eq!(app.contours.len(), 3);
        incoming.sync.deleted[0].revit_id = "floor-uid".into();
        app.contours[1].placement.movement_locked = true;
        assert!(app
            .merge_revit_geometry(&published, incoming.clone(), &mut links)
            .is_err());
        assert_eq!(app.contours.len(), 3);
        app.contours[1].placement.movement_locked = false;
        let mut legacy = incoming.clone();
        legacy.sync.direction.clear();
        assert!(app
            .merge_revit_geometry(&published, legacy, &mut links)
            .is_err());
        assert_eq!(
            app.merge_revit_geometry(&published, incoming, &mut links),
            Ok(2)
        );
        assert_eq!(
            app.contours.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![3]
        );
        assert_eq!(links.0.get(&1).unwrap(), "floor-uid");
        app.undo();
        assert_eq!(Model::from_app(&app, &links).0, published);
    }

    #[test]
    fn authority_inventory_includes_unsupported_source_geometry() {
        let mut app = authority_app();
        app.contours[2].points.push([6000., 4000.]);
        let (published, skipped) = Model::from_app(&app, &Links::default());
        assert!(skipped > 0);
        assert!(published.walls.is_empty());
        assert_eq!(published.sync.source_ids["walls"], vec!["3"]);
        assert_eq!(published.sync.version, 1);
    }

    #[test]
    fn bridge_identity_and_links_survive_project_reopen() {
        let mut app = App::new_project();
        app.revit_identity
            .links
            .0
            .insert(7, "revit-unique-id".into());
        app.revit_identity.document_id = Some("document-unique-id".into());
        let project_id = app.revit_identity.project_id.clone();
        let saved = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&saved).unwrap(),
                "sync.slab.zip".into(),
            )
            .unwrap();
        assert_eq!(restored.revit_identity.project_id, project_id);
        assert_eq!(
            restored.revit_identity.document_id.as_deref(),
            Some("document-unique-id")
        );
        assert_eq!(
            restored.revit_identity.links.0.get(&7).map(String::as_str),
            Some("revit-unique-id")
        );
        assert_ne!(App::new_project().revit_identity.project_id, project_id);
        let mut legacy = serde_json::from_slice::<serde_json::Value>(&saved).unwrap();
        legacy.as_object_mut().unwrap().remove("revit_identity");
        restored
            .apply_project(
                serde_json::from_value(legacy).unwrap(),
                "legacy.slab.zip".into(),
            )
            .unwrap();
        assert!(!restored.revit_identity.project_id.is_empty());
    }

    #[test]
    fn incoming_changes_cannot_switch_the_project_or_revit_document() {
        let mut app = App::new_project();
        let original = Model::from_app(&app, &Links::default()).0;
        let mut incoming = original.clone();
        incoming.project_id = "another-project".into();
        assert!(app
            .merge_revit_geometry(&original, incoming, &mut Links::default())
            .is_err());
        app.revit_identity.document_id = Some("first-document".into());
        let mut incoming = original.clone();
        incoming.document_id = Some("second-document".into());
        assert!(app
            .merge_revit_geometry(&original, incoming, &mut Links::default())
            .is_err());
        assert!(app.contours.is_empty());
        assert_eq!(
            app.revit_identity.document_id.as_deref(),
            Some("first-document")
        );
    }

    fn rectangle(x: f64, y: f64, side: f64) -> Vec<Point> {
        vec![[x, y], [x + side, y], [x + side, y + side], [x, y + side]]
    }

    #[test]
    fn revit_merge_preserves_ids_and_undo_handles_created_geometry() {
        let mut app = App::default();
        app.building.enabled = true;
        let mut slab = new_contour(1, Kind::Slab);
        slab.points = rectangle(0., 0., 6000.);
        slab.placement.slab.offset_mm = 125.;
        let mut hole = new_contour(2, Kind::Hole);
        hole.parent = Some(1);
        hole.points = rectangle(200., 200., 500.);
        let mut wall = new_contour(3, Kind::Support);
        wall.points = vec![[0., 0.], [6000., 0.]];
        app.contours = vec![slab, hole, wall];
        app.next_id = 4;
        app.sync_stiffness_sources();
        let mut links = Links::default();
        let (original, skipped) = Model::from_app(&app, &links);
        assert_eq!(skipped, 0);

        let mut incoming = original.clone();
        incoming.slabs[0].points.rotate_left(2);
        incoming.slabs[0].points.reverse();
        incoming.holes[0].points = rectangle(1200., 200., 500.);
        incoming.walls[0].points = vec![[0., 200.], [6000., 200.]];
        incoming.walls[0].thickness_mm = 250.;
        incoming.walls.push(Wall {
            id: "revit:new-wall".into(),
            revit_id: Some("new-wall".into()),
            points: vec![[100., 400.], [6000., 400.]],
            ..incoming.walls[0].clone()
        });

        assert_eq!(
            app.merge_revit_geometry(&original, incoming.clone(), &mut links),
            Ok(3)
        );
        assert_eq!(app.contours[1].parent, Some(1));
        assert_eq!(app.source_heights(&app.contours[0]), vec![125.]);
        assert_eq!(
            app.stiffnesses
                .resolved_entry(3)
                .unwrap()
                .material
                .thickness_mm,
            250.
        );
        assert_eq!(app.contours[3].id, 4);
        let (next, _) = Model::from_app(&app, &links);
        assert_eq!(app.merge_revit_geometry(&next, incoming, &mut links), Ok(0));
        assert_eq!(app.contours.len(), 4);
        app.undo();
        assert_eq!(Model::from_app(&app, &Links::default()).0, original);
    }

    #[test]
    fn invalid_revit_opening_does_not_partly_apply() {
        let mut app = App::default();
        app.building.enabled = true;
        let mut slab = new_contour(1, Kind::Slab);
        slab.points = rectangle(0., 0., 4000.);
        app.contours = vec![slab];
        app.next_id = 2;
        app.sync_stiffness_sources();
        let mut links = Links::default();
        let (original, _) = Model::from_app(&app, &links);
        let mut incoming = original.clone();
        incoming.slabs[0].thickness_mm = 300.;
        incoming.holes.push(Hole {
            id: "revit:outside".into(),
            revit_id: Some("outside".into()),
            slab_id: "1".into(),
            points: rectangle(6000., 0., 1000.),
        });
        assert!(app
            .merge_revit_geometry(&original, incoming, &mut links)
            .is_err());
        assert_eq!(Model::from_app(&app, &links).0, original);
        assert!(links.0.is_empty());
    }

    fn member_app() -> App {
        let mut app = App::default();
        app.building.enabled = true; // Bridge UI is available only for storey models.
        let mut beam = new_contour(1, Kind::Beam);
        beam.points = vec![[0., 0.], [6000., 1000.]];
        beam.placement.beam_z_mm = Some(vec![150., 3150.]);
        beam.column_angle = 0.3;
        let mut column = new_contour(2, Kind::Column);
        column.points = vec![[6000., 1000.]];
        column.placement.column_subdivide = true;
        column.calculate_effective_length = true;
        column.mesh_size_mm = 200.;
        column.column_angle = 0.7;
        app.contours = vec![beam, column];
        app.next_id = 3;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app
    }

    #[test]
    fn revit_members_roundtrip_axes_sections_and_single_undo() {
        let mut app = member_app();
        let old_design = app.stiffnesses.design_id(1).unwrap();
        app.stiffnesses
            .designs
            .get_mut(&old_design)
            .unwrap()
            .settings
            .minimum_percent = 0.23;
        app.sync_stiffness_sources();
        // A matching section with a different construction set must not win
        // reuse just because its geometry happens to match the Revit edit.
        let mut conflicting = app.stiffnesses.resolved_entry(1).unwrap();
        conflicting.width_mm += 100.;
        let conflicting_id = app.stiffnesses.add(Family::Beam, conflicting.material);
        app.stiffnesses
            .entries
            .get_mut(&conflicting_id)
            .unwrap()
            .width_mm = conflicting.width_mm;
        app.stiffnesses.split_legacy_entries();
        assert_ne!(
            app.stiffnesses.design_assignments[&conflicting_id],
            old_design
        );
        let mut links = Links::default();
        let (published, skipped) = Model::from_app(&app, &links);
        assert_eq!(skipped, 0);
        assert_eq!(
            published.beams[0].points,
            [[0., 0., 150.], [6000., 1000., 3150.]]
        );
        assert_eq!(published.columns[0].angle_rad, 0.7);
        let assignments = app.stiffnesses.assignments.clone();
        let materials = app.stiffnesses.contour_materials.clone();
        let designs: BTreeMap<_, _> = [1, 2].map(|id| (id, app.stiffnesses.design_id(id))).into();
        assert_eq!(
            app.merge_revit_geometry(&published, published.clone(), &mut links),
            Ok(0)
        );
        assert!(app.history.is_empty());
        assert_eq!(app.stiffnesses.assignments, assignments);
        let mut half_turn = published.clone();
        half_turn.columns[0].angle_rad += std::f64::consts::PI;
        half_turn.beams[0].angle_rad += std::f64::consts::PI;
        assert_eq!(
            app.merge_revit_geometry(&published, half_turn, &mut links),
            Ok(0)
        );
        let mut incoming = published.clone();
        incoming.beams[0].points[1][2] += 800.;
        incoming.beams[0].width_mm += 100.;
        incoming.beams[0].angle_rad += 0.2;
        incoming.columns[0]
            .points
            .iter_mut()
            .for_each(|p| p[0] += 500.);
        incoming.columns[0].points[1][2] += 500.;
        incoming.columns[0].height_mm += 75.;
        incoming.columns.push(Member {
            id: "revit:new-column".into(),
            revit_id: Some("new-column".into()),
            points: [[3000., 1000., -200.], [3000., 1000., 4000.]],
            ..incoming.columns[0].clone()
        });
        assert_eq!(
            app.merge_revit_geometry(&published, incoming.clone(), &mut links),
            Ok(3)
        );
        assert_eq!(app.history.len(), 1);
        assert!(app.contours[1].placement.column_subdivide);
        assert!(app.contours[1].calculate_effective_length);
        assert_eq!(app.contours[1].mesh_size_mm, 200.);
        for id in [1, 2] {
            assert_eq!(
                app.stiffnesses.contour_materials.get(&id),
                materials.get(&id)
            );
            assert_eq!(app.stiffnesses.design_id(id), designs[&id]);
        }
        app.stiffnesses.validate(&app.contours).unwrap();
        let saved = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&saved).unwrap(),
                PathBuf::from("revit-members.slab.zip"),
            )
            .unwrap();
        assert_eq!(
            Model::from_app(&restored, &Links::default()).0,
            Model::from_app(&app, &Links::default()).0
        );
        assert_eq!(app.source_beam_path(&app.contours[0])[1][2], 3950.);
        assert_eq!(
            app.stiffnesses.resolved_entry(1).unwrap().width_mm,
            incoming.beams[0].width_mm
        );
        let (next, _) = Model::from_app(&app, &links);
        assert_eq!(app.merge_revit_geometry(&next, incoming, &mut links), Ok(0));
        app.undo();
        assert_eq!(Model::from_app(&app, &Links::default()).0, published);
        app.stiffnesses.validate(&app.contours).unwrap();
    }

    #[test]
    fn invalid_revit_member_is_atomic_and_legacy_payload_is_compatible() {
        let mut app = member_app();
        let mut links = Links::default();
        let (published, _) = Model::from_app(&app, &links);
        for defect in 0..3 {
            let mut incoming = published.clone();
            incoming.beams[0].width_mm += 100.;
            match defect {
                0 => incoming.columns[0].points[1][0] += 1.,
                1 => incoming.columns[0].height_mm = -1.,
                _ => incoming.columns[0].id = "1".into(),
            }
            assert!(app
                .merge_revit_geometry(&published, incoming, &mut links)
                .is_err());
            assert_eq!(Model::from_app(&app, &links).0, published);
            assert!(app.history.is_empty());
        }
        let mut legacy = serde_json::to_value(&published).unwrap();
        legacy.as_object_mut().unwrap().remove("beams");
        legacy.as_object_mut().unwrap().remove("columns");
        let legacy: Model = serde_json::from_value(legacy).unwrap();
        assert!(legacy.beams.is_empty() && legacy.columns.is_empty());
        assert_eq!(
            app.merge_revit_geometry(&published, legacy, &mut links),
            Ok(0)
        );
        assert_eq!(app.contours.len(), 2); // omissions never delete linked FEM members.
    }

    #[test]
    fn revit_unchanged_horizontal_beam_keeps_storey_anchor() {
        let mut app = member_app();
        app.contours[0].placement.beam_z_mm = None;
        app.contours[0].placement.slab = model::LevelRef {
            anchor: model::LevelAnchor::Top,
            offset_mm: -150.,
        };
        let placement = app.contours[0].placement.clone();
        let mut links = Links::default();
        let (published, _) = Model::from_app(&app, &links);
        assert_eq!(published.beams[0].points[0][2], 2850.);
        assert_eq!(
            app.merge_revit_geometry(&published, published.clone(), &mut links),
            Ok(0)
        );
        assert_eq!(app.contours[0].placement, placement);
        assert!(app.history.is_empty());
    }

    #[test]
    fn revit_member_import_creates_open_free_beam_and_converts_a_line_curve() {
        let mut app = member_app();
        app.contours[0].placement.beam_z_mm = None;
        app.contours[0].curves = vec![Curve::Line(
            app.contours[0].points[0],
            app.contours[0].points[1],
        )];
        let mut links = Links::default();
        let (published, _) = Model::from_app(&app, &links);
        let mut incoming = published.clone();
        incoming.beams[0].points[1][2] += 750.;
        incoming.beams.push(Member {
            id: "revit:new-beam".into(),
            revit_id: Some("new-beam".into()),
            points: [[0., 2000., 100.], [6000., 2000., 3100.]],
            ..incoming.beams[0].clone()
        });
        assert_eq!(
            app.merge_revit_geometry(&published, incoming, &mut links),
            Ok(2)
        );
        for beam in app.contours.iter().filter(|c| c.kind == Kind::Beam) {
            assert!(!beam.closed());
            assert!(beam.is_free_beam() && beam.curves.is_empty());
            model::validate_candidate(&app.contours, beam).unwrap();
        }
        app.stiffnesses.validate(&app.contours).unwrap();
    }
}
