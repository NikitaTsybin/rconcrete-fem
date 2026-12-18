//! Identity-preserving 2D DXF/DWG export and updates.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[path = "external_editor_dxf.rs"]
mod dxf;

#[cfg(test)]
#[path = "external_editor_tests.rs"]
mod tests;
#[path = "external_editor_ui.rs"]
mod ui;

const APPID: &str = "RCONCRETE_FEM";
const FORMAT: &str = "rconcrete-external-editor";
const EPS: f64 = 1e-5;
const MAX_POINTS: usize = 500_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Vertex {
    point: Point,
    bulge: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shape {
    vertices: Vec<Vertex>,
    closed: bool,
    angle: f64,
}
#[derive(Clone, Serialize, Deserialize)]
struct Item {
    id: u64,
    kind: Kind,
    parent: Option<u64>,
    floor: u64,
    group: Option<u64>,
    offset: Point,
    original: Shape,
    section: Option<[f64; 2]>,
    readonly: Option<String>,
    layer: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Manifest {
    format: String,
    version: u32,
    project: String,
    export: String,
    items: Vec<Item>,
}
#[derive(Serialize, Deserialize)]
struct Tag {
    project: String,
    id: u64,
}
struct Prepared {
    manifest: Manifest,
    shapes: BTreeMap<u64, Shape>,
    shape_errors: BTreeMap<u64, String>,
    warnings: Vec<String>,
}
struct Patch {
    replacements: BTreeMap<u64, Contour>,
    descriptions: Vec<String>,
    skipped_deleted: usize,
    skipped_missing_dxf: usize,
}
#[derive(Clone, Serialize, Deserialize)]
struct Accepted {
    file: Shape,
    model: Shape,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) enum LayerOrder {
    #[default]
    FloorType,
    TypeFloor,
}
impl LayerOrder {
    fn label(self) -> &'static str {
        match self {
            Self::FloorType => "этаж_тип",
            Self::TypeFloor => "тип_этаж",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum ExportFormat {
    #[default]
    Dxf,
    Dwg,
}

impl ExportFormat {
    fn label(self) -> &'static str {
        match self {
            Self::Dxf => "DXF",
            Self::Dwg => "DWG",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Dxf => "dxf",
            Self::Dwg => "dwg",
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Ledger {
    #[serde(default)]
    pub(super) layer_order: LayerOrder,
    #[serde(default)]
    export_format: ExportFormat,
    export: String,
    shapes: BTreeMap<u64, Accepted>,
}
impl Ledger {
    pub(super) fn validate(&self) -> Result<(), String> {
        let all = || self.shapes.values().flat_map(|a| [&a.file, &a.model]);
        if self.export.len() > 128
            || self.shapes.len() > 100_000
            || all().map(|s| s.vertices.len()).sum::<usize>() > MAX_POINTS * 2
            || all().any(|s| {
                !s.angle.is_finite()
                    || s.vertices.iter().any(|v| {
                        !v.bulge.is_finite()
                            || v.point.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
                    })
            })
        {
            return Err("Некорректное состояние внешнего редактора".into());
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct State {
    prepared: Option<Prepared>,
    review: Option<Result<Patch, String>>,
    job: Option<mpsc::Receiver<Result<Option<Prepared>, String>>>,
    // Acknowledged file/model baselines persist in the project for repeated edits.
    pub(super) ledger: Ledger,
}
impl State {
    pub(super) fn restore(ledger: Ledger) -> Self {
        Self {
            ledger,
            ..Default::default()
        }
    }
}

fn near(a: Point, b: Point) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) <= EPS
}
impl Shape {
    fn same(&self, other: &Self) -> bool {
        let n = self.vertices.len();
        if n != other.vertices.len()
            || n == 0
            || self.closed != other.closed
            || (self.angle - other.angle).sin().abs() > 1e-9
            || (self.angle - other.angle).cos() < 0.999999999
        {
            return false;
        }
        for reverse in [false, true] {
            for offset in 0..if self.closed { n } else { 1 } {
                let index = |i: usize| {
                    if reverse {
                        (offset + n - 1 - i) % n
                    } else {
                        (offset + i) % n
                    }
                };
                if (0..n).all(|i| {
                    let j = index(i);
                    let bulge = if !self.closed && i == n - 1 {
                        0.
                    } else if reverse {
                        -other.vertices[(j + n - 1) % n].bulge
                    } else {
                        other.vertices[j].bulge
                    };
                    near(self.vertices[i].point, other.vertices[j].point)
                        && (self.vertices[i].bulge - bulge).abs() <= 1e-9
                }) {
                    return true;
                }
            }
        }
        false
    }

    fn from_contour(c: &Contour) -> Result<Self, String> {
        let mut vertices = vec![];
        if c.curves.is_empty()
            || c.curves
                .iter()
                .any(|s| matches!(s, Curve::Spline { .. } | Curve::Ellipse(_)))
        {
            vertices.extend(c.points.iter().map(|&point| Vertex { point, bulge: 0. }));
        } else {
            for curve in &c.curves {
                let (a, b) = curve.endpoints();
                if vertices.last().is_some_and(|v: &Vertex| !near(v.point, a)) {
                    return Err(format!(
                        "{}: разрыв последовательности дуг",
                        c.display_name()
                    ));
                }
                if !vertices.is_empty() {
                    vertices.pop();
                }
                let bulge = match curve {
                    Curve::Line(..) => 0.,
                    Curve::Arc([a, m, b]) => {
                        let dim = curve.arc_dimensions().ok_or("Вырожденная дуга")?;
                        let chord = (b[0] - a[0]).hypot(b[1] - a[1]);
                        let cross = (m[0] - a[0]) * (b[1] - a[1]) - (m[1] - a[1]) * (b[0] - a[0]);
                        // Midpoint of the arc, not the arbitrary through-point.
                        let sagitta = (dim.midpoint[0] - (a[0] + b[0]) * 0.5)
                            .hypot(dim.midpoint[1] - (a[1] + b[1]) * 0.5);
                        cross.signum() * 2. * sagitta / chord
                    }
                    _ => unreachable!(),
                };
                vertices.push(Vertex { point: a, bulge });
                vertices.push(Vertex {
                    point: b,
                    bulge: 0.,
                });
            }
            if c.closed()
                && vertices.len() > 1
                && near(vertices[0].point, vertices.last().unwrap().point)
            {
                vertices.pop();
            }
        }
        if vertices.is_empty() {
            return Err(format!("{}: пустая геометрия", c.display_name()));
        }
        Ok(Self {
            vertices,
            closed: c.closed(),
            angle: if c.kind == Kind::Column {
                c.column_angle
            } else {
                0.
            },
        })
    }

    fn apply(&self, c: &Contour) -> Result<Contour, String> {
        if self.vertices.iter().any(|v| {
            v.point.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
                || !v.bulge.is_finite()
                || v.bulge.abs() > 1e6
        }) {
            return Err("Некорректные координаты или дуга в чертеже".into());
        }
        if self.closed != c.closed() {
            return Err(format!("{}: изменено замыкание объекта", c.display_name()));
        }
        let mut out = c.clone();
        out.points = self.vertices.iter().map(|v| v.point).collect();
        out.curves.clear();
        if c.kind == Kind::Column {
            out.column_angle = self.angle;
        }
        if c.is_free_beam() {
            if out.points.len() != c.points.len()
                || self.vertices.iter().any(|v| v.bulge.abs() > 1e-12)
            {
                return Err("Свободная 3D-балка: в пилоте можно менять XY без изменения числа вершин и без дуг; Z сохраняются".into());
            }
            return Ok(out);
        }
        if self.vertices.iter().any(|v| v.bulge.abs() > 1e-12) {
            if self.vertices.len() < 2 {
                return Err("Дуга должна иметь два конца".into());
            }
            for i in 0..if self.closed {
                self.vertices.len()
            } else {
                self.vertices.len() - 1
            } {
                let v = &self.vertices[i];
                let b = self.vertices[(i + 1) % self.vertices.len()].point;
                let a = v.point;
                if v.bulge.abs() < 1e-12 {
                    out.curves.push(Curve::Line(a, b));
                } else {
                    if near(a, b) {
                        return Err("Дуга с совпадающими концами".into());
                    }
                    let m = [
                        (a[0] + b[0]) * 0.5 + (b[1] - a[1]) * v.bulge * 0.5,
                        (a[1] + b[1]) * 0.5 - (b[0] - a[0]) * v.bulge * 0.5,
                    ];
                    out.curves.push(Curve::Arc([a, m, b]));
                }
            }
            out.rebuild()?;
        }
        Ok(out)
    }
}

fn readonly(c: &Contour) -> Option<String> {
    if c.grid.is_some() {
        Some("параметрическая сетка — измените её параметры в FEM".into())
    } else if c.placement.cut_source.is_some() || c.placement.rigid_link_targets.is_some() {
        Some("автоматически построенная геометрия — измените её исходные элементы".into())
    } else if c
        .curves
        .iter()
        .any(|s| matches!(s, Curve::Spline { .. } | Curve::Ellipse(_)))
    {
        Some("сплайн или эллипс: в пилоте экспортируется справочная полилиния".into())
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum Scope {
    Model,
    Selection,
}

fn source_contours(app: &App, scope: Scope) -> impl Iterator<Item = &Contour> + Clone {
    app.contours.iter().filter(move |c| {
        c.placement.space_load.is_none()
            && c.placement.cut_source.is_none()
            && match scope {
                Scope::Model => true,
                Scope::Selection => app.is_selected(c.id) && app.selectable(c),
            }
    })
}

fn export(app: &App, scope: Scope) -> Result<(String, Vec<String>), String> {
    let sources = source_contours(app, scope);
    let count = sources.clone().count();
    if count == 0 {
        return Err(match scope {
            Scope::Model => "Нет объектов для внешнего редактора",
            Scope::Selection => "Выделите исходные контуры для экспорта",
        }
        .into());
    }
    if count > 100_000 {
        return Err("Пилот: не более 100000 объектов".into());
    }
    let owner = |c: &Contour| {
        if c.kind == Kind::Axis {
            0
        } else {
            app.building.owner(c.id)
        }
    };
    let library = app.stiffnesses.for_variant(app.stiffness_variant);
    let mut items = vec![];
    let mut warnings = vec![];
    let mut total = 0;
    for c in sources {
        let shape = Shape::from_contour(c)?;
        if !shape.angle.is_finite()
            || shape.vertices.iter().any(|v| {
                !v.bulge.is_finite() || v.point.iter().any(|x| !x.is_finite() || x.abs() > 1e9)
            })
        {
            return Err(format!("{}: некорректная геометрия", c.display_name()));
        }
        total += shape.vertices.len();
        if total > MAX_POINTS {
            return Err("Превышено 500000 исходных вершин".into());
        }
        let section = if c.kind == Kind::Column {
            let s = library
                .resolved_entry(c.id)
                .ok_or_else(|| format!("{}: не назначено сечение", c.display_name()))?;
            if [s.width_mm, s.material.thickness_mm]
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || *v > 1e6)
            {
                return Err(format!("{}: некорректное сечение", c.display_name()));
            }
            Some([s.width_mm, s.material.thickness_mm])
        } else {
            None
        };
        let reason = readonly(c);
        if let Some(reason) = &reason {
            warnings.push(format!("{}: только просмотр ({reason})", c.display_name()));
        }
        items.push(Item {
            id: c.id,
            kind: c.kind,
            parent: c.parent,
            floor: owner(c),
            group: c.placement.floor_group,
            offset: [0., 0.],
            original: shape,
            section,
            readonly: reason,
            layer: dxf::source_layer(c, owner(c), app.external_editor.ledger.layer_order),
        });
    }
    let manifest = Manifest {
        format: FORMAT.into(),
        version: 1,
        project: app.revit_identity.project_id().into(),
        export: revit_bridge::Identity::default().project_id().into(),
        items,
    };
    Ok((dxf::write(&manifest)?, warnings))
}

fn export_file(app: &App, scope: Scope) -> Result<(Vec<u8>, Vec<String>), String> {
    let (text, warnings) = export(app, scope)?;
    let bytes = match app.external_editor.ledger.export_format {
        ExportFormat::Dxf => text.into_bytes(),
        ExportFormat::Dwg => mini_fem_dwg_reader::write_dwg_from_dxf(text.as_bytes())
            .map_err(|e| format!("Ошибка записи DWG: {e}"))?,
    };
    Ok((bytes, warnings))
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn save_project_dxf(app: &App, path: &std::path::Path) -> Result<(), String> {
    let (text, _) = export(app, Scope::Model)?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn patch(app: &App, p: &Prepared) -> Result<Patch, String> {
    if p.manifest.project != app.revit_identity.project_id() {
        return Err("Чертёж относится к другому проекту FEM".into());
    }
    let current = app
        .contours
        .iter()
        .map(|c| (c.id, c))
        .collect::<BTreeMap<_, _>>();
    let mut changed = BTreeMap::new();
    let mut groups = BTreeMap::<u64, Shape>::new();
    let mut skipped_deleted = 0;
    let mut skipped_missing_dxf = 0;
    for item in &p.manifest.items {
        let Some(&c) = current.get(&item.id) else {
            skipped_deleted += 1;
            continue;
        };
        // Older DXF exports can still contain these derived contours.
        if c.placement.cut_source.is_some() {
            continue;
        }
        if let Some(error) = p.shape_errors.get(&c.id) {
            return Err(error.clone());
        }
        let Some(shape) = p.shapes.get(&c.id) else {
            skipped_missing_dxf += 1;
            continue;
        };
        if c.kind != item.kind
            || c.parent != item.parent
            || c.placement.floor_group != item.group
            || (c.kind != Kind::Axis && app.building.owner(c.id) != item.floor)
        {
            return Err(format!(
                "{}: после экспорта изменились тип, этаж или связи",
                c.display_name()
            ));
        }
        let now = Shape::from_contour(c)?;
        let accepted = if app.external_editor.ledger.export == p.manifest.export {
            app.external_editor.ledger.shapes.get(&c.id)
        } else {
            None
        };
        let file_base = accepted.map_or(&item.original, |a| &a.file);
        let model_base = accepted.map_or(&item.original, |a| &a.model);
        if shape.same(file_base) || shape.same(&now) {
            continue;
        }
        if let Some(reason) = &item.readonly {
            return Err(format!("{}: {reason}", c.display_name()));
        }
        if !now.same(model_base) && !now.same(&item.original) {
            return Err(format!(
                "{} изменён в FEM после экспорта: требуется новый экспорт",
                c.display_name()
            ));
        }
        if let Some(group) = c.placement.floor_group {
            if groups.get(&group).is_some_and(|s| !s.same(shape)) {
                return Err(format!(
                    "Связанные элементы группы {group} изменены в чертеже по-разному"
                ));
            }
            groups.insert(group, shape.clone());
        }
        changed.insert(c.id, shape.clone());
    }
    // One edited storey instance updates every linked instance; conflicting
    // independently edited instances were rejected above, before mutation.
    for c in &app.contours {
        if let Some(shape) = c.placement.floor_group.and_then(|g| groups.get(&g)) {
            changed.insert(c.id, shape.clone());
        }
    }
    let mut replacements = BTreeMap::new();
    let mut descriptions = vec![];
    let mut candidate = app.contours.clone();
    let mut total = 0;
    for c in &mut candidate {
        if let Some(shape) = changed.get(&c.id) {
            if app.generator_readonly(c.id) {
                return Err(format!(
                    "{}: изменяется через исходный узел генератора",
                    c.display_name()
                ));
            }
            if c.placement.movement_locked || app.is_kind_locked(c.kind) {
                return Err(format!("{}: перемещение заблокировано", c.display_name()));
            }
            if let Some(reason) = readonly(c) {
                return Err(format!("{}: {reason}", c.display_name()));
            }
            let mut out = shape.apply(c)?;
            total += out.points.len();
            if total > MAX_POINTS {
                return Err("Слишком много точек после построения дуг".into());
            }
            // Side numbering cannot be guessed after adding/removing vertices.
            if out.points.len() != c.points.len()
                && out
                    .refinement
                    .as_ref()
                    .is_some_and(|r| !r.inactive_edges.is_empty())
            {
                out.refinement.as_mut().unwrap().inactive_edges.clear();
                descriptions.push(format!(
                    "{}: сброшены отключённые стороны области суммирования",
                    c.display_name()
                ));
            }
            let original_shape = Shape::from_contour(c)?;
            let description = if c.kind == Kind::Column {
                let mut changes = vec![];
                let from = original_shape.vertices[0].point;
                let to = out.points[0];
                if !near(from, to) {
                    changes.push(format!(
                        "смещение X: {:+.3} мм, Y: {:+.3} мм",
                        to[0] - from[0],
                        to[1] - from[1]
                    ));
                }
                let angle = out.column_angle - c.column_angle;
                let rotation = angle.sin().atan2(angle.cos());
                if rotation.abs() > 1e-9 {
                    changes.push(format!("поворот на {:+.3} град.", rotation.to_degrees()));
                }
                if changes.is_empty() {
                    "обновлено положение".into()
                } else {
                    changes.join("; ")
                }
            } else {
                let before = original_shape.vertices.len();
                let after = shape.vertices.len();
                let mut text = if before == after {
                    "изменена геометрия".into()
                } else {
                    format!("вершин было {before}, стало {after}")
                };
                if !out.curves.is_empty() {
                    text.push_str(" · с дугами");
                }
                text
            };
            descriptions.push(format!("{}: {description}", c.display_name()));
            replacements.insert(c.id, out.clone());
            *c = out;
        }
    }
    // Validate edited objects, their hosts and dependent openings, not every
    // unrelated source object (and not O(N²) validation on a no-op import).
    let mut affected = replacements.keys().copied().collect::<BTreeSet<_>>();
    for c in &candidate {
        if replacements.contains_key(&c.id) {
            if let Some(parent) = c.parent {
                affected.insert(parent);
            }
        }
    }
    for c in &candidate {
        if c.parent.is_some_and(|id| affected.contains(&id)) {
            affected.insert(c.id);
        }
    }
    for c in candidate
        .iter()
        .filter(|c| affected.contains(&c.id) && c.placement.cut_source.is_none())
    {
        model::validate_candidate(&candidate, c)
            .map_err(|e| format!("{}: {e}", c.display_name()))?;
    }
    Ok(Patch {
        replacements,
        descriptions,
        skipped_deleted,
        skipped_missing_dxf,
    })
}

impl App {
    fn apply_external_editor(&mut self, p: &Prepared) -> Result<usize, String> {
        if self.external_editor_blocked() {
            return Err("Завершите редактирование/расчёт и разблокируйте исходные данные".into());
        }
        let patch = patch(self, p)?;
        let count = patch.replacements.len();
        if count == 0 {
            return Ok(0);
        }
        let acknowledged = patch
            .replacements
            .iter()
            .map(|(&id, c)| {
                Shape::from_contour(c).map(|model| {
                    (
                        id,
                        Accepted {
                            file: p.shapes.get(&id).cloned().unwrap_or_else(|| model.clone()),
                            model,
                        },
                    )
                })
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        self.push_contour_property_undo();
        let affects = patch
            .replacements
            .values()
            .any(|c| c.kind.affects_calculation());
        for c in &mut self.contours {
            if let Some(out) = patch.replacements.get(&c.id) {
                *c = out.clone();
            }
        }
        if self.external_editor.ledger.export != p.manifest.export {
            self.external_editor
                .ledger
                .export
                .clone_from(&p.manifest.export);
            self.external_editor.ledger.shapes.clear();
        }
        self.external_editor.ledger.shapes.extend(acknowledged);
        // Geometry-only propagation above is already complete. Do not let the
        // generic floor synchronizer copy unrelated properties from an instance.
        self.building_sync.floor_instances.clear();
        self.sync_building_objects();
        self.sync_slab_cuts();
        self.sync_stiffness_sources();
        self.slab_cache = None;
        self.spatial.cache_reset();
        if affects {
            self.clear_mesh();
        }
        self.prune_selection();
        Ok(count)
    }
}
