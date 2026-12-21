//! Common and category-specific properties of the current selection.
use super::*;
#[path = "element_table.rs"]
pub(super) mod element_table;
use crate::plan_trace::{
    model::{LevelAnchor, LevelRef},
    stiffness::Family,
    underlay::Transform,
};
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, Hash)]
pub(super) enum Item {
    Contour(u64),
    Underlay(u64),
    Dimension(u64),
}
impl Item {
    fn id(self) -> u64 {
        match self {
            Self::Contour(id) | Self::Underlay(id) | Self::Dimension(id) => id,
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    pub open: bool,
    // A tree lookup must not replace or extend the scene selection.
    tree_target: Option<(Item, u64)>,
    category: String,
    undo: BTreeMap<usize, Snapshot>,
    ground_removals: BTreeMap<usize, soil_settings::RemovedGround>,
    last_edit: Option<(egui::Id, usize)>,
    indices: BTreeMap<u64, usize>,
    floor_copies: Option<FloorCopies>,
}
impl State {
    pub(super) fn follow_selection(&mut self) {
        if self.tree_target.take().is_some() {
            self.last_edit = None;
            self.floor_copies = None;
        }
    }
}
struct FloorCopies {
    ids: Vec<u64>,
    floors: BTreeSet<u64>,
    anchor: Option<u64>,
    error: Option<String>,
}
impl FloorCopies {
    fn set_checked(&mut self, floors: &[building::Floor], row: usize, checked: bool, range: bool) {
        let floor = floors[row].id;
        let anchor = self
            .anchor
            .and_then(|id| floors.iter().position(|f| f.id == id));
        let start = if range { anchor.unwrap_or(row) } else { row };
        if !range || anchor.is_none() {
            self.anchor = Some(floor);
        }
        let ids = floors[start.min(row)..=start.max(row)].iter().map(|f| f.id);
        if checked {
            self.floors.extend(ids);
        } else {
            for id in ids {
                self.floors.remove(&id);
            }
            if self.floors.is_empty() {
                self.floors.insert(floor);
            }
        }
        self.error = None;
    }

    fn set_all_checked(&mut self, floors: &[building::Floor], checked: bool) {
        if checked {
            self.floors.extend(floors.iter().map(|f| f.id));
        } else if let Some(keep) = self
            .anchor
            .filter(|id| self.floors.contains(id))
            .or_else(|| {
                floors
                    .iter()
                    .find(|f| self.floors.contains(&f.id))
                    .map(|f| f.id)
            })
        {
            self.floors = BTreeSet::from([keep]);
        }
        self.error = None;
    }
}

#[cfg(test)]
#[test]
fn floor_copy_range_uses_row_order_and_keeps_one_storey() {
    let floors = [1, 4, 3, 2].map(|id| building::Floor {
        id,
        name: String::new(),
        elevation_mm: 0.,
        height_mm: 3000.,
    });
    let mut draft = FloorCopies {
        ids: vec![1],
        floors: BTreeSet::from([1]),
        anchor: None,
        error: None,
    };
    draft.set_checked(&floors, 1, true, false);
    draft.set_checked(&floors, 3, true, true);
    assert_eq!(draft.floors, BTreeSet::from([1, 2, 3, 4]));
    draft.set_checked(&floors, 3, false, true);
    assert_eq!(draft.floors, BTreeSet::from([1]));
    draft.set_checked(&floors, 0, false, false);
    assert_eq!(draft.floors, BTreeSet::from([1]));
    draft.set_all_checked(&floors, true);
    draft.set_checked(&floors, 3, false, true);
    assert_eq!(draft.floors, BTreeSet::from([2]));
    draft.set_all_checked(&floors, true);
    draft.set_all_checked(&floors, false);
    assert_eq!(draft.floors, BTreeSet::from([1]));
}
struct Snapshot {
    load_edit: Option<rconcrete_egui_data_editor::controlled::Batch>,
    element_edit: Option<(Kind, rconcrete_egui_data_editor::controlled::Batch)>,
    spaces: spaces::Data,
    wind: Option<wind::UndoState>,
    transfer: Option<LoadDefinitions>,
    generator: Option<(generator::Collection, crate::plan_trace::stiffness::Library)>,
    fem_import: Option<project_ui::merge::Undo>,
    removed_sections: Vec<crate::plan_trace::stiffness::RemovedSection>,
    building: building::Building,
    assignments: BTreeMap<u64, u64>,
    thicknesses: BTreeMap<u64, f64>,
    materials: BTreeMap<u64, u64>,
    designs: BTreeMap<u64, u64>,
    keep_mesh: bool,
    contour_removal: bool,
    underlay_names: BTreeMap<u64, String>,
    underlay_transforms: BTreeMap<u64, Transform>,
    underlay_transparency: BTreeMap<u64, f32>,
}
struct LoadDefinitions {
    cases: Vec<crate::plan_trace::loads::LoadCase>,
    combinations: Vec<crate::plan_trace::load_combinations::Combination>,
    active_load: u64,
    active_combination: u64,
}
#[derive(Clone, Copy)]
pub(super) enum UnderlayProperty {
    Insertion(usize),
    Scale(usize),
    Rotation,
}
impl UnderlayProperty {
    fn read(self, transform: Transform) -> f64 {
        match self {
            Self::Insertion(axis) => transform.origin[axis],
            Self::Scale(axis) => transform.scale[axis],
            Self::Rotation => transform.angle.to_degrees(),
        }
    }
    fn write(self, transform: &mut Transform, value: f64) {
        match self {
            Self::Insertion(axis) => transform.origin[axis] = value,
            Self::Scale(axis) => transform.scale[axis] = value,
            Self::Rotation => transform.angle = value.to_radians(),
        }
    }
}
pub(super) enum Change {
    SpaceType(String),
    SpaceTypeId(Option<u64>),
    SpaceTopAnchor(Option<LevelAnchor>),
    SpaceTopOffset(f64),
    ReceivesWind(bool),
    AuxiliaryColor([u8; 3]),
    AuxiliaryWidth(f32),
    AxisExtension(f64),
    LoadColor(Option<[u8; 3]>),
    LoadDirection(crate::plan_trace::loads::Direction),
    RestraintDof(u8, bool),
    BeamRelease(usize, u8, bool),
    Name(String),
    Floor(u64),
    UnderlayOffset(f64),
    UnderlayView(Option<u64>),
    Stiffness(u64),
    Thickness(f64),
    PhysicalAnchor(model::PhysicalAnchor),
    PhysicalOffset(f64),
    Material(u64),
    Design(u64),
    MeshSize(f64),
    RegionSize(f64),
    ColumnSubdivide(bool),
    ColumnAngle(f64),
    ColumnCoordinate(usize, f64),
    WallRigidZones(bool),
    WallOpeningBottom(f64),
    WallOpeningHeight(f64),
    EffectiveLength(bool),
    Anchor(usize, LevelAnchor),
    BeamLevel(Option<LevelAnchor>),
    Offset(usize, f64),
    LoadMagnitude(crate::plan_trace::loads::Magnitude),
    LoadAdditive(bool),
    LoadCase(u64),
    LoadMeshConstraint(bool),
    SlabRigidZ(f64),
    IgnoreOpening(bool),
    RigidOffset(usize, f64),
    CutOtherSlabs(bool),
    MovementLock(bool),
    UnderlayTransform(UnderlayProperty, f64),
    UnderlayTransparency(f32),
}
fn common<T: PartialEq + Clone>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let value = values.next()?;
    values.all(|v| v == value).then_some(value)
}

fn column_number_edit(
    ui: &mut egui::Ui,
    field: &str,
    value: Option<f64>,
    precision: usize,
    enabled: bool,
    hint: &str,
) -> Option<(f64, egui::Id)> {
    let id = ui.scope_id().with(field);
    let (mut draft, mut dirty) = ui
        .ctx()
        .data(|data| data.get_temp::<(String, bool)>(id))
        .unwrap_or_default();
    if !dirty {
        draft = value.map_or_else(String::new, |v| format!("{v:.precision$}"));
    }
    let response = ui
        .add_enabled(
            enabled,
            egui::TextEdit::singleline(&mut draft)
                .id(id.with("input"))
                .desired_width(110.)
                .hint_text("Различные")
                .char_limit(40),
        )
        .on_hover_text(hint);
    dirty |= response.changed();
    let commit = dirty
        && (response.lost_focus()
            || response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
    let change = commit.then(|| {
        dirty = false;
        (
            mini_fem::numeric::parse(&draft).unwrap_or(f64::NAN),
            response.id,
        )
    });
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, (draft, dirty)));
    change
}

pub(super) fn family(kind: Kind) -> Option<Family> {
    match kind {
        Kind::Slab => Some(Family::Slab),
        Kind::Support => Some(Family::Wall),
        Kind::Beam => Some(Family::Beam),
        Kind::Column => Some(Family::Column),
        _ => None,
    }
}
#[derive(Clone, Copy)]
struct Quantities {
    length_m: f64,
    area_m2: f64,
    volume_m3: f64,
    height_mm: Option<f64>,
}
fn path_length(points: &[Point], closed: bool) -> f64 {
    let open = points
        .windows(2)
        .map(|p| (p[1][0] - p[0][0]).hypot(p[1][1] - p[0][1]))
        .sum::<f64>();
    open + if closed && points.len() > 2 {
        let a = points[0];
        let b = *points.last().unwrap();
        (a[0] - b[0]).hypot(a[1] - b[1])
    } else {
        0.
    }
}
impl App {
    fn property_snapshot(&self, keep_mesh: bool) -> Snapshot {
        Snapshot {
            load_edit: None,
            element_edit: None,
            spaces: self.spaces.data.clone(),
            wind: None,
            transfer: None,
            generator: None,
            fem_import: None,
            removed_sections: vec![],
            building: self.building.clone(),
            assignments: self.stiffnesses.assignments.clone(),
            thicknesses: self.stiffnesses.plate_thickness_mm.clone(),
            materials: self.stiffnesses.contour_materials.clone(),
            designs: self.stiffnesses.contour_designs.clone(),
            keep_mesh,
            contour_removal: false,
            underlay_names: self
                .underlays
                .iter()
                .map(|u| (u.id, u.name.clone()))
                .collect(),
            underlay_transforms: BTreeMap::new(),
            underlay_transparency: BTreeMap::new(),
        }
    }
    pub(super) fn push_contour_metadata_undo(&mut self) {
        self.push_property_snapshot(self.property_snapshot(true));
    }
    pub(super) fn push_ground_removal(&mut self, removed: soil_settings::RemovedGround) {
        self.properties.ground_removals.insert(self.history.len(), removed);
        // Reserve the normal undo position without copying the entire building.
        self.history.push(Vec::new());
        self.properties.last_edit = None;
    }
    pub(super) fn undo_ground_removal(&mut self) -> bool {
        let Some(index) = self.history.len().checked_sub(1) else { return false };
        if !self.properties.ground_removals.contains_key(&index) {
            return false;
        }
        if self.soil_progress_status().is_some() {
            self.status = "Дождитесь завершения расчёта основания.".into();
            return true;
        }
        let removed = self.properties.ground_removals.remove(&index).unwrap();
        self.history.pop();
        self.properties.last_edit = None;
        self.restore_ground(removed);
        true
    }
    pub(super) fn remove_unused_sections(&mut self, ids: &BTreeSet<u64>) -> usize {
        let used = self.used_section_ids();
        let remove = ids
            .iter()
            .copied()
            .filter(|id| !used.contains(id) && self.stiffnesses.entries.contains_key(id))
            .collect::<BTreeSet<_>>();
        if remove.is_empty() {
            return 0;
        }
        let mut snapshot = self.property_snapshot(true);
        snapshot.removed_sections = self.stiffnesses.remove_sections(&remove);
        self.push_property_snapshot(snapshot);
        self.sync_stiffness_sources();
        self.status = format!("Удалено неиспользуемых сечений: {}", remove.len());
        remove.len()
    }
    pub(super) fn push_wind_undo(&mut self) {
        let mut snapshot = self.property_snapshot(false);
        snapshot.wind = Some(self.wind_snapshot());
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn push_load_transfer_undo(&mut self) {
        let mut snapshot = self.property_snapshot(true);
        snapshot.transfer = Some(LoadDefinitions {
            cases: self.load_cases.clone(),
            combinations: self.combinations.clone(),
            active_load: self.active_load,
            active_combination: self.active_combination,
        });
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn transfer_undo_case(&self, index: usize) -> Option<u64> {
        let transfer = self.properties.undo.get(&index)?.transfer.as_ref()?;
        let id = self.load_cases.last()?.id;
        self.analysis_input
            .as_ref()?
            .transferred_case(id)
            .then_some(id)
            .filter(|_| self.load_cases.len() == transfer.cases.len() + 1)
    }
    pub(super) fn push_space_types_undo(&mut self) {
        let snapshot = self.property_snapshot(true);
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn remember_space_types_edit(&mut self, widget: egui::Id) {
        self.remember_property_edit(widget, true);
    }
    pub(super) fn remove_space_type_case(&mut self, id: u64) {
        fn clear(data: &mut spaces::Data, id: u64) {
            for t in data.types.values_mut() {
                for l in &mut t.loads {
                    if l.case == Some(id) {
                        l.case = None;
                    }
                }
            }
        }
        clear(&mut self.spaces.data, id);
        for snapshot in self.properties.undo.values_mut() {
            clear(&mut snapshot.spaces, id);
        }
    }
    pub(super) fn push_contour_property_undo(&mut self) {
        let snapshot = self.property_snapshot(false);
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn push_fem_import_undo(&mut self, undo: project_ui::merge::Undo, keep_mesh: bool) {
        let mut snapshot = self.property_snapshot(keep_mesh);
        snapshot.fem_import = Some(undo);
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn push_generator_undo(&mut self) {
        let mut snapshot = self.property_snapshot(false);
        snapshot.generator = Some((self.generator.undo_collection(), self.stiffnesses.clone()));
        self.push_property_snapshot(snapshot);
    }
    pub(super) fn push_contour_removal_undo(&mut self, affects_mesh: bool) {
        let mut snapshot = self.property_snapshot(!affects_mesh);
        snapshot.contour_removal = true;
        self.push_property_snapshot(snapshot);
    }
    fn push_property_snapshot(&mut self, snapshot: Snapshot) {
        self.properties.undo.insert(self.history.len(), snapshot);
        self.history.push(self.contours.clone());
        self.properties.last_edit = None;
    }
    fn remember_property_edit(&mut self, widget: egui::Id, keep_mesh: bool) -> usize {
        let index = self.history.len();
        if let Some((last_widget, last_index)) = self.properties.last_edit {
            if widget == last_widget && index == last_index + 1 {
                return last_index;
            }
        }
        self.properties
            .undo
            .insert(index, self.property_snapshot(keep_mesh));
        self.history.push(self.contours.clone());
        self.properties.last_edit = Some((widget, index));
        index
    }
    fn apply_underlay_property(
        &mut self,
        items: &[Item],
        property: UnderlayProperty,
        value: f64,
        widget: egui::Id,
    ) {
        let mut changes = Vec::with_capacity(items.len());
        for item in items {
            let Item::Underlay(id) = *item else {
                return;
            };
            let Some(index) = self.underlays.iter().position(|underlay| underlay.id == id) else {
                return;
            };
            let before = self.underlays[index].transform();
            let mut after = before;
            property.write(&mut after, value);
            if let Err(error) = after.validate() {
                self.status = error;
                return;
            }
            if after != before {
                changes.push((index, id, before, after));
            }
        }
        if changes.is_empty() {
            return;
        }
        let index = self.remember_property_edit(widget, true);
        let snapshot = self.properties.undo.get_mut(&index).unwrap();
        for (index, id, before, after) in changes {
            snapshot.underlay_transforms.entry(id).or_insert(before);
            self.underlays[index].set_transform(after);
        }
        self.sync_underlays();
    }
    fn property_quantities(&self, c: &Contour) -> Option<Quantities> {
        let thickness = match c.kind {
            Kind::Slab => {
                self.materials
                    .get(&c.id)
                    .copied()
                    .unwrap_or_default()
                    .thickness_mm
            }
            Kind::Support => {
                self.support_height
                    .materials
                    .get(&c.id)
                    .copied()
                    .unwrap_or_else(crate::plan_trace::fem::element::Material::wall_default)
                    .thickness_mm
            }
            _ => return None,
        };
        if c.kind == Kind::Slab {
            use mini_fem::geo::{Area, BooleanOps, LineString, MultiPolygon, Polygon};
            let polygon = |points: &[Point]| {
                Polygon::new(
                    LineString::from(
                        points
                            .iter()
                            .copied()
                            .map(|p| (p[0], p[1]))
                            .collect::<Vec<_>>(),
                    ),
                    vec![],
                )
            };
            let mut shape = MultiPolygon(vec![polygon(&c.points)]);
            for hole in self
                .contours
                .iter()
                .filter(|h| h.active_hole() && h.parent == Some(c.id))
            {
                shape = shape.difference(&polygon(&hole.points));
            }
            let mut perimeter = 0.;
            for polygon in &shape.0 {
                for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
                    perimeter += path_length(
                        &ring.0.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>(),
                        false,
                    );
                }
            }
            let area_m2 = shape.unsigned_area() / 1e6;
            Some(Quantities {
                length_m: perimeter / 1000.,
                area_m2,
                volume_m3: area_m2 * thickness / 1000.,
                height_mm: None,
            })
        } else {
            let heights = self.source_heights(c);
            let height = heights[1] - heights[0];
            let length = path_length(&c.points, c.closed());
            Some(Quantities {
                length_m: length / 1000.,
                area_m2: length * height.max(0.) / 1e6,
                volume_m3: length * height.max(0.) * thickness / 1e9,
                height_mm: Some(height),
            })
        }
    }
    fn property_quantity_rows(&self, ui: &mut egui::Ui, items: &[Item]) {
        let contours = items
            .iter()
            .filter_map(|i| match i {
                Item::Contour(id) => self.property_contour(*id),
                _ => None,
            })
            .collect::<Vec<_>>();
        if contours.len() != items.len() || contours.is_empty() {
            return;
        }
        if contours.iter().all(|c| c.kind == Kind::Space) {
            let mut area = 0.;
            let mut perimeter = 0.;
            for c in &contours {
                // Descriptive quantities use the fine source boundary, independently
                // of the FE step. The space does not have a calculation mesh.
                area += geometry::area(&c.points).abs() / 1e6;
                perimeter += path_length(&c.points, true) / 1000.;
            }
            egui::Grid::new("space_quantities")
                .num_columns(2)
                .show(ui, |ui| {
                    ui.label("Периметр, м");
                    ui.label(self.display_text.number(perimeter));
                    ui.end_row();
                    ui.label("Площадь, м²");
                    ui.label(self.display_text.number(area));
                    ui.end_row();
                    let volumes = contours
                        .iter()
                        .map(|c| self.space_volume(c.id))
                        .collect::<Option<Vec<_>>>();
                    ui.label("Объём, м³");
                    ui.label(volumes.map_or_else(
                        || "Нет плиты сверху".into(),
                        |v| self.display_text.number(v.iter().sum()),
                    ));
                    ui.end_row();
                });
            return;
        }
        if let Some(kind) = common(contours.iter().map(|c| c.kind))
            .filter(|k| matches!(k, Kind::LoadArea | Kind::LoadLine))
        {
            use mini_fem::geo::Area;
            let value = contours
                .iter()
                .map(|c| {
                    if kind == Kind::LoadArea {
                        crate::plan_trace::model::load_area_material(&self.contours, c)
                            .unsigned_area()
                            / 1e6
                    } else {
                        path_length(
                            &c.mesh_boundary(self.mesh_size)
                                .unwrap_or_else(|_| c.points.clone()),
                            c.closed(),
                        ) / 1000.
                    }
                })
                .sum::<f64>();
            ui.horizontal(|ui| {
                ui.label(if kind == Kind::LoadArea {
                    "Площадь, м²"
                } else {
                    "Длина, м"
                });
                ui.label(self.display_text.number(value));
            });
            return;
        }
        let values = contours
            .iter()
            .map(|c| self.property_quantities(c))
            .collect::<Option<Vec<_>>>();
        let Some(values) = values else {
            return;
        };
        let same_kind = common(contours.iter().map(|c| c.kind));
        let total = |f: fn(&Quantities) -> f64| values.iter().map(f).sum::<f64>();
        let sum = if values.len() > 1 {
            " (сумма)"
        } else {
            ""
        };
        egui::Grid::new("object_quantities")
            .num_columns(2)
            .spacing([12., 8.])
            .show(ui, |ui| {
                if let Some(kind) = same_kind {
                    ui.label(format!(
                        "{}{}, м",
                        if kind == Kind::Slab {
                            "Периметр"
                        } else {
                            "Длина"
                        },
                        sum
                    ))
                    .on_hover_text(if kind == Kind::Slab {
                        "Внешняя граница и границы отверстий"
                    } else {
                        "Длина открытой или замкнутой оси стены"
                    });
                    ui.label(self.display_text.number(total(|v| v.length_m)));
                    ui.end_row();
                    if kind == Kind::Support {
                        ui.label("Высота, мм");
                        let height = common(values.iter().map(|v| v.height_mm));
                        ui.label(
                            height.flatten().map_or_else(
                                || "Различные".into(),
                                |h| self.display_text.number(h),
                            ),
                        );
                        ui.end_row();
                    }
                    ui.label(format!(
                        "{}{}, м²",
                        if kind == Kind::Slab {
                            "Площадь"
                        } else {
                            "Площадь поверхности"
                        },
                        sum
                    ))
                    .on_hover_text(if kind == Kind::Slab {
                        "Площадь плиты за вычетом отверстий"
                    } else {
                        "Длина × фактическая высота; одна срединная поверхность стены"
                    });
                    ui.label(self.display_text.number(total(|v| v.area_m2)));
                    ui.end_row();
                }
                ui.label(format!("Объём{sum}, м³"));
                ui.label(self.display_text.number(total(|v| v.volume_m3)));
                ui.end_row();
            });
    }
    fn property_contour(&self, id: u64) -> Option<&Contour> {
        self.properties
            .indices
            .get(&id)
            .and_then(|&i| self.contours.get(i))
            .filter(|c| c.id == id)
            .or_else(|| self.contours.iter().find(|c| c.id == id))
    }
    pub(super) fn property_undo_locked(&self, index: usize) -> bool {
        let Some(snapshot) = self.properties.undo.get(&index) else {
            return false;
        };
        if !snapshot.underlay_transforms.is_empty()
            || !snapshot.underlay_transparency.is_empty()
            || snapshot.keep_mesh
                && (snapshot.building.underlay_offsets != self.building.underlay_offsets
                    || snapshot.building.underlay_views != self.building.underlay_views
                    || snapshot.building.underlay_floors != self.building.underlay_floors)
        {
            return self.input_locked || self.underlays_locked;
        }
        self.input_locked
            || self.contours.iter().any(|c| {
                self.is_kind_locked(c.kind)
                    && (self.building.owner(c.id) != snapshot.building.owner(c.id)
                        || self.stiffnesses.assignments.get(&c.id)
                            != snapshot.assignments.get(&c.id)
                        || self.stiffnesses.plate_thickness_mm.get(&c.id)
                            != snapshot.thicknesses.get(&c.id)
                        || self.stiffnesses.contour_materials.get(&c.id)
                            != snapshot.materials.get(&c.id)
                        || self.stiffnesses.contour_designs.get(&c.id)
                            != snapshot.designs.get(&c.id))
            })
    }
    pub(super) fn used_material_ids(&self) -> std::collections::BTreeSet<u64> {
        self.stiffnesses
            .contour_materials
            .values()
            .copied()
            .chain(
                self.properties
                    .undo
                    .values()
                    .flat_map(|s| s.materials.values().copied()),
            )
            .collect()
    }
    fn property_name(&self, item: Item) -> String {
        match item {
            Item::Contour(id) => self.property_contour(id).unwrap().display_name(),
            Item::Underlay(id) => self
                .underlays
                .iter()
                .find(|u| u.id == id)
                .unwrap()
                .name
                .clone(),
            Item::Dimension(id) => format!("Размер {id}"),
        }
    }
    fn property_floor(&self, item: Item) -> Option<u64> {
        match item {
            Item::Contour(id) => self
                .property_contour(id)
                .filter(|c| c.kind != Kind::Axis)
                .map(|_| self.building.owner(id)),
            Item::Underlay(id) => Some(
                self.building
                    .underlay_floors
                    .get(&id)
                    .copied()
                    .unwrap_or(self.building.floors[0].id),
            ),
            Item::Dimension(_) => None,
        }
    }
    pub(super) fn inspect_tree_item(&mut self, item: Item) {
        self.properties.tree_target = Some((item, self.fe_selection.pick_revision));
        self.properties.last_edit = None;
        self.properties.floor_copies = None;
        self.properties.category.clear();
        self.properties.open = true;
        self.fe_properties.open = false;
    }

    pub(super) fn sync_property_target(&mut self) {
        if !self.properties.open {
            self.properties.follow_selection();
            return;
        }
        if let Some((item, revision)) = self.properties.tree_target {
            let exists = match item {
                Item::Contour(id) => self.property_contour(id).is_some(),
                Item::Underlay(id) => self.underlays.iter().any(|u| u.id == id),
                Item::Dimension(id) => self.measurements.items.iter().any(|m| m.id == id),
            };
            if exists && revision == self.fe_selection.pick_revision {
                return;
            }
            self.properties.follow_selection();
        }
        if !self.fe_selection.items.is_empty() {
            self.open_properties_window();
        }
    }

    fn property_items(&self) -> Vec<Item> {
        if let Some((item, _)) = self.properties.tree_target {
            return vec![item];
        }
        self.contours
            .iter()
            .filter(|c| self.is_selected(c.id))
            .map(|c| Item::Contour(c.id))
            .chain(
                self.underlays
                    .iter()
                    .filter(|u| {
                        self.selected_underlay == Some(u.id)
                            || self.underlay_selection.contains(&u.id)
                    })
                    .map(|u| Item::Underlay(u.id)),
            )
            .chain(
                self.measurements
                    .items
                    .iter()
                    .filter(|m| self.measurements.selected.contains(&m.id))
                    .map(|m| Item::Dimension(m.id)),
            )
            .collect()
    }
    fn property_category(&self, item: Item) -> String {
        match item {
            Item::Contour(id) => self.property_contour(id).unwrap().kind.label().into(),
            Item::Underlay(id) => match &self.underlays.iter().find(|u| u.id == id).unwrap().data {
                crate::plan_trace::underlay::Data::Dxf(_) => "Подложки DXF",
                crate::plan_trace::underlay::Data::Pdf { .. } => "Подложки PDF",
                crate::plan_trace::underlay::Data::Image(_) => "Изображения",
            }
            .into(),
            Item::Dimension(_) => "Размеры".into(),
        }
    }
    pub(super) fn property_editable(&self, items: &[Item]) -> bool {
        !self.input_locked
            && self.mesh_job.is_none()
            && self.analysis_job.is_none()
            && self.alternative_job.is_none()
            && items.iter().all(|item| match *item {
                Item::Contour(id) => self
                    .property_contour(id)
                    .is_some_and(|c| !self.is_kind_locked(c.kind) && !self.generator_readonly(id)),
                Item::Underlay(_) => !self.underlays_locked,
                Item::Dimension(_) => false,
            })
    }
    pub(super) fn property_apply(&mut self, items: &[Item], change: Change, widget: egui::Id) {
        if items.is_empty() || !self.property_editable(items) {
            return;
        }
        if let Change::AxisExtension(value) = change {
            if !value.is_finite() || !(0. ..=1e6).contains(&value) || items.iter().any(|i|!matches!(i,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Axis))) {return;}
        }
        if matches!(
            change,
            Change::AuxiliaryColor(_) | Change::AuxiliaryWidth(_)
        ) {
            if items.iter().any(|item| {
                !matches!(item, Item::Contour(id)
                if self.property_contour(*id).is_some_and(|c| c.kind.is_annotation()))
            }) {
                return;
            }
            if let Change::AuxiliaryWidth(width) = change {
                if !width.is_finite() || !(0.1..=20.).contains(&width) {
                    return;
                }
            }
        }
        if matches!(
            change,
            Change::Floor(_)
                | Change::Anchor(..)
                | Change::BeamLevel(_)
                | Change::Offset(..)
                | Change::SpaceTopAnchor(_)
                | Change::SpaceTopOffset(_)
                | Change::WallOpeningBottom(_)
                | Change::WallOpeningHeight(_)
                | Change::SlabRigidZ(_)
                | Change::RigidOffset(..)
        ) {
            let locked = self.movement_locked_contours();
            if items
                .iter()
                .any(|item| matches!(item, Item::Contour(id) if locked.contains(id)))
            {
                self.status = "У выбранного объекта заблокировано перемещение.".into();
                return;
            }
        }
        if matches!(change, Change::MovementLock(_))
            && !items.iter().all(|item| matches!(item, Item::Contour(_)))
        {
            return;
        }
        if let Change::Floor(floor) = change {
            if items.iter().all(|item| matches!(item, Item::Underlay(_))) {
                if !self.building.floors.iter().any(|f| f.id == floor) {
                    return;
                }
                if items
                    .iter()
                    .all(|item| self.property_floor(*item) == Some(floor))
                {
                    return;
                }
                self.remember_property_edit(widget, true);
                for item in items {
                    self.building.underlay_floors.insert(item.id(), floor);
                }
                self.invalidate_scene_buffers();
                return;
            }
        }
        if let Change::UnderlayView(view) = change {
            if !items.iter().all(|i| matches!(i, Item::Underlay(_)))
                || view.is_some_and(|id| !self.editing_views.data.items.iter().any(|v| v.id == id))
            {
                return;
            }
            if items
                .iter()
                .all(|i| self.building.underlay_views.get(&i.id()).copied() == view)
            {
                return;
            }
            self.remember_property_edit(widget, true);
            for item in items {
                if let Some(view) = view {
                    self.building.underlay_views.insert(item.id(), view);
                } else {
                    self.building.underlay_views.remove(&item.id());
                }
                self.building.underlay_offsets.insert(item.id(), 0.);
            }
            self.invalidate_scene_buffers();
            return;
        }
        if let Change::UnderlayOffset(value) = change {
            if !value.is_finite()
                || value.abs() > 1e8
                || !items.iter().all(|item| matches!(item, Item::Underlay(_)))
            {
                return;
            }
            if items.iter().all(|item| {
                self.building
                    .underlay_offsets
                    .get(&item.id())
                    .copied()
                    .unwrap_or(0.)
                    == value
            }) {
                return;
            }
            self.remember_property_edit(widget, true);
            for item in items {
                self.building.underlay_offsets.insert(item.id(), value);
            }
            self.invalidate_scene_buffers();
            return;
        }
        if let Change::UnderlayTransform(property, value) = change {
            self.apply_underlay_property(items, property, value, widget);
            return;
        }
        if let Change::UnderlayTransparency(value) = change {
            if !value.is_finite() || !(0. ..=1.).contains(&value) {
                return;
            }
            let mut changes = Vec::new();
            for item in items {
                let Item::Underlay(id) = *item else {
                    return;
                };
                let Some(index) = self.underlays.iter().position(|u| u.id == id && u.data.is_sheet()) else {
                    return;
                };
                if self.underlays[index].transparency != value {
                    changes.push((index, id, self.underlays[index].transparency));
                }
            }
            if changes.is_empty() {
                return;
            }
            let history = self.remember_property_edit(widget, true);
            let snapshot = self.properties.undo.get_mut(&history).unwrap();
            for (index, id, before) in changes {
                snapshot.underlay_transparency.entry(id).or_insert(before);
                self.underlays[index].transparency = value;
            }
            self.invalidate_scene_buffers();
            return;
        }
        if let Change::WallOpeningBottom(value) | Change::WallOpeningHeight(value) = change {
            if !value.is_finite()
                || value.abs() > 1e6
                || matches!(change, Change::WallOpeningHeight(_)) && value <= 0.
            {
                self.status = "Высота отверстия должна быть положительной; смещение и высота должны быть конечными.".into();
                return;
            }
            let mut after = self.contours.clone();
            for item in items {
                let Item::Contour(id) = *item else {
                    return;
                };
                let Some(opening) = after
                    .iter_mut()
                    .find(|c| c.id == id && c.kind == Kind::WallOpening)
                else {
                    return;
                };
                if matches!(change, Change::WallOpeningBottom(_)) {
                    opening.placement.wall_opening_bottom_mm = value;
                } else {
                    opening.placement.wall_opening_height_mm = value;
                }
            }
            for item in items {
                let Item::Contour(id) = *item else {
                    return;
                };
                if let Err(error) = self
                    .validate_wall_opening_ui(after.iter().find(|c| c.id == id).unwrap(), &after)
                {
                    self.status = error;
                    return;
                }
            }
            if after != self.contours {
                self.remember_property_edit(widget, false);
                self.contours = after;
                self.clear_mesh();
                self.slab_cache = None;
                self.spatial.cache_reset();
                self.invalidate_scene_buffers();
                self.status.clear();
            }
            return;
        }
        if matches!(&change, Change::Name(name) if name.len() > 1024) {
            return;
        }
        if let Change::SpaceType(ref value) = change {
            if value.len()>1024 || items.iter().any(|item| !matches!(item,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Space))) { return; }
        }
        if let Change::SpaceTypeId(value) = change {
            if value.is_some_and(|id|!self.spaces.data.types.contains_key(&id)) || items.iter().any(|item|!matches!(item,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Space))) {return;}
        }
        if let Change::MeshSize(v) = change {
            if !v.is_finite() || v != 0. && !(100. ..=1e6).contains(&v) {
                return;
            }
        }
        if let Change::RegionSize(size) = change {
            if !(100. ..=1e6).contains(&size) {
                return;
            }
            let mut changed = false;
            for item in items {
                let Item::Contour(id) = *item else {
                    return;
                };
                let Some(region) = self
                    .property_contour(id)
                    .filter(|c| c.kind == Kind::MeshRegion)
                    .and_then(|c| c.refinement.as_ref())
                else {
                    return;
                };
                changed |= region.size != size;
            }
            if !changed {
                return;
            }
        }
        if let Change::ColumnSubdivide(enabled) = change {
            if items.iter().any(|item| !matches!(item, Item::Contour(id)
                if self.property_contour(*id).is_some_and(|c| c.kind == Kind::Column)))
                || !items.iter().any(|item| matches!(item, Item::Contour(id)
                    if self.property_contour(*id).is_some_and(|c| c.placement.column_subdivide != enabled)))
            {
                return;
            }
        }
        if let Change::BeamRelease(end, bit, _) = change {
            if end >= 2
                || bit > 32
                || bit.count_ones() != 1
                || items.iter().any(|item| {
                    !matches!(item, Item::Contour(id) if self.property_contour(*id)
                        .is_some_and(|c| matches!(c.kind, Kind::Beam | Kind::Column)))
                })
            {
                return;
            }
        }
        if matches!(
            change,
            Change::ColumnAngle(_) | Change::ColumnCoordinate(..)
        ) {
            match change {
                Change::ColumnAngle(angle) if !angle.is_finite() => {
                    self.status = "Введите числовой угол поворота в градусах.".into();
                    return;
                }
                Change::ColumnCoordinate(axis, value)
                    if axis >= 2 || !value.is_finite() || value.abs() > 1e12 =>
                {
                    self.status = "Введите корректную координату вставки в миллиметрах.".into();
                    return;
                }
                _ => {}
            }
            let columns = items
                .iter()
                .map(|item| match *item {
                    Item::Contour(id) => {
                        self.property_contour(id).filter(|c| c.kind == Kind::Column)
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>();
            let Some(columns) = columns else { return };
            if columns.iter().all(|c| match change {
                Change::ColumnAngle(angle) => c.column_angle == angle,
                Change::ColumnCoordinate(axis, value) => {
                    c.points.first().is_none_or(|point| point[axis] == value)
                }
                _ => unreachable!(),
            }) {
                return;
            }
            let groups = columns
                .iter()
                .filter_map(|c| c.placement.floor_group)
                .collect::<BTreeSet<_>>();
            let locked = self.movement_locked_contours();
            if columns.iter().any(|c| locked.contains(&c.id))
                || (!groups.is_empty()
                    && self.contours.iter().any(|c| {
                        c.placement.floor_group.is_some_and(|g| groups.contains(&g))
                            && locked.contains(&c.id)
                    }))
            {
                self.status =
                    "У колонны или её связанного экземпляра заблокировано перемещение.".into();
                return;
            }
        }
        if let Change::WallRigidZones(enabled) = change {
            if items.iter().any(|item|!matches!(item,Item::Contour(id)
                if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Support)))
                || !items.iter().any(|item|matches!(item,Item::Contour(id)
                    if self.property_contour(*id).is_some_and(|c|c.placement.wall_rigid_zones!=enabled))) {return;}
        }
        if let Change::ReceivesWind(enabled) = change {
            if items.iter().any(|item|!matches!(item,Item::Contour(id)
                if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Slab)))
                || !items.iter().any(|item|matches!(item,Item::Contour(id)
                    if self.property_contour(*id).is_some_and(|c|c.placement.receives_wind!=enabled))) {return;}
        }
        if let Change::Offset(slot, v) = change {
            if !v.is_finite()
                || v.abs() > 1e6
                || !items.iter().any(|item| {
                    matches!(item, Item::Contour(id) if self.property_contour(*id)
                        .is_some_and(|c| level_ref_read(c, slot).offset_mm != v))
                })
            {
                return;
            }
        }
        if matches!(
            change,
            Change::SpaceTopAnchor(_)
                | Change::SpaceTopOffset(_)
                | Change::Offset(0, _)
                | Change::Anchor(0, _)
        ) {
            for id in items.iter().filter_map(|item| match item {
                Item::Contour(id) => Some(*id),
                _ => None,
            }) {
                let Some(c) = self.property_contour(id).filter(|c| c.kind == Kind::Space) else {
                    continue;
                };
                let extent = self.space_floor_extent(id);
                let (top, bottom) = match change {
                    Change::SpaceTopAnchor(anchor) => (
                        space_top_with_anchor(c, extent, anchor),
                        c.placement.slab.z(extent),
                    ),
                    Change::SpaceTopOffset(offset_mm) => (
                        c.placement
                            .space_top
                            .map(|level| LevelRef { offset_mm, ..level }),
                        c.placement.slab.z(extent),
                    ),
                    Change::Offset(0, offset) => (
                        c.placement.space_top,
                        LevelRef {
                            offset_mm: offset,
                            ..c.placement.slab
                        }
                        .z(extent),
                    ),
                    Change::Anchor(0, anchor) => (
                        c.placement.space_top,
                        LevelRef {
                            anchor,
                            ..c.placement.slab
                        }
                        .z(extent),
                    ),
                    _ => unreachable!(),
                };
                if top.is_some_and(|top| {
                    !top.offset_mm.is_finite()
                        || top.offset_mm.abs() > 1e6
                        || top.z(extent) <= bottom + 1e-5
                }) {
                    self.status = "Отметка верха пространства должна быть выше низа.".into();
                    return;
                }
            }
        }
        if let Change::BeamLevel(anchor) = change {
            if !self.building.enabled
                || items.iter().any(|item| {
                    let Item::Contour(id) = *item else {
                        return true;
                    };
                    self.property_contour(id).is_none_or(|c| {
                        c.kind != Kind::Beam
                            || (anchor.is_none() && (c.closed() || !c.curves.is_empty()))
                            || (anchor.is_some()
                                && c.is_free_beam()
                                && c.points
                                    .windows(2)
                                    .any(|p| (p[0][0] - p[1][0]).hypot(p[0][1] - p[1][1]) < 1e-6))
                    })
                })
            {
                self.status = "Свободная балка должна быть открытой ломаной. Для привязки к этажу соседние вершины должны различаться в плане.".into();
                return;
            }
        }
        if let Change::Floor(floor) = change {
            if items.iter().any(|item|matches!(item,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Axis))) { return; }
            if !self.building.floors.iter().any(|f| f.id == floor) {
                return;
            }
        }
        if matches!(
            change,
            Change::PhysicalAnchor(_) | Change::PhysicalOffset(_)
        ) {
            if matches!(change, Change::PhysicalOffset(mm) if !mm.is_finite() || mm.abs() > 1e6) {
                self.status = "Смещение физики должно быть в пределах ±1000000 мм".into();
                return;
            }
            if !items.iter().all(|item| matches!(item, Item::Contour(id)
                if self.property_contour(*id).is_some_and(|c| matches!(c.kind, Kind::Slab | Kind::Support)))) {
                return;
            }
        }
        if let Change::Thickness(h) = change {
            if !h.is_finite() || h<=0. || items.iter().any(|item| !matches!(item,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|matches!(c.kind,Kind::Slab|Kind::Support)))) {
                self.status="Толщина плиты или стены должна быть положительной".into();
                return;
            }
        }
        if let Change::Stiffness(id) = change {
            let Some(entry) = self.stiffnesses.entries.get(&id) else {
                return;
            };
            if entry.family.is_plate() {
                return;
            }
            if items.iter().any(|item| match item {
                Item::Contour(id) => {
                    self.property_contour(*id)
                        .and_then(|c| family(c.kind))
                        .map(Family::section_family)
                        != Some(entry.family.section_family())
                }
                _ => true,
            }) {
                return;
            }
        }
        if let Change::Material(id) = change {
            if !self.stiffnesses.elastic.contains_key(&id) || items.iter().any(|item| {
                !matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| family(c.kind).is_some()))
            }) { return; }
        }
        if let Change::Design(id) = change {
            if !self.stiffnesses.designs.get(&id).is_some_and(|d| {
                items.iter().all(|item| {
                    matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| {
                        if d.bar { matches!(c.kind, Kind::Column | Kind::Beam) }
                        else { matches!(c.kind, Kind::Slab | Kind::Support) }
                    }))
                })
            }) {
                return;
            }
        }
        if matches!(&change, Change::SlabRigidZ(v) if !v.is_finite() || v.abs() > 1e6) {
            return;
        }
        if let Change::LoadCase(case) = &change {
            if !self.load_cases.iter().any(|c| c.id == *case)
                || items.iter().any(|item| !matches!(item, Item::Contour(id)
                    if self.property_contour(*id).is_some_and(|c| c.load.is_some() && c.parent.is_none())))
                || items.iter().any(|item| matches!(item, Item::Contour(id)
                    if self.contours.iter().any(|c| c.parent == Some(*id) && self.is_kind_locked(c.kind))))
            {
                return;
            }
        }
        if let Change::LoadMagnitude(value) = &change {
            if !value.value.is_finite()
                || !value
                    .in_units(
                        crate::plan_trace::loads::ForceUnits::KiloNewton,
                        self.gravity,
                    )
                    .is_finite()
            {
                return;
            }
        }
        if let Change::LoadMeshConstraint(enabled) = change {
            let mut changed = false;
            for item in items {
                let Item::Contour(id) = *item else {
                    return;
                };
                let Some(load) = self
                    .property_contour(id)
                    .filter(|c| c.kind.is_load() && c.kind != Kind::LoadHole)
                    .and_then(|c| c.load.as_ref())
                else {
                    return;
                };
                changed |= load.mesh_constraint != enabled;
            }
            if !changed {
                return;
            }
        }
        if matches!(
            change,
            Change::MovementLock(_)
                | Change::ReceivesWind(_)
                | Change::PhysicalAnchor(_)
                | Change::PhysicalOffset(_)
                | Change::SpaceType(_)
                | Change::SpaceTypeId(_)
        ) {
            self.push_property_snapshot(self.property_snapshot(true));
        } else if matches!(
            change,
            Change::Anchor(_, _)
                | Change::BeamLevel(_)
                | Change::SpaceTopAnchor(_)
                | Change::LoadMeshConstraint(_)
                | Change::ColumnSubdivide(_)
                | Change::ColumnAngle(_)
                | Change::ColumnCoordinate(..)
                | Change::BeamRelease(..)
                | Change::WallRigidZones(_)
        ) {
            self.push_contour_property_undo();
        } else {
            self.remember_property_edit(
                widget,
                matches!(
                    change,
                    Change::Design(_)
                        | Change::LoadColor(_)
                        | Change::AuxiliaryColor(_)
                        | Change::AuxiliaryWidth(_)
                        | Change::AxisExtension(_)
                ),
            );
        }
        self.write_property_values(items, &change);
        self.refresh_property_values(&change);
    }

    // The controlled editor validates the entire batch against one immutable view.
    // Reuse the property setters (including propagation to holes) and save one undo step.
    pub(super) fn commit_load_edits(
        &mut self,
        edits: Vec<(Vec<Item>, Change)>,
        batch: rconcrete_egui_data_editor::controlled::Batch,
    ) {
        let Some((_, strongest)) = edits.iter().max_by_key(|(_, change)| match change {
            Change::Floor(_) => 3,
            Change::LoadMeshConstraint(_) => 2,
            Change::Name(_) | Change::LoadColor(_) => 0,
            _ => 1,
        }) else {
            return;
        };
        let mut snapshot =
            self.property_snapshot(matches!(strongest, Change::Name(_) | Change::LoadColor(_)));
        snapshot.load_edit = Some(batch);
        self.push_property_snapshot(snapshot);
        for (items, change) in &edits {
            self.write_property_values(items, change);
        }
        self.refresh_property_values(strongest);
    }

    pub(super) fn last_load_edit(&self) -> Option<rconcrete_egui_data_editor::controlled::Batch> {
        self.properties
            .undo
            .get(&self.history.len().checked_sub(1)?)?
            .load_edit
            .clone()
    }

    fn write_property_values(&mut self, items: &[Item], change: &Change) {
        let mut ids = items
            .iter()
            .filter_map(|item| match item {
                Item::Contour(id) => Some(*id),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        if matches!(change, Change::Floor(_) | Change::LoadCase(_)) {
            loop {
                let old = ids.len();
                for c in &self.contours {
                    if c.parent.is_some_and(|id| ids.contains(&id)) {
                        ids.insert(c.id);
                    }
                }
                if ids.len() == old {
                    break;
                }
            }
        }
        for c in self.contours.iter_mut().filter(|c| ids.contains(&c.id)) {
            match change {
                Change::SpaceType(value) => c.placement.space_type = value.clone(),
                Change::SpaceTypeId(value) => {
                    c.placement.space_type_id = *value;
                    c.placement.space_type.clear();
                }
                Change::ReceivesWind(enabled) => c.placement.receives_wind = *enabled,
                Change::PhysicalAnchor(anchor) => c.placement.physical_anchor = *anchor,
                Change::PhysicalOffset(mm) => c.placement.physical_offset_mm = *mm,
                Change::WallRigidZones(enabled) => {
                    if c.kind == Kind::Support {
                        c.placement.wall_rigid_zones = *enabled;
                    }
                }
                Change::AuxiliaryColor(color) => {
                    c.auxiliary_style.get_or_insert_with(Default::default).color = *color
                }
                Change::AuxiliaryWidth(width) => {
                    let color = if c.kind == Kind::Axis {
                        self.drawing_visibility.axes_color
                    } else {
                        model::LineStyle::default().color
                    };
                    c.auxiliary_style
                        .get_or_insert_with(|| model::LineStyle {
                            color,
                            ..Default::default()
                        })
                        .width = *width
                }
                Change::AxisExtension(value) => c.placement.axis_extension_mm = *value,
                Change::RestraintDof(bit, enabled) => {
                    if c.kind.is_restraint() {
                        if *enabled {
                            c.restraint_mask |= bit;
                        } else {
                            c.restraint_mask &= !bit;
                        }
                    }
                }
                Change::Name(name) => {
                    c.name = name.clone();
                    if let Some(load) = &mut c.load {
                        load.name = name.clone();
                    }
                }
                Change::Floor(floor) => {
                    self.building.contour_floors.insert(c.id, *floor);
                }
                Change::SlabRigidZ(value) if c.kind == Kind::Slab => {
                    c.placement.slab_rigid_z_mm = *value
                }
                Change::IgnoreOpening(value) if c.kind == Kind::Hole => {
                    c.placement.ignore_opening = *value
                }
                Change::SlabRigidZ(_) | Change::IgnoreOpening(_) => {}
                Change::LoadColor(color) => {
                    if c.kind.is_load() && c.kind != Kind::LoadHole {
                        c.placement.load_color = *color;
                    }
                }
                Change::LoadDirection(direction) => {
                    if let Some(load) = &mut c.load {
                        load.direction = *direction;
                    }
                }
                Change::LoadCase(case) => {
                    if let Some(load) = &mut c.load {
                        load.case_id = *case;
                    }
                }
                Change::LoadMagnitude(value) => {
                    if let Some(load) = &mut c.load {
                        load.magnitude = *value;
                    }
                }
                Change::LoadAdditive(value) => {
                    if c.kind == Kind::LoadArea {
                        if let Some(load) = &mut c.load {
                            load.additive = *value;
                        }
                    }
                }
                Change::LoadMeshConstraint(enabled) => {
                    if let Some(load) = &mut c.load {
                        load.mesh_constraint = *enabled;
                    }
                }
                Change::MeshSize(value) => c.mesh_size_mm = *value,
                Change::RegionSize(value) => {
                    if let Some(region) = &mut c.refinement {
                        region.size = *value;
                    }
                }
                Change::ColumnSubdivide(enabled) => c.placement.column_subdivide = *enabled,
                Change::ColumnAngle(angle) => c.column_angle = *angle,
                Change::ColumnCoordinate(axis, value) => {
                    if let Some(point) = c.points.first_mut() {
                        point[*axis] = *value;
                    }
                }
                Change::BeamRelease(end, bit, released) => {
                    let mask = &mut c.placement.beam_releases[*end];
                    if *released {
                        *mask |= *bit;
                    } else {
                        *mask &= !*bit;
                    }
                }
                Change::WallOpeningBottom(_) | Change::WallOpeningHeight(_) => {
                    unreachable!("handled before mutation")
                }
                Change::CutOtherSlabs(v) => {
                    if c.kind == Kind::Slab {
                        c.placement.cut_other_slabs = *v;
                    }
                }
                Change::MovementLock(locked) => c.placement.movement_locked = *locked,
                Change::RigidOffset(axis, value) => c.placement.rigid_yz_mm[*axis] = *value,
                Change::EffectiveLength(value) => {
                    if matches!(c.kind, Kind::Support | Kind::Column) {
                        c.calculate_effective_length = *value;
                    }
                }
                Change::Thickness(h) => {
                    self.stiffnesses.plate_thickness_mm.insert(c.id, *h);
                }
                Change::Stiffness(id) => {
                    if matches!(c.kind, Kind::Column | Kind::Beam) {
                        if let Some(design) = self.stiffnesses.design_id(c.id) {
                            self.stiffnesses
                                .contour_designs
                                .entry(c.id)
                                .or_insert(design);
                        }
                    }
                    self.stiffnesses.assignments.insert(c.id, *id);
                }
                Change::Material(id) => {
                    self.stiffnesses.contour_materials.insert(c.id, *id);
                }
                Change::Design(id) => {
                    self.stiffnesses.contour_designs.insert(c.id, *id);
                }
                Change::Anchor(slot, value) => level_ref(c, *slot).anchor = *value,
                Change::SpaceTopAnchor(anchor) => {
                    let extent = if self.building.enabled {
                        self.building.extent(self.building.owner(c.id))
                    } else {
                        [0., self.building.floors[0].height_mm]
                    };
                    c.placement.space_top = space_top_with_anchor(c, extent, *anchor);
                }
                Change::SpaceTopOffset(offset) => {
                    if let Some(top) = &mut c.placement.space_top {
                        top.offset_mm = *offset;
                    }
                }
                Change::BeamLevel(anchor) => {
                    let extent = self.building.extent(self.building.owner(c.id));
                    if let Some(anchor) = anchor {
                        if let Some(z) = c.placement.beam_z_mm.take() {
                            let origin = LevelRef {
                                anchor: *anchor,
                                offset_mm: 0.,
                            }
                            .z(extent);
                            c.placement.slab.offset_mm = z[0] - origin;
                        }
                        c.placement.slab.anchor = *anchor;
                    } else if !c.is_free_beam() {
                        c.placement.beam_z_mm =
                            Some(vec![c.placement.slab.z(extent); c.points.len()]);
                    }
                }
                Change::Offset(slot, value) => level_ref(c, *slot).offset_mm = *value,
                Change::UnderlayTransform(_, _)
                | Change::UnderlayTransparency(_)
                | Change::UnderlayOffset(_) => {}
                Change::UnderlayView(_) => {}
            }
        }
        for item in items {
            if let Item::Underlay(id) = *item {
                match change {
                    Change::Name(name) => {
                        if let Some(u) = self.underlays.iter_mut().find(|u| u.id == id) {
                            u.name = name.clone();
                        }
                    }
                    Change::Floor(floor) => {
                        self.building.underlay_floors.insert(id, *floor);
                    }
                    _ => {}
                }
            }
        }
    }

    fn refresh_property_values(&mut self, change: &Change) {
        if matches!(
            change,
            Change::PhysicalAnchor(_) | Change::PhysicalOffset(_)
        ) {
            self.spatial.cache_reset();
        } else if matches!(change, Change::RestraintDof(..)) {
            self.poll_analysis();
            self.alternative_cache = Default::default();
            self.spatial.cache_reset();
        } else if matches!(
            change,
            Change::LoadMagnitude(_)
                | Change::LoadAdditive(_)
                | Change::LoadCase(_)
                | Change::LoadDirection(_)
        ) {
            self.analysis = None;
            self.analysis_input = None;
            self.combination_cache = None;
            self.source_view = None;
            self.load_scale_key = None;
            self.spatial.cache_reset();
        } else if matches!(change, Change::LoadMeshConstraint(_)) {
            self.clear_mesh();
        } else if !matches!(
            change,
            Change::Name(_)
                | Change::LoadColor(_)
                | Change::AuxiliaryColor(_)
                | Change::AuxiliaryWidth(_)
                | Change::AxisExtension(_)
                | Change::EffectiveLength(_)
                | Change::Design(_)
                | Change::MovementLock(_)
                | Change::ReceivesWind(_)
                | Change::SpaceType(_)
                | Change::SpaceTypeId(_)
        ) {
            if matches!(
                change,
                Change::Floor(_) | Change::ColumnAngle(_) | Change::ColumnCoordinate(..)
            ) {
                self.sync_building_objects();
            }
            self.sync_stiffness_sources();
            self.clear_mesh();
            self.rebuild_index();
        }
        self.slab_cache = None;
        self.invalidate_scene_buffers();
    }
    pub(super) fn property_undo(&mut self, index: usize) -> bool {
        let Some(snapshot) = self.properties.undo.remove(&index) else {
            return false;
        };
        self.properties.last_edit = None;
        self.spaces.data = snapshot.spaces;
        if let Some(undo) = snapshot.fem_import {
            self.undo_fem_import(undo);
        }
        if let Some(wind) = snapshot.wind {
            self.restore_wind(wind);
        }
        if let Some(transfer) = snapshot.transfer {
            self.load_cases = transfer.cases;
            self.combinations = transfer.combinations;
            self.active_load = transfer.active_load;
            self.active_combination = transfer.active_combination;
            self.poll_analysis();
        }
        if !snapshot.underlay_transparency.is_empty() {
            for u in &mut self.underlays {
                if let Some(&value) = snapshot.underlay_transparency.get(&u.id) {
                    u.transparency = value;
                }
            }
            self.invalidate_scene_buffers();
            return false;
        }
        if !snapshot.underlay_transforms.is_empty() {
            for underlay in &mut self.underlays {
                if let Some(&transform) = snapshot.underlay_transforms.get(&underlay.id) {
                    underlay.set_transform(transform);
                }
            }
            self.sync_underlays();
            return false;
        }
        if snapshot.contour_removal {
            self.building.contour_floors = snapshot.building.contour_floors;
        } else {
            self.building = snapshot.building;
        }
        self.building
            .underlay_views
            .retain(|_, view| self.editing_views.data.items.iter().any(|v| v.id == *view));
        if let Some((data, library)) = snapshot.generator {
            let open = self.generator.open;
            // Ownership must be reconciled against the contours being restored, not the
            // current scene where a disabled branch has already removed its objects.
            let restored_contours = self
                .history
                .get(index)
                .map_or(self.contours.as_slice(), Vec::as_slice);
            self.generator = generator::State::restore_collection(
                Some(data),
                generator::Data::default(),
                restored_contours,
            );
            self.generator.open = open;
            self.stiffnesses = library;
        }
        self.stiffnesses.restore_sections(snapshot.removed_sections);
        self.stiffnesses.assignments = snapshot.assignments;
        self.stiffnesses.plate_thickness_mm = snapshot.thicknesses;
        self.stiffnesses.contour_materials = snapshot.materials;
        self.stiffnesses.contour_designs = snapshot.designs;
        if !snapshot.contour_removal {
            for u in &mut self.underlays {
                if let Some(name) = snapshot.underlay_names.get(&u.id) {
                    u.name = name.clone();
                }
            }
        }
        !snapshot.keep_mesh
    }
    pub(super) fn object_properties_window(&mut self, ctx: &egui::Context) {
        use super::inspector_dock::Inspector;
        self.sync_property_target();
        if !self.properties.open {
            self.properties.floor_copies = None;
            return;
        }
        if !self.inspector_dock.docked(Inspector::Properties) {
            let mut open = true;
            let window = egui::Window::new(format!(
                "Свойства · {} объектов",
                self.property_items().len()
            ))
            .id(egui::Id::unique("object_properties_window"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .movable(false)
            .default_width(420.)
            .resizable(true)
            .vscroll(true);
            let response = self
                .inspector_dock
                .position_window(Inspector::Properties, window)
                .show(ctx, |ui| self.object_properties_controls(ui));
            if let Some(response) = response {
                self.inspector_dock
                    .window_header(Inspector::Properties, &response.response);
            }
            self.properties.open = open;
        }
        if self.properties.open {
            self.property_floor_copies_window(ctx);
        } else {
            self.properties.floor_copies = None;
            self.properties.follow_selection();
        }
    }

    pub(super) fn object_properties_controls(&mut self, ui: &mut egui::Ui) {
        self.properties.indices = self
            .contours
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id, i))
            .collect();
        let items = self.property_items();
        if let Some((item, _)) = self.properties.tree_target {
            let label = match item {
                Item::Contour(id) => format!("{} · № {id}", self.property_category(item)),
                Item::Underlay(id) => format!("Подложка · № {id}"),
                Item::Dimension(id) => format!("Размер · № {id}"),
            };
            ui.horizontal(|ui| {
                ui.strong(label);
                if ui.small_button("К выделению").clicked() {
                    self.properties.follow_selection();
                }
            });
            if self.properties.tree_target.is_none() {
                return;
            }
        }
        let mut groups = BTreeMap::<String, Vec<Item>>::new();
        for &item in &items {
            groups
                .entry(self.property_category(item))
                .or_default()
                .push(item);
        }
        if !self.properties.category.is_empty() && !groups.contains_key(&self.properties.category) {
            self.properties.category.clear();
        }
        if items.is_empty() {
            ui.label("Выберите объект или выделите несколько рамкой.");
            return;
        }
        if groups.len() > 1 {
            egui::ComboBox::from_id_salt("property_category")
                .selected_text(if self.properties.category.is_empty() {
                    "Все"
                } else {
                    &self.properties.category
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.properties.category, String::new(), "Все");
                    for (name, items) in &groups {
                        ui.selectable_value(
                            &mut self.properties.category,
                            name.clone(),
                            format!("{name} ({})", items.len()),
                        );
                    }
                });
        }
        if !self.properties.category.is_empty() {
            let selected = groups[&self.properties.category].clone();
            self.property_rows(ui, &selected, true, true);
        } else if groups.len() == 1 {
            self.property_rows(ui, &items, true, true);
        } else {
            self.property_rows(ui, &items, true, false);
            for (name, selected) in groups {
                ui.collapsing(format!("{name} ({})", selected.len()), |ui| {
                    self.property_rows(ui, &selected, false, true)
                });
            }
        }
    }

    fn begin_floor_copies(&mut self, items: &[Item]) {
        if items.iter().any(|item| matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| c.kind == Kind::Axis))) { return; }
        if !self.building.enabled || !self.property_editable(items) {
            return;
        }
        let ids = items
            .iter()
            .filter_map(|item| match item {
                Item::Contour(id) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>();
        if ids.is_empty() || ids.len() != items.len() {
            return;
        }
        self.properties.floor_copies = Some(FloorCopies {
            floors: self.linked_instance_floors(&ids),
            anchor: Some(self.building.owner(ids[0])),
            ids,
            error: None,
        });
    }

    fn property_floor_copies_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.properties.floor_copies else {
            return;
        };
        let floors = &self.building.floors;
        let mut apply = false;
        let mut cancel = false;
        let response =
            egui::Modal::new(egui::Id::unique("property_floor_copies")).show(ctx, |ui| {
                ui.heading("Тиражирование по этажам");
                ui.label("На отмеченных этажах создаются независимые копии.");
                ui.label("Shift + щелчок — переключить диапазон этажей.");
                ui.set_min_width(280.);
                egui::ScrollArea::vertical()
                    .max_height(320.)
                    .show(ui, |ui| {
                        egui::Grid::new("property_floor_copies_table")
                            .striped(true)
                            .show(ui, |ui| {
                                let count = floors
                                    .iter()
                                    .filter(|floor| draft.floors.contains(&floor.id))
                                    .count();
                                let mut all = !floors.is_empty() && count == floors.len();
                                let mixed = count > 0 && !all;
                                if ui
                                    .add_enabled(
                                        floors.len() > 1,
                                        egui::Checkbox::new(&mut all, "").indeterminate(mixed),
                                    )
                                    .on_hover_text("Отметить все этажи или оставить один")
                                    .changed()
                                {
                                    draft.set_all_checked(floors, all);
                                }
                                ui.strong("Этаж");
                                ui.strong("Z, мм");
                                ui.end_row();
                                for (row, floor) in floors.iter().enumerate() {
                                    let was_checked = draft.floors.contains(&floor.id);
                                    let mut selected = was_checked;
                                    let last = was_checked && draft.floors.len() == 1;
                                    ui.push_id(floor.id, |ui| {
                                        ui.add_enabled(
                                            !last,
                                            egui::Checkbox::new(&mut selected, ""),
                                        )
                                        .on_disabled_hover_text("Должен остаться хотя бы один этаж")
                                    });
                                    if ui
                                        .add_enabled(
                                            !last,
                                            egui::Label::new(&floor.name)
                                                .sense(egui::Sense::click()),
                                        )
                                        .clicked()
                                    {
                                        selected = !selected;
                                    }
                                    if selected != was_checked {
                                        draft.set_checked(
                                            floors,
                                            row,
                                            selected,
                                            ui.input(|i| i.modifiers.shift),
                                        );
                                    }
                                    ui.label(format!("{:.0}", floor.elevation_mm));
                                    ui.end_row();
                                }
                            });
                    });
                if let Some(error) = &draft.error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled(
                            floors.iter().any(|floor| draft.floors.contains(&floor.id)),
                            egui::Button::new("Применить"),
                        )
                        .clicked();
                    cancel = ui.button("Отмена").clicked();
                });
            });
        if apply {
            let mut draft = self.properties.floor_copies.take().unwrap();
            match self.replicate_contours_to_floors(&draft.ids, &draft.floors) {
                Ok(count) => {
                    self.status = if count == 0 {
                        "Список этажей связанных элементов обновлён.".into()
                    } else {
                        format!("Создано копий элементов: {count}. Ctrl+Z — отменить")
                    };
                }
                Err(error) => {
                    self.status = error.clone();
                    draft.error = Some(error);
                    self.properties.floor_copies = Some(draft);
                }
            }
        } else if cancel || response.should_close() {
            self.properties.floor_copies = None;
        }
    }
    fn underlay_property_rows(
        &self,
        ui: &mut egui::Ui,
        items: &[Item],
        patches: &mut Vec<(Change, egui::Id)>,
    ) {
        let transforms = items
            .iter()
            .filter_map(|item| match *item {
                Item::Underlay(id) => self
                    .underlays
                    .iter()
                    .find(|underlay| underlay.id == id)
                    .map(|underlay| underlay.transform()),
                _ => None,
            })
            .collect::<Vec<_>>();
        if transforms.is_empty() || transforms.len() != items.len() {
            return;
        }
        ui.label("Размещение");
        let shared_view = common(
            items
                .iter()
                .map(|i| self.building.underlay_views.get(&i.id()).copied()),
        );
        let mut view = shared_view.flatten();
        let text = shared_view.map_or_else(
            || "Различные".to_owned(),
            |id| {
                id.and_then(|id| self.editing_views.data.items.iter().find(|v| v.id == id))
                    .map_or_else(|| "На этаже".into(), |v| format!("Вид: {}", v.plane.name))
            },
        );
        let response = egui::ComboBox::from_id_salt("underlay_view_placement")
            .selected_text(text)
            .show_ui(ui, |ui| {
                let mut changed = ui.selectable_value(&mut view, None, "На этаже").changed();
                for v in &self.editing_views.data.items {
                    changed |= ui
                        .selectable_value(&mut view, Some(v.id), &v.plane.name)
                        .changed();
                }
                changed
            });
        if response.inner == Some(true) {
            patches.push((Change::UnderlayView(view), response.response.id));
        }
        ui.end_row();
        let on_view = shared_view.is_some_and(|v| v.is_some());
        ui.label(if on_view {
            "Смещение в глубину, мм"
        } else {
            "Смещение по Z, мм"
        });
        let shared = common(items.iter().map(|item| {
            self.building
                .underlay_offsets
                .get(&item.id())
                .copied()
                .unwrap_or(0.)
        }));
        let mut value = shared.unwrap_or(0.);
        let response = ui.add(
            mini_fem::numeric::drag(&mut value)
                .range(-1e8..=1e8)
                .speed(1.)
                .update_while_editing(false)
                .custom_formatter(move |v, decimals| {
                    shared.map_or_else(
                        || "Различные".into(),
                        |_| egui::emath::format_with_decimals_in_range(v, decimals),
                    )
                }),
        );
        if response.changed() {
            patches.push((Change::UnderlayOffset(value), response.id));
        }
        ui.end_row();
        for (property, label, speed, default) in [
            (
                UnderlayProperty::Insertion(0),
                if on_view {
                    "Точка вставки U, мм"
                } else {
                    "Точка вставки X, мм"
                },
                1.,
                0.,
            ),
            (
                UnderlayProperty::Insertion(1),
                if on_view {
                    "Точка вставки V, мм"
                } else {
                    "Точка вставки Y, мм"
                },
                1.,
                0.,
            ),
            (UnderlayProperty::Scale(0), "Масштаб по X", 0.01, 1.),
            (UnderlayProperty::Scale(1), "Масштаб по Y", 0.01, 1.),
            (UnderlayProperty::Rotation, "Угол поворота, °", 0.5, 0.),
        ] {
            ui.label(label);
            let shared = common(transforms.iter().copied().map(|t| property.read(t)));
            let mut value = shared.unwrap_or(default);
            let mut control = mini_fem::numeric::drag(&mut value)
                .speed(speed)
                .update_while_editing(false)
                .custom_formatter(move |number, decimals| {
                    shared.map_or_else(
                        || "Различные".into(),
                        |_| egui::emath::format_with_decimals_in_range(number, decimals),
                    )
                });
            if matches!(property, UnderlayProperty::Scale(_)) {
                control = control.range(1e-9..=1e9);
            }
            let response = ui.add(control);
            if response.changed() {
                patches.push((Change::UnderlayTransform(property, value), response.id));
            }
            ui.end_row();
        }
        if items.iter().all(|item| matches!(item, Item::Underlay(id)
            if self.underlays.iter().any(|u| u.id == *id && u.data.is_sheet()))) {
            ui.label("Прозрачность, %");
            let shared=common(items.iter().filter_map(|item|match item {Item::Underlay(id)=>self.underlays.iter().find(|u|u.id==*id).map(|u|u.transparency),_=>None}));
            let mut value=shared.unwrap_or(0.) as f64*100.;
            let response=ui.add(mini_fem::numeric::drag(&mut value).range(0. ..=100.).speed(1.).update_while_editing(false)
                .custom_formatter(move|v,_|shared.map_or_else(||"Различные".into(), |_|format!("{v:.0}"))));
            if response.changed() {patches.push((Change::UnderlayTransparency((value/100.) as f32),response.id));}
            ui.end_row();
        }
    }
    fn property_rows(&mut self, ui: &mut egui::Ui, items: &[Item], general: bool, specific: bool) {
        let generated = items
            .iter()
            .filter_map(|item| match item {
                Item::Contour(id) if self.generator_readonly(*id) => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>();
        if let Some(&id) = generated.first() {
            ui.label("Элементы генератора доступны только для просмотра. Правки выполняются в исходном узле.");
            if let Some(source) = self.generator_source_description(id) {
                ui.small(source);
            }
            if ui.button("Открыть исходный узел").clicked() {
                self.open_generator_source(id);
            }
        }
        let ids = items.iter().map(|item| item.id()).collect::<Vec<_>>();
        let locked = self.movement_locked_contours();
        let can_move = items
            .iter()
            .all(|item| !matches!(item, Item::Contour(id) if locked.contains(id)));
        ui.push_id((items,general,specific),|ui|{
            let editable=self.property_editable(items);let mut patches=vec![];
            let mut finished_offset_edits = vec![];
            ui.add_enabled_ui(editable,|ui|{
                egui::Grid::new("object_property_grid").num_columns(2).spacing([12.,8.]).show(ui,|ui|{
                    if general {
                        ui.label("Наименование");
                        let value=common(items.iter().map(|&item|self.property_name(item)));
                        let draft_id=ui.scope_id().with("name_draft");
                        let(mut draft,mut dirty)=ui.ctx().data(|d|d.get_temp::<(String,bool)>(draft_id)).unwrap_or_else(||(value.clone().unwrap_or_default(),false));
                        if !dirty {draft=value.clone().unwrap_or_default();}
                        let response=ui.add(egui::TextEdit::singleline(&mut draft).hint_text("Различные").char_limit(1024));
                        dirty|=response.changed();
                        if dirty&&(response.lost_focus()||response.has_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter))) {patches.push((Change::Name(draft.clone()),response.id));dirty=false;}
                        ui.ctx().data_mut(|d|d.insert_temp(draft_id,(draft,dirty)));ui.end_row();
                        if items.iter().all(|item|matches!(item,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Space))) {
                            ui.label("Тип");
                            let shared=common(items.iter().map(|item|self.property_contour(item.id()).unwrap().placement.space_type_id));
                            let mut value=shared.flatten();
                            let mut chosen=false;
                            let label=if shared.is_none(){"Различные"}else{value.and_then(|id|self.spaces.data.types.get(&id)).map_or("Не задан",|t|t.name.as_str())};
                            let response=egui::ComboBox::from_id_salt("space_type").width(250.).truncate().selected_text(label).show_ui(ui,|ui| {
                                chosen|=ui.selectable_value(&mut value,None,"Не задан").clicked();
                                for (&id,t) in &self.spaces.data.types {chosen|=ui.selectable_value(&mut value,Some(id),t.name.as_str()).clicked();}
                            }).response;
                            if chosen&&(shared.is_none()||value!=shared.flatten()) {patches.push((Change::SpaceTypeId(value),response.id));}
                            ui.end_row();
                            if let Some(t)=value.and_then(|id|self.spaces.data.types.get(&id)).filter(|t|!t.purpose.is_empty()) {ui.label("Назначение");ui.label(&t.purpose);ui.end_row();}
                        }
                        if items.iter().all(|item| matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| c.kind.is_annotation()))) {
                            let styles = ids.iter().map(|id| self.annotation_style(self.property_contour(*id).unwrap())).collect::<Vec<_>>();
                            ui.label("Цвет");
                            let shared = common(styles.iter().map(|style| style.color));
                            let mut color = shared.unwrap_or(styles[0].color);
                            ui.horizontal(|ui| {
                                let response = ui.color_edit_button_srgb(&mut color);
                                if response.changed() { patches.push((Change::AuxiliaryColor(color), response.id)); }
                                if shared.is_none() { ui.label("Различные"); }
                            });
                            ui.end_row();
                            ui.label("Толщина линии, пкс");
                            let shared = common(styles.iter().map(|style| style.width));
                            let mut width = shared.unwrap_or(styles[0].width);
                            let response = ui.add(mini_fem::numeric::drag(&mut width).range(0.1..=20.).speed(0.1)
                                .update_while_editing(false).custom_formatter(move |value,_| shared.map_or_else(|| "Различные".into(), |_| format!("{value:.1}"))))
                                .on_hover_text("Экранная толщина линии, не зависит от масштаба модели");
                            if response.changed() { patches.push((Change::AuxiliaryWidth(width), response.id)); }
                            ui.end_row();
                        }
                        if items.iter().all(|i|matches!(i,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Axis))) {
                            ui.label("Продление осей, мм");
                            let shared=common(items.iter().map(|i|self.property_contour(i.id()).unwrap().placement.axis_extension_mm));
                            let mut value=shared.unwrap_or(2000.);
                            let response=ui.add(mini_fem::numeric::drag(&mut value).range(0. ..=1e6).speed(100.).update_while_editing(false).custom_formatter(move|v,_|shared.map_or_else(||"Различные".into(),|_|format!("{v:.1}")))).on_hover_text("Продление линии и вынос марки от каждого конца. Исходные точки и привязки сохраняются.");
                            if response.changed(){patches.push((Change::AxisExtension(value),response.id));}ui.end_row();
                        }
                        ui.label(if items.iter().all(|i|matches!(i,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Axis))) { "Размещение" } else if items.iter().all(|i|matches!(i,Item::Underlay(_))) { "Отображать на этаже" } else { "Этаж" });
                        if items.iter().all(|&i|self.property_floor(i).is_some()) {
                            let common=common(items.iter().map(|&i|self.property_floor(i).unwrap()));let mut value=common.unwrap_or(0);
                            let allow=can_move&&items.iter().all(|item|match item {Item::Contour(id)=>{
                                let contour = self.property_contour(*id).unwrap();
                                contour.placement.rigid_link_targets.is_none() && contour.parent.is_none_or(|p|items.iter().any(|i|matches!(i,Item::Contour(id) if *id==p)))
                            },_=>true});
                            let allow_copies = self.building.enabled && items.iter().all(|item| {
                                matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| self.selectable(c)))
                            });
                            let mut choose_multiple = false;
                            let linked = items.iter().any(|item| matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| c.placement.floor_group.is_some())));
                            let replicated = linked && self.has_linked_floor_copies(&ids);
                            let response=ui.horizontal(|ui| {
                            let response=ui.add_enabled_ui(allow || allow_copies,|ui|egui::ComboBox::from_id_salt("floor").selected_text(if replicated { "Несколько…" } else { self.building.floors.iter().find(|f|f.id==value).map_or("Различные",|f|f.name.as_str()) }).show_ui(ui,|ui|{
                                if allow_copies {
                                    choose_multiple = ui.selectable_label(false, "Несколько…").clicked();
                                }
                                ui.add_enabled_ui(allow, |ui| {
                                    for f in &self.building.floors {ui.selectable_value(&mut value,f.id,&f.name);}
                                });
                            })).inner.response;
                            if replicated && ui.button("Разбить").on_hover_text("Сохранить элементы на этажах и удалить связь геометрии и свойств между экземплярами").clicked() {
                                if let Err(error)=self.split_floor_instances(&ids) {self.status=error;}
                            }
                            response
                            }).inner;
                            if value!=common.unwrap_or(0){
                                if linked {
                                    if let Err(error) = self.replicate_contours_to_floors(&ids, &std::collections::BTreeSet::from([value])) { self.status = error; }
                                } else { patches.push((Change::Floor(value),response.id)); }
                            }
                            if choose_multiple { self.begin_floor_copies(items); }
                        }else{ui.label(if items.iter().all(|i| matches!(i,Item::Contour(id) if self.property_contour(*id).is_some_and(|c|c.kind==Kind::Axis))) { "Общие для проекта" } else { "Не задан" });}ui.end_row();
                        if items.iter().all(|item| matches!(item, Item::Contour(_))) {
                            let value = common(ids.iter().map(|id| self.property_contour(*id).unwrap().placement.movement_locked));
                            let mut movement_locked = value.unwrap_or(false);
                            ui.label("Блокировать перемещение");
                            let response = ui.add(egui::Checkbox::new(&mut movement_locked, "").indeterminate(value.is_none()))
                                .on_hover_text("Фиксирует положение объекта и его вершин при редактировании и округлении координат");
                            if response.changed() { patches.push((Change::MovementLock(movement_locked), response.id)); }
                            ui.end_row();
                        }
                        if items.iter().all(|item| matches!(item, Item::Contour(id) if self.property_contour(*id).is_some_and(|c| c.kind==Kind::Support))) {
                            ui.label("Генерация АЖТ");
                            let shared=common(ids.iter().map(|id| self.property_contour(*id).unwrap().placement.wall_rigid_zones));
                            let mut enabled=shared.unwrap_or(false);
                            let response=ui.add(egui::Checkbox::new(&mut enabled,"").indeterminate(shared.is_none()))
                                .on_hover_text("Расчётные жёсткие области по длине и толщине стены на отметках примыкающих плит. После изменения перестройте сетку.");
                            if response.changed() {patches.push((Change::WallRigidZones(enabled),response.id));}
                            ui.end_row();
                        }
                    }
                    self.underlay_property_rows(ui, items, &mut patches);
                    let contours=items.iter().filter_map(|item|match item {Item::Contour(id)=>self.property_contour(*id),_=>None}).collect::<Vec<_>>();
                    if contours.len()==items.len()&&!contours.is_empty() {
                        if contours.iter().all(|c| c.load.is_some()) {
                            ui.label("Загружение");
                            let shared = common(contours.iter().map(|c| c.load.as_ref().unwrap().case_id));
                            let mut value = shared;
                            let response = ui.add_enabled_ui(contours.iter().all(|c| c.parent.is_none()), |ui| {
                                egui::ComboBox::from_id_salt("property_load_case")
                                    .selected_text(self.load_cases.iter().find(|c| Some(c.id) == value)
                                        .map_or_else(|| "Различные".into(), |c| c.display_name()))
                                    .show_ui(ui, |ui| {
                                        for case in &self.load_cases {
                                            ui.selectable_value(&mut value, Some(case.id), case.display_name());
                                        }
                                    })
                            }).inner.response;
                            if let Some(case) = value.filter(|_| value != shared) {
                                patches.push((Change::LoadCase(case), response.id));
                            }
                            ui.end_row();
                            if contours.iter().all(|c| c.kind.is_load() && c.kind != Kind::LoadHole) {
                                use crate::plan_trace::loads::{MESH_CONSTRAINT_HELP, MESH_CONSTRAINT_LABEL};

                                ui.label(MESH_CONSTRAINT_LABEL);
                                let shared = common(contours.iter().map(|c| c.load.as_ref().unwrap().mesh_constraint));
                                let mut enabled = shared.unwrap_or(false);
                                let response = ui.add(egui::Checkbox::without_text(&mut enabled).indeterminate(shared.is_none()))
                                    .on_hover_text(MESH_CONSTRAINT_HELP);
                                if response.changed() {
                                    patches.push((Change::LoadMeshConstraint(enabled), response.id));
                                }
                                ui.end_row();
                            }
                            if let Some(dimension) = common(contours.iter().map(|c| c.load_dimension()))
                                .filter(|_| contours.iter().all(|c| c.kind != Kind::LoadHole)) {
                                ui.label(format!("Интенсивность (расчётная), {}", self.load_units.intensity_label(dimension)));
                                let value=common(contours.iter().map(|c|c.load.as_ref().unwrap().magnitude.in_units(self.load_units,self.gravity)));
                                let mut number=value.unwrap_or(0.);
                                let response=ui.add(mini_fem::numeric::drag(&mut number).speed(0.1).update_while_editing(false)
                                    .custom_formatter(move|v,_|value.map_or_else(||"Различные".into(),|_|format!("{v:.4}"))));
                                if response.changed() {patches.push((Change::LoadMagnitude(crate::plan_trace::loads::Magnitude {value:number,units:self.load_units}),response.id));}ui.end_row();
                                if dimension == 2 {
                                    ui.label("Наложение");
                                    let value=common(contours.iter().map(|c|c.load.as_ref().unwrap().additive));let mut enabled=value.unwrap_or(false);
                                    let response=ui.add(egui::Checkbox::new(&mut enabled,"").indeterminate(value.is_none())).on_hover_text("Прибавлять эту нагрузку к максимальной из обычных нагрузок того же загружения. Несколько отмеченных нагрузок суммируются.");
                                    if response.changed() {patches.push((Change::LoadAdditive(enabled),response.id));}ui.end_row();
                                }
                            }
                        }
                        if contours.iter().all(|c| c.kind == Kind::Hole) {
                            ui.label("Не учитывать");
                            let shared = common(contours.iter().map(|c| c.placement.ignore_opening));
                            let mut value = shared.unwrap_or(false);
                            let r = ui.add(egui::Checkbox::new(&mut value, "").indeterminate(shared.is_none()));
                            if r.changed() { patches.push((Change::IgnoreOpening(value), r.id)); }
                            ui.end_row();
                        }
                        if contours.iter().all(|c| c.kind == Kind::WallOpening) {
                            ui.label("Стена");
                            let parent = common(contours.iter().map(|c| c.parent));
                            ui.label(parent.flatten().and_then(|id| self.property_contour(id))
                                .map_or_else(|| "Различные".into(), |c| c.display_name()));
                            ui.end_row();
                            for (bottom, label) in [(true,"От низа стены, мм"),(false,"Высота отверстия, мм")] {
                                ui.label(label);
                                let shared = common(contours.iter().map(|c| if bottom { c.placement.wall_opening_bottom_mm } else { c.placement.wall_opening_height_mm }));
                                let mut value = shared.unwrap_or(if bottom { 0. } else { 2100. });
                                let response = ui.add_enabled(can_move, mini_fem::numeric::drag(&mut value)
                                    .range(if bottom {-1e6..=1e6} else {0.001..=1e6})
                                    .speed(10.).update_while_editing(false)
                                    .custom_formatter(move|v,_|shared.map_or_else(||"Различные".into(), |_|format!("{v:.1}"))))
                                    .on_hover_text("Отверстие обрезается по фактическим низу и верху родительской стены. Полностью вне стены — ошибка.");
                                if response.changed() { patches.push((if bottom {Change::WallOpeningBottom(value)} else {Change::WallOpeningHeight(value)},response.id)); }
                                ui.end_row();
                            }
                            ui.label("Ширина, мм");
                            let width=common(contours.iter().map(|c|path_length(&c.points,false)));
                            ui.label(width.map_or_else(||"Различные".into(),|v|format!("{v:.1}")));
                            ui.end_row();
                        }
                        if contours.iter().all(|c| c.kind == Kind::Slab) {
                            ui.label("Абсолютно жёсткая вставка Z, мм");
                            let mut value = common(contours.iter().map(|c| c.placement.slab_rigid_z_mm)).unwrap_or(0.);
                            let r = ui.add_enabled(can_move, mini_fem::numeric::drag(&mut value).range(-1e6..=1e6).update_while_editing(false));
                            if r.changed() { patches.push((Change::SlabRigidZ(value), r.id)); }
                            ui.end_row();
                        }
                        if contours.iter().all(|c|family(c.kind).is_some()) {
                            if contours.iter().all(|c| matches!(c.kind,Kind::Slab|Kind::Support)){
                                ui.label("Толщина, мм");
                                let value=common(contours.iter().map(|c| self.stiffnesses.plate_thickness_mm.get(&c.id).copied())).flatten();
                                if let Some((h,id))=column_number_edit(ui,"plate_thickness",value,3,true,"Толщина каждой выбранной плиты или стены, мм"){
                                    patches.push((Change::Thickness(h),id));
                                }
                                ui.end_row();
                                if let Some(kind) = common(contours.iter().map(|c| c.kind)) {
                                    use model::PhysicalAnchor::{Center, NegativeFace, PositiveFace};
                                    let (choices, hint) = if kind == Kind::Slab {
                                        ([(Center, "По центру"), (PositiveFace, "По верхней"), (NegativeFace, "По нижней")],
                                         "Только для объёма плиты. Положительное смещение направлено вверх. Учитывается жёсткая вставка Z.")
                                    } else {
                                        ([(Center, "По центру"), (NegativeFace, "По внутренней"), (PositiveFace, "По внешней")],
                                         "Только для объёма стены. Положительное смещение направлено наружу. У открытой стены внутренняя сторона слева по ходу построения, у замкнутой — внутри контура.")
                                    };
                                    ui.label("Привязка физики").on_hover_text(hint);
                                    let shared = common(contours.iter().map(|c| c.placement.physical_anchor));
                                    let mut value = shared;
                                    let label = choices.iter().find(|(a,_)| Some(*a) == shared).map_or("Различные", |(_,s)| *s);
                                    let response = egui::ComboBox::from_id_salt("physical_anchor").selected_text(label).show_ui(ui, |ui| {
                                        for (anchor, text) in choices {
                                            ui.selectable_value(&mut value, Some(anchor), text);
                                        }
                                    }).response.on_hover_text(hint);
                                    if let Some(anchor) = value.filter(|_| value != shared) {
                                        patches.push((Change::PhysicalAnchor(anchor), response.id));
                                    }
                                    ui.end_row();
                                    ui.label("Смещение физики, мм").on_hover_text(hint);
                                    let value = common(contours.iter().map(|c| c.placement.physical_offset_mm));
                                    if let Some((mm,id)) = column_number_edit(ui,"physical_offset",value,3,true,hint) {
                                        patches.push((Change::PhysicalOffset(mm),id));
                                    }
                                    ui.end_row();
                                }
                            } else if contours.iter().all(|c|matches!(c.kind,Kind::Beam|Kind::Column)){
                            ui.label("Сечение");
                            let kinds=common(contours.iter().map(|c|family(c.kind).unwrap().section_family()));
                            let shared=common(contours.iter().map(|c|self.stiffnesses.assignments.get(&c.id).copied().unwrap_or(0)));let mut value=shared.unwrap_or(0);
                            let response=ui.add_enabled_ui(kinds.is_some(),|ui|egui::ComboBox::from_id_salt("stiffness").selected_text(self.stiffnesses.entries.get(&value).map_or("Различные",|e|e.name.as_str())).show_ui(ui,|ui|{
                                for(&id,e) in self.stiffnesses.entries.iter().filter(|(_,e)|Some(e.family.section_family())==kinds){ui.selectable_value(&mut value,id,&e.name);}
                            })).inner.response;
                            if value!=shared.unwrap_or(0){patches.push((Change::Stiffness(value),response.id));}ui.end_row();
                            }
                            ui.label("Материал");
                            let shared = common(contours.iter().map(|c| self.stiffnesses.material_id(c.id).unwrap_or(0)));
                            let mut value = shared.unwrap_or(0);
                            let response = self.material_combo(ui, "material", &mut value);
                            if value != shared.unwrap_or(0) { patches.push((Change::Material(value), response.id)); }
                            ui.end_row();
                        }
                        if contours.iter().all(|c| c.kind == Kind::Column) {
                            for (axis, (field, label)) in [("column_x", "X вставки, мм"), ("column_y", "Y вставки, мм")].into_iter().enumerate() {
                                ui.label(label);
                                let value = common(contours.iter().map(|c| c.points.first().map(|p| p[axis]))).flatten();
                                if let Some((value, id)) = column_number_edit(ui, field, value, 3, can_move,
                                    "Координата точки вставки в глобальной системе проекта. Значение применяется к выбранным колоннам.") {
                                    patches.push((Change::ColumnCoordinate(axis, value), id));
                                }
                                ui.end_row();
                            }
                            ui.label("Угол поворота, °");
                            let degrees = common(contours.iter().map(|c| c.column_angle.to_degrees()));
                            if let Some((value, id)) = column_number_edit(ui, "column_angle", degrees, 2, can_move,
                                "Поворот сечения в плане вокруг оси колонны. Положительное направление — от X к Y.") {
                                patches.push((Change::ColumnAngle(value.to_radians()), id));
                            }
                            ui.end_row();
                        }
                        let bar_design = contours.iter().all(|c| matches!(c.kind, Kind::Column | Kind::Beam));
                        if bar_design || contours.iter().all(|c| matches!(c.kind, Kind::Slab | Kind::Support)) {
                            ui.label("Конструирование");
                            let shared = common(contours.iter().map(|c| self.stiffnesses.design_id(c.id)));
                            let mut value = shared.flatten();
                            let response = egui::ComboBox::from_id_salt("property_construction_design")
                                .selected_text(value.and_then(|id| self.stiffnesses.designs.get(&id))
                                    .map_or("Различные", |d| d.name.as_str()))
                                .show_ui(ui, |ui| {
                                    for (&id, design) in self.stiffnesses.designs.iter().filter(|(_, d)| d.bar == bar_design) {
                                        ui.selectable_value(&mut value, Some(id), &design.name);
                                    }
                                }).response;
                            if let Some(id) = value.filter(|_| value != shared.flatten()) {
                                patches.push((Change::Design(id), response.id));
                            }
                            ui.end_row();
                        }
                        if contours.iter().all(|c|c.kind==Kind::Slab) {
                            ui.label("Воспринимает ветер");
                            let shared=common(contours.iter().map(|c|c.placement.receives_wind));let mut value=shared.unwrap_or(false);
                            let response=ui.add(egui::Checkbox::without_text(&mut value).indeterminate(shared.is_none()))
                                .on_hover_text("При автоматическом назначении ветра нагружаются только отмеченные плиты выше земли. Изменение признака не меняет уже назначенные нагрузки — обновите их в расчёте ветра.");
                            if response.changed(){patches.push((Change::ReceivesWind(value),response.id));}ui.end_row();
                            ui.label("Вырезать из других плит");
                            let shared=common(contours.iter().map(|c|c.placement.cut_other_slabs));let mut value=shared.unwrap_or(false);
                            let r=ui.add(egui::Checkbox::without_text(&mut value).indeterminate(shared.is_none())).on_hover_text("Автоматически создаёт связанные отверстия в содержащих плитах на той же отметке. Перемещаются и удаляются вместе с этой плитой.");
                            if r.changed(){patches.push((Change::CutOtherSlabs(value),r.id));}ui.end_row();
                        }
                        if contours.iter().all(|c|matches!(c.kind,Kind::Support|Kind::Column)) {
                            ui.label("Расчётная длина");
                            let shared=common(contours.iter().map(|c|c.calculate_effective_length));
                            let mut value=shared.unwrap_or(false);
                            let response=ui.add(egui::Checkbox::new(&mut value,"Вычислять").indeterminate(shared.is_none()))
                                .on_hover_text("При МКЭ-расчёте определять расчётные длины только отмеченных стен и колонн. Сетка не изменяется.");
                            if response.changed(){patches.push((Change::EffectiveLength(value),response.id));}ui.end_row();
                        }
                        if contours.iter().all(|c| matches!(c.kind,Kind::Beam|Kind::Column)) {
                            for (axis,label) in [(0,"Жёсткая вставка Y, мм"),(1,"Жёсткая вставка Z, мм")] {
                                ui.label(label);
                                let shared=common(contours.iter().map(|c|c.placement.rigid_yz_mm[axis]));
                                let mut value=shared.unwrap_or(0.);
                                let response=ui.add_enabled(can_move, mini_fem::numeric::drag(&mut value).range(-1e6..=1e6).speed(1.).update_while_editing(false))
                                    .on_hover_text("От узлов схемы к упругой оси стержня, по местным осям сечения с учётом поворота. Одинаково на обоих концах каждого КЭ. Плюс — по направлению оси.");
                                if response.changed(){patches.push((Change::RigidOffset(axis,value),response.id));}ui.end_row();
                            }
                        }
                        if contours.iter().all(|c| c.kind==Kind::Column) {
                            ui.label("Разбивать на КЭ");
                            let shared=common(contours.iter().map(|c|c.placement.column_subdivide));
                            let mut value=shared.unwrap_or(false);
                            let response=ui.add(egui::Checkbox::without_text(&mut value).indeterminate(shared.is_none()))
                                .on_hover_text("Равномерно делить колонну по размеру КЭ. Узлы сопряжений и приложения сил сохраняются независимо от этой галочки.");
                            if response.changed(){patches.push((Change::ColumnSubdivide(value),response.id));}ui.end_row();
                        }
                        if specific && contours.iter().all(|c| c.kind == Kind::MeshRegion) {
                            ui.label("Размер КЭ, мм");
                            let shared = common(contours.iter().filter_map(|c| c.refinement.as_ref().map(|r| r.size)));
                            let mut size = shared.unwrap_or(self.mesh_size);
                            let mut field = mini_fem::numeric::drag(&mut size)
                                .range(100. ..=1e6).speed(10.).update_while_editing(false);
                            if shared.is_none() {
                                field = field.custom_formatter(|_, _| "Различные".into());
                            }
                            let response = ui.add(field)
                                .on_hover_text("Локальный шаг сетки внутри области плиты, от 100 мм.");
                            if response.changed() {
                                patches.push((Change::RegionSize(size), response.id));
                            }
                            ui.end_row();
                        }
                        if contours.iter().all(|c| matches!(c.kind,Kind::Slab|Kind::Support|Kind::Beam|Kind::Column)) {
                            ui.label("Размер КЭ, мм");
                            let value=common(contours.iter().map(|c|c.mesh_size_mm));let mut size=value.unwrap_or(0.);
                            let enabled=contours.iter().any(|c| c.kind!=Kind::Column || c.placement.column_subdivide);
                            let response=ui.add_enabled(enabled,mini_fem::numeric::drag(&mut size).range(0. ..=1e6).speed(50.).custom_formatter(move|v,_|value.map_or_else(||"Различные".into(), |_|format!("{v:.0}")))).on_hover_text("0 — общий размер КЭ из проекта; индивидуальный размер не менее 100 мм")
                                .on_disabled_hover_text("Включите «Разбивать на КЭ». Сохранённый размер применяется только при включённой галочке.");
                            if response.changed(){patches.push((Change::MeshSize(if size>0. {size.max(100.)} else {0.}),response.id));}ui.end_row();
                        }
                        if contours.iter().all(|c| c.kind.is_restraint()) {
                            for (row, label) in ["Перемещения", "Повороты"].into_iter().enumerate() {
                                ui.label(label);
                                ui.horizontal(|ui| {
                                    for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                                        let bit = 1 << (row * 3 + axis);
                                        let state = common(contours.iter().map(|c| c.restraint_mask & bit != 0));
                                        let caption = if state.is_none() { format!("{name} ·") } else { name.into() };
                                        let response = ui.selectable_label(state == Some(true), caption);
                                        if response.clicked() {
                                            patches.push((Change::RestraintDof(bit, state != Some(true)), response.id));
                                        }
                                    }
                                });
                                ui.end_row();
                            }
                        }
                        if contours.iter().all(|c| matches!(c.kind, Kind::Beam | Kind::Column)) {
                            const AXES: [[&str; 3]; 2] = [["X", "Y", "Z"], ["Ux", "Uy", "Uz"]];
                            for (end, label) in ["Шарниры в начале", "Шарниры в конце"].into_iter().enumerate() {
                                ui.label(label);
                                ui.vertical(|ui| {
                                    for (row, axes) in AXES.into_iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            for (axis, name) in axes.into_iter().enumerate() {
                                                let bit = 1 << (row * 3 + axis);
                                                let state = common(contours.iter().map(|c| c.placement.beam_releases[end] & bit != 0));
                                                let caption = if state.is_none() { format!("{name} ·") } else { name.into() };
                                                let response = ui.selectable_label(state == Some(true), caption)
                                                    .on_hover_text(if row == 0 { "Свободное перемещение вдоль местной оси" } else { "Свободный поворот вокруг местной оси" });
                                                if response.clicked() {
                                                    patches.push((Change::BeamRelease(end, bit, state != Some(true)), response.id));
                                                }
                                            }
                                        });
                                    }
                                });
                                ui.end_row();
                            }
                        }
                        let same_kind = common(contours.iter().map(|c| c.kind));
                        if contours.iter().all(|c| c.load.is_some() && c.kind != Kind::LoadHole) {
                            let moment = common(contours.iter().map(|c| c.load.as_ref().unwrap().moment));
                            if let Some(moment) = moment {
                                ui.label(if moment { "Ось момента" } else { "Направление силы" });
                                let axis = common(contours.iter().map(|c| c.load.as_ref().unwrap().direction));
                                let mut selected = axis;
                                let response = egui::ComboBox::from_id_salt("load_axis").selected_text(axis.map_or("Различные", |a| a.label(moment))).show_ui(ui, |ui| {
                                    for axis in [crate::plan_trace::loads::Direction::X, crate::plan_trace::loads::Direction::Y, crate::plan_trace::loads::Direction::Z] {
                                        ui.selectable_value(&mut selected, Some(axis), axis.label(moment));
                                    }
                                    if contours.iter().all(|c| c.kind == Kind::LoadLine) {
                                        use crate::plan_trace::loads::Direction;
                                        ui.selectable_value(&mut selected, Some(Direction::NormalXoy), Direction::NormalXoy.label(false))
                                            .on_hover_text("Положительная нагрузка направлена влево по ходу линии");
                                    }
                                }).response;
                                if selected != axis {
                                    if let Some(axis) = selected { patches.push((Change::LoadDirection(axis), response.id)); }
                                }
                                ui.end_row();
                            }
                        }
                        let load_levels = contours.iter().all(|c| matches!(c.kind, Kind::LoadPoint | Kind::LoadLine | Kind::LoadArea));
                        if specific && same_kind == Some(Kind::LoadHole) && self.building.enabled {
                            ui.label("Уровень отверстия нагрузки");
                            let z = common(contours.iter().map(|c| self.source_heights(c)[0]));
                            ui.label(z.map_or_else(|| "Различные".into(), |z| format!("{z:.1} мм · по нагрузке")));
                            ui.end_row();
                        }
                        if specific || load_levels {
                            let bound_rigid_link = same_kind == Some(Kind::RigidLink) && contours.iter().any(|c| c.placement.rigid_link_targets.is_some());
                            if bound_rigid_link {
                                ui.label("Привязка АЖТ");
                                if let Some([column, wall]) = common(contours.iter().map(|c| c.placement.rigid_link_targets)).flatten() {
                                    ui.label(format!("Колонна {column} · стена {wall}"));
                                } else {
                                    ui.label("По связанным объектам");
                                }
                                ui.end_row();
                            }
                            let slots: &[(usize, &str)] = if load_levels {
                                &[(0, "Уровень нагрузки")]
                            } else {
                                match same_kind {
                                    Some(Kind::Slab) => &[(0, "Уровень плиты")],
                                    Some(Kind::Beam) if self.building.enabled => &[(0, "Привязка уровня")],
                                    Some(Kind::Foundation) => &[(0, "Уровень основания")],
                                    Some(Kind::Space) => &[(0, "Привязка низа")],
                                    Some(Kind::PointRestraint | Kind::Restraint) => &[(0, "Уровень опоры")],
                                    Some(Kind::Support | Kind::Column) => &[(1, "Привязка низа"), (2, "Привязка верха")],
                                    Some(Kind::RigidLink) if bound_rigid_link => &[(1, "Низ АЖТ"), (2, "Верх АЖТ")],
                                    Some(Kind::RigidLink) => &[(1, "Привязка низа"), (2, "Привязка верха")],
                                    _ => &[],
                                }
                            };
                            let space = same_kind == Some(Kind::Space);
                            if !slots.is_empty() && !self.building.enabled && !space {ui.label("Привязки уровней");ui.label("Включите режим здания");ui.end_row();}
                            for &(slot,label) in slots.iter().filter(|_|self.building.enabled || space) {
                                ui.label(label);
                                if bound_rigid_link {
                                    let z = common(contours.iter().map(|c| self.source_heights(c)[slot - 1]));
                                    ui.label(z.map_or_else(|| "Различные".into(), |z| format!("{z:.1} мм")));
                                    ui.end_row();
                                    continue;
                                }
                                let beam = same_kind == Some(Kind::Beam);
                                ui.add_enabled_ui(can_move, |ui| {
                                    let anchor = common(contours.iter().map(|c| {
                                        (!c.is_free_beam()).then_some(level_ref_read(c, slot).anchor)
                                    }));
                                    let mut selected = anchor;
                                    let response=egui::ComboBox::from_id_salt(("anchor",slot)).width(145.).selected_text(anchor.map_or("Различные", |a| a.map_or("Свободная", LevelAnchor::label))).show_ui(ui,|ui|{
                                        for a in [LevelAnchor::Bottom,LevelAnchor::Top] {ui.selectable_value(&mut selected,Some(Some(a)),a.label());}
                                        if beam { ui.selectable_value(&mut selected, Some(None), "Свободная"); }
                                    }).response;
                                    if selected != anchor {
                                        if let Some(selected) = selected {
                                            if beam { patches.push((Change::BeamLevel(selected), response.id)); }
                                            else if let Some(selected) = selected { patches.push((Change::Anchor(slot, selected), response.id)); }
                                        }
                                    }
                                });
                                ui.end_row();
                                if beam && contours.iter().any(|c| c.is_free_beam()) { continue; }
                                ui.label(match slot {
                                    1 => "Отметка низа",
                                    2 => "Отметка верха",
                                    _ if space => "Отметка низа",
                                    _ => "Смещение от уровня",
                                });
                                ui.horizontal(|ui| {
                                    let value=common(contours.iter().map(|c|level_ref_read(c,slot).offset_mm));
                                    let original=value.unwrap_or(0.);
                                    let mut offset=original;
                                    let response=ui.add_enabled(can_move, mini_fem::numeric::drag(&mut offset).speed(10.).range(-1e6..=1e6).update_while_editing(false).custom_formatter(move|v,_|if value.is_none(){"Различные".into()}else{format!("{v:.1}")}))
                                        .on_hover_text("Смещение по Z относительно выбранной привязки, мм");
                                    ui.label("мм");
                                    let applied=offset!=original || value.is_none() && response.changed() && response.lost_focus();
                                    if response.drag_stopped() || response.lost_focus() || (applied && !response.dragged()) {
                                        finished_offset_edits.push(response.id);
                                    }
                                    if applied{patches.push((Change::Offset(slot,offset),response.id));}
                                });
                                ui.end_row();
                            }
                            if space {
                                ui.label("Привязка верха");
                                let anchor = common(contours.iter().map(|c| c.placement.space_top.map(|level| level.anchor)));
                                let mut selected = anchor;
                                let response = ui.add_enabled_ui(can_move, |ui| {
                                    egui::ComboBox::from_id_salt("space_top_anchor").width(145.)
                                        .selected_text(anchor.map_or("Различные", |a| a.map_or("По перекрытию", LevelAnchor::label)))
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(&mut selected, Some(None), "По перекрытию");
                                            for a in [LevelAnchor::Bottom, LevelAnchor::Top] {
                                                ui.selectable_value(&mut selected, Some(Some(a)), a.label());
                                            }
                                        }).response
                                }).inner;
                                if selected != anchor {
                                    if let Some(anchor) = selected { patches.push((Change::SpaceTopAnchor(anchor), response.id)); }
                                }
                                ui.end_row();
                                ui.label("Отметка верха");
                                if contours.iter().all(|c| c.placement.space_top.is_some()) {
                                    let value = common(contours.iter().map(|c| c.placement.space_top.unwrap().offset_mm));
                                    let original = value.unwrap_or(0.);
                                    let mut offset = original;
                                    ui.horizontal(|ui| {
                                        let response = ui.add_enabled(can_move, mini_fem::numeric::drag(&mut offset).speed(10.)
                                            .range(-1e6..=1e6).update_while_editing(false)
                                            .custom_formatter(move |v, _| value.map_or_else(|| "Различные".into(), |_| format!("{v:.1}"))))
                                            .on_hover_text("Смещение по Z относительно выбранной привязки, мм");
                                        ui.label("мм");
                                        let applied = offset != original || value.is_none() && response.changed() && response.lost_focus();
                                        if response.drag_stopped() || response.lost_focus() || (applied && !response.dragged()) {
                                            finished_offset_edits.push(response.id);
                                        }
                                        if applied { patches.push((Change::SpaceTopOffset(offset), response.id)); }
                                    });
                                } else {
                                    ui.label(if anchor == Some(None) { "По верхней грани перекрытия" } else { "Различные" });
                                }
                                ui.end_row();
                            }
                        }
                    }
                });
            });
            if specific && items.iter().all(|i|matches!(i,Item::Contour(_))) {self.foundation_property_rows(ui, &ids);}
            self.property_quantity_rows(ui,items);
            if !editable && generated.is_empty() {ui.colored_label(Color32::LIGHT_BLUE,"Свойства доступны для просмотра. Для изменения снимите блокировку исходных данных/категории.");}
            for (patch,widget) in patches {self.property_apply(items,patch,widget);}
            if self.properties.last_edit.is_some_and(|(widget, _)| finished_offset_edits.contains(&widget)) {
                self.properties.last_edit = None;
            }
            for item in items {if let Item::Dimension(id)=*item {if let Some(m)=self.measurements.items.iter().find(|m|m.id==id){ui.label(format!("Размер {id} · {:.1} мм",m.length()));}}}
        });
    }
}
fn space_top_with_anchor(
    c: &Contour,
    extent: [f64; 2],
    anchor: Option<LevelAnchor>,
) -> Option<LevelRef> {
    let anchor = anchor?;
    let level = LevelRef {
        anchor,
        offset_mm: 0.,
    };
    let bottom = c.placement.slab.z(extent);
    let current = c.placement.space_top.map_or_else(
        || extent[1].max(bottom + extent[1] - extent[0]),
        |top| top.z(extent),
    );
    Some(LevelRef {
        offset_mm: current - level.z(extent),
        ..level
    })
}
fn level_ref(c: &mut Contour, slot: usize) -> &mut LevelRef {
    match slot {
        0 => &mut c.placement.slab,
        1 => &mut c.placement.bottom,
        _ => &mut c.placement.top,
    }
}
fn level_ref_read(c: &Contour, slot: usize) -> &LevelRef {
    match slot {
        0 => &c.placement.slab,
        1 => &c.placement.bottom,
        _ => &c.placement.top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_positions_are_saved_and_undoable_without_changing_mesh_input() {
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Support), c(2, Kind::Support), c(3, Kind::Slab)];
        let before = app.contours.clone();
        app.mesh_input = before.clone();
        let walls = [Item::Contour(1), Item::Contour(2)];
        let anchor = model::PhysicalAnchor::NegativeFace;
        app.property_apply(
            &walls,
            Change::PhysicalAnchor(anchor),
            egui::Id::unique("wall_anchor"),
        );
        app.property_apply(
            &walls,
            Change::PhysicalOffset(-35.),
            egui::Id::unique("wall_offset"),
        );
        app.property_apply(
            &walls,
            Change::PhysicalOffset(f64::NAN),
            egui::Id::unique("invalid"),
        );
        for wall in &app.contours[..2] {
            assert_eq!(wall.placement.physical_anchor, anchor);
            assert_eq!(wall.placement.physical_offset_mm, -35.);
            let saved = serde_json::to_vec(wall).unwrap();
            assert_eq!(&serde_json::from_slice::<Contour>(&saved).unwrap(), wall);
        }
        assert_eq!(app.contours[2], before[2]);
        assert!(model::same_mesh_input(&before, &app.contours));
        assert_eq!(app.mesh_input, before);
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours[0].placement.physical_offset_mm, 0.);
        assert_eq!(app.contours[0].placement.physical_anchor, anchor);
        assert!(app.undo_contour_edit());
        assert_eq!(app.contours, before);
        assert_eq!(app.mesh_input, before);
    }

    #[test]
    fn wall_rigid_zone_property_is_individual_saved_and_undoable() {
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Support), c(2, Kind::Support)];
        let before = app.contours.clone();
        app.mesh_input = before.clone();
        app.property_apply(
            &[Item::Contour(1)],
            Change::WallRigidZones(true),
            egui::Id::unique("wall_rigid"),
        );
        assert!(app.contours[0].placement.wall_rigid_zones);
        assert!(!app.contours[1].placement.wall_rigid_zones);
        assert!(app.mesh_input.is_empty());
        let json = serde_json::to_value(&app.contours[0]).unwrap();
        assert_eq!(json["placement"]["wall_rigid_zones"], true);
        let restored = serde_json::from_value::<Contour>(json).unwrap();
        assert!(restored.placement.wall_rigid_zones);
        app.press_undo_after_control_release();
        assert_eq!(app.contours, before);
        let mut old = serde_json::to_value(&before[0]).unwrap();
        if let Some(p) = old.get_mut("placement").and_then(|p| p.as_object_mut()) {
            p.remove("wall_rigid_zones");
        }
        assert!(
            !serde_json::from_value::<Contour>(old)
                .unwrap()
                .placement
                .wall_rigid_zones
        );
    }
    #[test]
    fn axis_color_uses_drawing_flags_and_preserves_individual_overrides() {
        let mut app = App::default();
        app.drawing_visibility.axes_color = [30, 150, 240];
        app.begin(Kind::Axis);
        app.sketch_click([0., 0.], false);
        app.sketch_click([1000., 0.], false);
        app.cancel();
        let id = app.contours[0].id;
        let items = [Item::Contour(id)];
        assert_eq!(
            app.object_ink(id, Kind::Axis),
            Color32::from_rgb(30, 150, 240)
        );
        assert_eq!(app.annotation_style(&app.contours[0]).color, [30, 150, 240]);
        app.property_apply(
            &items,
            Change::AuxiliaryWidth(5.),
            egui::Id::unique("axis_width"),
        );
        assert_eq!(app.contours[0].line_width(2.), 5.);
        assert_eq!(
            app.source_ink(&app.contours[0]),
            Color32::from_rgb(30, 150, 240)
        );
        app.property_apply(
            &items,
            Change::AuxiliaryColor([220, 70, 40]),
            egui::Id::unique("axis_color"),
        );
        app.drawing_visibility.axes_color = [50, 210, 90];
        assert_eq!(
            app.source_ink(&app.contours[0]),
            Color32::from_rgb(220, 70, 40)
        );
        assert_eq!(app.contours[0].line_width(2.), 5.);
    }
    #[test]
    fn auxiliary_style_is_individual_saved_undoable_and_preserves_mesh() {
        let mut app = App::default();
        app.contours = vec![
            c(1, Kind::Slab),
            c(2, Kind::Auxiliary),
            c(3, Kind::Auxiliary),
        ];
        app.fe_mesh = Some(crate::plan_trace::meshing::generate(&app.contours, 500.).unwrap());
        let generation = app.mesh_generation;
        let before = app.contours.clone();
        let items = [Item::Contour(2), Item::Contour(3)];
        app.property_apply(
            &items,
            Change::AuxiliaryColor([12, 130, 240]),
            egui::Id::unique("aux_color"),
        );
        app.property_apply(
            &[items[0]],
            Change::AuxiliaryWidth(5.),
            egui::Id::unique("aux_width"),
        );
        assert_eq!(
            app.object_ink(2, Kind::Auxiliary),
            Color32::from_rgb(12, 130, 240)
        );
        assert_eq!(app.contours[1].line_width(2.), 5.);
        assert_eq!(app.contours[2].line_width(2.), 2.);
        assert!(app.contours[0].auxiliary_style.is_none());
        let ctx = egui::Context::default();
        let render = |app: &mut App, spatial: bool| {
            crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        if spatial {
                            let (rect, response) =
                                ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                            app.paint_spatial_source_lines(
                                ui.painter(),
                                &|[x, y, z]| {
                                    (egui::pos2(200. + x as f32 * 0.1, 200. + y as f32 * 0.1), z)
                                },
                                rect,
                                &[],
                            );
                            app.spatial_source_interaction(
                                ui,
                                &response,
                                rect,
                                &|[x, y, z]| {
                                    (egui::pos2(200. + x as f32 * 0.1, 200. + y as f32 * 0.1), z)
                                },
                                0.,
                                &[],
                                None,
                            );
                        } else {
                            app.canvas(ui);
                        }
                    });
                },
            )
        };
        let has_style = |out: egui::FullOutput| {
            out.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::LineSegment{stroke,..} if stroke.width==5. && stroke.color==Color32::from_rgb(12,130,240)))
        };
        render(&mut app, false);
        assert!(
            has_style(render(&mut app, false)),
            "2D must use the individual style"
        );
        let enabled = app.building.enabled;
        app.building.enabled = true;
        assert!(
            render(&mut app, true)
                .shapes
                .iter()
                .any(|s| matches!(s.shape, egui::Shape::Callback(_))),
            "3D lines must use the depth-tested GPU callback"
        );
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        let vertices = app.spatial_source_line_vertices(
            &|[x, y, z]| (egui::pos2(200. + x as f32 * 0.1, 200. + y as f32 * 0.1), z),
            rect,
            &[],
        );
        assert!(!vertices.is_empty());
        assert!(vertices
            .iter()
            .all(|v| v.color == Color32::from_rgb(12, 130, 240).to_normalized_gamma_f32()));
        app.building.enabled = enabled;
        let json = serde_json::to_value(&app.contours[1]).unwrap();
        assert_eq!(
            serde_json::from_value::<Contour>(json.clone()).unwrap(),
            app.contours[1]
        );
        let mut old = json;
        old.as_object_mut().unwrap().remove("auxiliary_style");
        assert!(serde_json::from_value::<Contour>(old)
            .unwrap()
            .auxiliary_style
            .is_none());
        assert!(app.fe_mesh.is_some());
        assert_eq!(app.mesh_generation, generation);
        app.press_undo_after_control_release();
        assert_eq!(app.contours[1].line_width(2.), 2.);
        app.press_undo_after_control_release();
        assert_eq!(app.contours, before);
        assert!(app.fe_mesh.is_some());
        app.property_apply(
            &[items[0]],
            Change::AuxiliaryWidth(f32::NAN),
            egui::Id::unique("invalid"),
        );
        assert_eq!(app.contours, before);
    }

    #[test]
    fn column_angle_property_updates_linked_instances_and_undoes_each_change() {
        let mut app = App::new_project();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let mut column = c(1, Kind::Column);
        column.points.truncate(1);
        app.contours = vec![column];
        app.next_id = 2;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2]))
            .unwrap();
        let before = app.contours.clone();
        let widget = egui::Id::unique("angle");
        let angle = -37.5_f64.to_radians();
        app.mesh_input = before.clone();
        app.property_apply(&[Item::Contour(2)], Change::ColumnAngle(angle), widget);
        assert_eq!(app.contours.len(), 2);
        assert!(app.contours.iter().all(|c| c.column_angle == angle));
        assert!(app.mesh_input.is_empty());
        for (new, old) in app.contours.iter().zip(&before) {
            assert_eq!(new.points, old.points);
        }
        let rotated = app.contours.clone();
        app.property_apply(&[Item::Contour(2)], Change::ColumnAngle(0.), widget);
        assert!(app.contours.iter().all(|c| c.column_angle == 0.));
        app.undo();
        assert_eq!(app.contours, rotated);
        app.undo();
        assert_eq!(app.contours, before);
        app.contours[1].placement.movement_locked = true;
        let history = app.history.len();
        app.property_apply(&[Item::Contour(1)], Change::ColumnAngle(angle), widget);
        assert!(app.contours.iter().all(|c| c.column_angle == 0.));
        assert_eq!(app.history.len(), history);
    }

    #[test]
    fn column_insertion_coordinates_move_linked_instances_one_axis_at_a_time() {
        let mut app = App::new_project();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        let mut column = c(1, Kind::Column);
        column.points = vec![[-1200.75, 3400.25]];
        column.column_angle = -0.46;
        app.contours = vec![column];
        app.next_id = 2;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2]))
            .unwrap();
        let before = app.contours.clone();
        let x_widget = egui::Id::unique("column_x");
        let y_widget = egui::Id::unique("column_y");
        app.mesh_input = before.clone();
        app.property_apply(
            &[Item::Contour(2)],
            Change::ColumnCoordinate(0, 2250.125),
            x_widget,
        );
        assert!(app.mesh_input.is_empty());
        assert!(app
            .contours
            .iter()
            .all(|c| c.points == [[2250.125, 3400.25]]));
        let after_x = app.contours.clone();
        app.property_apply(
            &[Item::Contour(1)],
            Change::ColumnCoordinate(1, -800.5),
            y_widget,
        );
        for (new, original) in app.contours.iter().zip(&before) {
            let mut expected = original.clone();
            expected.points = vec![[2250.125, -800.5]];
            assert_eq!(*new, expected);
        }
        let project = serde_json::to_value(app.project_snapshot()).unwrap();
        assert_eq!(
            project["contours"][1]["points"],
            serde_json::json!([[2250.125, -800.5]])
        );
        app.undo();
        assert_eq!(app.contours, after_x);
        app.undo();
        assert_eq!(app.contours, before);

        let history = app.history.len();
        app.property_apply(
            &[Item::Contour(1)],
            Change::ColumnCoordinate(0, f64::INFINITY),
            x_widget,
        );
        app.contours[1].placement.movement_locked = true;
        app.property_apply(
            &[Item::Contour(1)],
            Change::ColumnCoordinate(0, 1500.),
            x_widget,
        );
        assert!(app
            .contours
            .iter()
            .all(|c| c.points == [[-1200.75, 3400.25]]));
        assert_eq!(app.history.len(), history);
    }

    #[test]
    fn column_subdivision_property_is_saved_defaults_off_and_invalidates_mesh_with_undo() {
        let mut app = App::new_project();
        let mut column = c(1, Kind::Column);
        column.points.truncate(1);
        app.contours = vec![column];
        app.next_id = 2;
        app.sync_building_objects();
        app.sync_stiffness_sources();
        let before = app.contours.clone();
        app.mesh_input = before.clone();
        app.property_apply(
            &[Item::Contour(1)],
            Change::ColumnSubdivide(true),
            egui::Id::unique("subdivide"),
        );
        assert!(app.contours[0].placement.column_subdivide);
        assert_eq!(app.contours[0].mesh_size_mm, 0.);
        assert!(app.mesh_input.is_empty());
        assert!(!model::same_mesh_input(&before, &app.contours));
        let mut value = serde_json::to_value(app.project_snapshot()).unwrap();
        assert_eq!(value["contours"][0]["placement"]["column_subdivide"], true);
        let mut restored = App::new_project();
        restored
            .apply_project(
                serde_json::from_value(value.clone()).unwrap(),
                "subdivide.slab.zip".into(),
            )
            .unwrap();
        assert!(restored.contours[0].placement.column_subdivide);
        value["contours"][0]["placement"]
            .as_object_mut()
            .unwrap()
            .remove("column_subdivide");
        let legacy: Contour = serde_json::from_value(value["contours"][0].clone()).unwrap();
        assert!(!legacy.placement.column_subdivide);
        // Separate checkbox clicks are separate undo operations, even when the
        // same widget is used without another edit in between.
        app.property_apply(
            &[Item::Contour(1)],
            Change::ColumnSubdivide(false),
            egui::Id::unique("subdivide"),
        );
        assert!(!app.contours[0].placement.column_subdivide);
        app.undo();
        assert!(app.contours[0].placement.column_subdivide);
        app.undo();
        assert_eq!(app.contours, before);
        assert!(model::same_mesh_input(&before, &app.contours));
    }

    #[test]
    fn beam_level_can_be_detached_and_reattached_with_undo() {
        let mut app = App::default();
        app.building.enabled = true;
        let mut beam = c(21, Kind::Beam);
        beam.points.truncate(2);
        beam.support_open = true;
        app.contours.push(beam);
        let items = [Item::Contour(21)];
        let widget = egui::Id::unique("beam_level_test");
        app.property_apply(&items, Change::BeamLevel(Some(LevelAnchor::Top)), widget);
        app.property_apply(&items, Change::Offset(0, -250.), widget);
        let z = app.building.extent(app.building.active)[1] - 250.;
        app.property_apply(&items, Change::BeamLevel(None), widget);
        assert_eq!(
            app.contours[0].placement.beam_z_mm.as_deref(),
            Some(&[z, z][..])
        );
        let beam = &mut app.contours[0];
        beam.change_handle(0, true).unwrap();
        assert_eq!(beam.placement.beam_z_mm.as_deref(), Some(&[z, z, z][..]));
        beam.change_handle(1, false).unwrap();
        beam.placement.beam_z_mm.as_mut().unwrap()[1] += 500.;
        let persisted = serde_json::to_string(beam).unwrap();
        let restored: Contour = serde_json::from_str(&persisted).unwrap();
        assert_eq!(restored, *beam);
        app.property_apply(&items, Change::BeamLevel(Some(LevelAnchor::Bottom)), widget);
        assert_eq!(app.source_beam_path(&app.contours[0])[1][2], z);
        assert!(app.undo_contour_edit());
        assert_eq!(app.source_beam_path(&app.contours[0])[1][2], z + 500.);
    }
    #[test]
    fn load_level_properties_apply_to_mixed_types_and_holes_follow_parent() {
        let mut app = App::new_project();
        app.contours = vec![
            c(1, Kind::LoadArea),
            c(2, Kind::LoadPoint),
            c(3, Kind::LoadHole),
        ];
        app.contours[1].points.truncate(1);
        app.contours[2].parent = Some(1);
        let items = [Item::Contour(1), Item::Contour(2)];
        app.property_apply(
            &items,
            Change::Anchor(0, LevelAnchor::Top),
            egui::Id::unique("load_anchor"),
        );
        app.property_apply(
            &items,
            Change::Offset(0, -125.),
            egui::Id::unique("load_offset"),
        );
        assert!(app
            .contours
            .iter()
            .all(|c| app.source_heights(c) == [2875.]));
        assert_eq!(app.contours[2].placement.slab, LevelRef::default());
        app.undo();
        assert!(app
            .contours
            .iter()
            .all(|c| app.source_heights(c) == [3000.]));
    }

    fn c(id: u64, kind: Kind) -> Contour {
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
            support_open: kind == Kind::Support,
            load: None,
            refinement: None,
            id,
            parent: None,
            kind,
            points: if kind == Kind::Support {
                vec![[0., 0.], [1000., 0.]]
            } else {
                vec![[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]]
            },
            curves: vec![],
        }
    }

    #[test]
    fn floor_replication_dialog_escape_discards_floor_choices_without_editing_project() {
        let mut app = App::new_project();
        app.contours = vec![c(1, Kind::Slab)];
        app.next_id = 2;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.sync_stiffness_sources();
        app.select_only(Some(1));
        app.properties.open = true;
        let before = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let history = app.history.len();
        app.begin_floor_copies(&[Item::Contour(1)]);
        let draft = app.properties.floor_copies.as_mut().unwrap();
        assert_eq!(draft.floors, std::collections::BTreeSet::from([1]));
        draft.floors.insert(2);
        let ctx = egui::Context::default();
        let _ = crate::plan_trace::headless::pass(&ctx, egui::RawInput::default(), |ctx| {
            app.object_properties_window(ctx)
        });
        assert!(app.properties.floor_copies.is_some());
        let _ = crate::plan_trace::headless::pass(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| app.object_properties_window(ctx),
        );
        assert!(app.properties.floor_copies.is_none());
        assert_eq!(serde_json::to_vec(&app.project_snapshot()).unwrap(), before);
        assert_eq!(app.history.len(), history);
        assert_eq!(app.next_id, 2);
    }

    #[test]
    fn mixed_load_mesh_constraint_is_shared_with_the_mesher_and_undoable() {
        use crate::plan_trace::loads::{ForceUnits, LoadData, Magnitude};
        use crate::plan_trace::model::mesh_sources;

        let mut app = App::default();
        app.contours = [
            Kind::LoadPoint,
            Kind::LoadLine,
            Kind::LoadArea,
            Kind::LoadHole,
            Kind::LoadArea,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| {
            let mut contour = c(i as u64 + 1, kind);
            let closed = matches!(kind, Kind::LoadArea | Kind::LoadHole);
            contour.parent = (kind == Kind::LoadHole).then_some(3);
            if !closed {
                contour
                    .points
                    .truncate(if kind == Kind::LoadPoint { 1 } else { 2 });
            }
            contour.load = Some(LoadData {
                direction: Default::default(),
                moment: false,
                additive: false,
                name: String::new(),
                mesh_constraint: kind == Kind::LoadLine,
                case_id: 1,
                magnitude: Magnitude {
                    value: 5.,
                    units: ForceUnits::TonForce,
                },
                closed,
            });
            contour
        })
        .collect();
        let items = [Item::Contour(1), Item::Contour(2), Item::Contour(3)];
        let widget = egui::Id::unique("load_mesh_constraint");
        let mesh_ids = |app: &App| {
            mesh_sources(&app.contours)
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };

        assert_eq!(mesh_ids(&app), vec![2]);
        app.property_apply(&items, Change::LoadMeshConstraint(true), widget);
        assert_eq!(mesh_ids(&app), vec![1, 2, 3, 4]);
        assert!(!app.contours[3].load.as_ref().unwrap().mesh_constraint);
        app.property_apply(&items, Change::LoadMeshConstraint(true), widget);
        app.property_apply(&items, Change::LoadMeshConstraint(false), widget);
        assert!(mesh_ids(&app).is_empty());
        assert_eq!(app.history.len(), 2);
        assert!(app.undo_contour_edit());
        assert_eq!(mesh_ids(&app), vec![1, 2, 3, 4]);
        assert!(app.undo_contour_edit());
        assert_eq!(mesh_ids(&app), vec![2]);
        assert_eq!(app.contours[0].load.as_ref().unwrap().magnitude.value, 5.);
    }

    #[test]
    fn batch_thickness_preserves_independent_materials_and_undo() {
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Slab), c(2, Kind::Support)];
        app.sync_stiffness_sources();
        let alternate = app.stiffnesses.add_material(None);
        app.stiffnesses.contour_materials.insert(2, alternate);
        let before = app.stiffnesses.contour_materials.clone();
        let items = [Item::Contour(1), Item::Contour(2)];
        app.property_apply(
            &items,
            Change::Thickness(275.),
            egui::Id::unique("common_plate_thickness"),
        );
        assert_eq!(app.stiffnesses.contour_materials, before);
        assert!(app.stiffnesses.assignments.is_empty());
        assert_eq!(app.materials[&1].thickness_mm, 275.);
        assert_eq!(app.support_height.materials[&2].thickness_mm, 275.);
        app.undo();
        assert_eq!(app.support_height.materials[&2].thickness_mm, 200.);
        assert_eq!(app.materials[&1].thickness_mm, 200.);
    }

    #[test]
    fn design_can_change_for_one_plate_without_changing_its_shared_section() {
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Slab), c(2, Kind::Slab)];
        app.sync_stiffness_sources();
        let inherited = app.stiffnesses.design_id(1);
        app.stiffnesses.designs.insert(
            50,
            crate::plan_trace::stiffness::Design {
                name: "Индивидуальный".into(),
                bar: false,
                settings: crate::plan_trace::reinforcement::Settings {
                    shell: crate::plan_trace::reinforcement::ShellSettings {
                        minimum_percent: 0.4,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            },
        );
        app.property_apply(
            &[Item::Contour(1)],
            Change::Design(50),
            egui::Id::unique("design"),
        );
        assert_eq!(
            app.stiffnesses.plate_thickness_mm[&1],
            app.stiffnesses.plate_thickness_mm[&2]
        );
        assert_eq!(app.stiffnesses.design_id(1), Some(50));
        assert_eq!(app.stiffnesses.design_id(2), inherited);
        assert_eq!(
            app.stiffnesses
                .resolved_entry(1)
                .unwrap()
                .reinforcement
                .minimum_percent,
            0.4
        );
        let snapshot = app.stiffnesses.snapshot(&app.contours);
        let saved = serde_json::to_vec(&snapshot).unwrap();
        let restored: crate::plan_trace::stiffness::Library =
            serde_json::from_slice(&saved).unwrap();
        assert_eq!(restored.design_id(1), Some(50));
        app.undo();
        assert_eq!(app.stiffnesses.design_id(1), inherited);
    }

    #[test]
    fn quantities_use_holes_actual_wall_height_and_assigned_thickness() {
        let mut app = App::default();
        let slab = c(1, Kind::Slab);
        let mut hole = c(2, Kind::Hole);
        hole.parent = Some(1);
        hole.points = vec![[250., 250.], [750., 250.], [750., 750.], [250., 750.]];
        let mut wall = c(3, Kind::Support);
        wall.placement.bottom.offset_mm = 200.;
        wall.placement.top.offset_mm = -300.;
        app.contours = vec![slab, hole, wall];
        app.building.enabled = true;
        app.sync_stiffness_sources();
        let q = app.property_quantities(&app.contours[0]).unwrap();
        assert!((q.area_m2 - 0.75).abs() < 1e-10);
        assert!((q.length_m - 6.).abs() < 1e-10);
        assert!((q.volume_m3 - 0.15).abs() < 1e-10);
        let q = app.property_quantities(&app.contours[2]).unwrap();
        assert_eq!(q.height_mm, Some(2500.));
        assert_eq!(q.length_m, 1.);
        assert!((q.area_m2 - 2.5).abs() < 1e-10);
        assert!((q.volume_m3 - 0.5).abs() < 1e-10);
    }
    #[test]
    fn common_edit_floor_stiffness_and_levels_are_atomic_and_undoable() {
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Slab), c(2, Kind::Slab), c(3, Kind::Support)];
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.sync_stiffness_sources();
        let items = [Item::Contour(1), Item::Contour(2)];
        app.property_apply(
            &items,
            Change::Name("Перекрытие".into()),
            egui::Id::unique(1),
        );
        assert!(app.contours[..2].iter().all(|c| c.name == "Перекрытие"));
        app.property_apply(&items, Change::Floor(2), egui::Id::unique(2));
        assert_eq!(app.building.owner(1), 2);
        app.property_apply(
            &items,
            Change::Anchor(0, LevelAnchor::Top),
            egui::Id::unique(3),
        );
        app.property_apply(&items, Change::Offset(0, -200.), egui::Id::unique(4));
        assert_eq!(app.source_heights(&app.contours[0]), vec![5800.]);
        app.press_undo_after_control_release();
        assert_eq!(app.source_heights(&app.contours[0]), vec![6000.]);
        app.undo();
        app.undo();
        assert_eq!(app.building.owner(1), 1);
        app.undo();
        assert!(app.contours[0].name.is_empty());
        app.property_apply(&items, Change::Thickness(350.), egui::Id::unique(5));
        assert_eq!(app.materials[&1].thickness_mm, 350.);
        app.undo();
        assert_eq!(app.materials[&1].thickness_mm, 200.);
        app.input_locked = true;
        app.property_apply(&items, Change::Offset(0, 100.), egui::Id::unique(6));
        assert_eq!(app.contours[0].placement.slab.offset_mm, 0.);
    }

    #[test]
    fn undo_wall_bottom_and_top_offsets_in_separate_steps() {
        let mut app = App::default();
        app.building.enabled = true;
        app.contours.push(c(1, Kind::Support));
        let original = app.source_heights(&app.contours[0]);
        let wall = [Item::Contour(1)];
        app.property_apply(&wall, Change::Offset(1, 100.), egui::Id::unique("bottom"));
        app.property_apply(&wall, Change::Offset(2, -300.), egui::Id::unique("top"));
        app.property_apply(&wall, Change::Offset(1, 100.), egui::Id::unique("bottom"));
        assert_eq!(app.history.len(), 2);
        assert_eq!(
            app.source_heights(&app.contours[0]),
            [original[0] + 100., original[1] - 300.]
        );
        app.press_undo_after_control_release();
        assert_eq!(
            app.source_heights(&app.contours[0]),
            [original[0] + 100., original[1]]
        );
        app.press_undo_after_control_release();
        assert_eq!(app.source_heights(&app.contours[0]), original);
    }

    #[test]
    fn movement_lock_is_persisted_undoable_and_leaves_calculation_inputs_intact() {
        let mut app = App::default();
        app.building.enabled = true;
        app.contours.push(c(1, Kind::Slab));
        let before = app.contours.clone();
        let key = app.analysis_key();
        let slab = [Item::Contour(1)];
        app.property_apply(&slab, Change::MovementLock(true), egui::Id::unique("lock"));
        assert!(app.contours[0].placement.movement_locked);
        assert!(model::same_mesh_input(&before, &app.contours));
        assert!(app.analysis_key() == key);
        let json = serde_json::to_value(&app.contours[0]).unwrap();
        let decoded: Contour = serde_json::from_value(json).unwrap();
        assert!(decoded.placement.movement_locked);

        app.property_apply(&slab, Change::Offset(0, 500.), egui::Id::unique("level"));
        app.change_vertex(1, 0, true);
        assert_eq!(app.contours[0], decoded);
        assert_eq!(app.history.len(), 1);

        app.press_undo_after_control_release();
        assert_eq!(app.contours, before);
    }

    #[test]
    fn pdf_transparency_is_grouped_saved_and_undoable_without_rebuilding_the_mesh() {
        use crate::plan_trace::underlay::{Data, Underlay};
        let mut app = App::default();
        app.contours = vec![c(1, Kind::Slab)];
        app.fe_mesh = Some(crate::plan_trace::meshing::generate(&app.contours, 500.).unwrap());
        app.underlays = (1..=2)
            .map(|id| Underlay {
                id,
                name: format!("{id}.pdf"),
                visible: true,
                transparency: 0.1 * id as f32,
                origin: [0., 0.],
                scale: 1.,
                scale_y: None,
                angle_rad: 0.,
                data: Data::Pdf {
                    width: 1,
                    height: 1,
                    rgba: vec![255; 4],
                    size_mm: [210., 297.],
                    page: 1,
                    source: None,
                },
            })
            .collect();
        let items = [Item::Underlay(1), Item::Underlay(2)];
        let generation = app.mesh_generation;
        app.property_apply(
            &items,
            Change::UnderlayOffset(750.),
            egui::Id::unique("underlay_z"),
        );
        assert_eq!(app.underlay_z(1), 750.);
        assert_eq!(app.underlay_z(2), 750.);
        assert!(app.fe_mesh.is_some());
        app.undo();
        assert_eq!(app.underlay_z(1), 0.);
        assert_eq!(app.underlay_z(2), 0.);
        assert!(app.fe_mesh.is_some());
        let pixels = if let Data::Pdf { rgba, .. } = &app.underlays[0].data {
            rgba.as_ptr()
        } else {
            unreachable!()
        };
        for value in [0.4, 0.65] {
            app.property_apply(
                &items,
                Change::UnderlayTransparency(value),
                egui::Id::unique("pdf_alpha"),
            );
        }
        assert_eq!(app.history.len(), 1);
        assert!(app.underlays.iter().all(|u| u.transparency == 0.65));
        assert_eq!(app.mesh_generation, generation);
        assert!(app.fe_mesh.is_some());
        if let Data::Pdf { rgba, .. } = &app.underlays[0].data {
            assert_eq!(rgba.as_ptr(), pixels);
        }
        let data = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&data).unwrap(),
                "pdf-alpha.slab.zip".into(),
            )
            .unwrap();
        assert!(restored.underlays.iter().all(|u| u.transparency == 0.65));
        app.property_apply(
            &items,
            Change::UnderlayTransparency(f32::NAN),
            egui::Id::unique("invalid_alpha"),
        );
        assert_eq!(app.history.len(), 1);
        app.undo();
        assert_eq!(app.underlays[0].transparency, 0.1);
        assert_eq!(app.underlays[1].transparency, 0.2);
        assert_eq!(app.mesh_generation, generation);
        assert!(app.fe_mesh.is_some());
    }
    #[test]
    fn mixed_underlay_properties_are_atomic_and_undo_preserves_mesh() {
        let mut app = App::default();
        app.contours.push(c(1, Kind::Slab));
        app.fe_mesh = Some(crate::plan_trace::meshing::generate(&app.contours, 500.).unwrap());
        let make_underlay = |id, origin, scale, data| {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": "",
                "visible": true,
                "origin": origin,
                "scale": scale,
                "data": data,
            }))
            .unwrap()
        };
        app.underlays = vec![
            make_underlay(
                1,
                [20., 50.],
                2.,
                serde_json::json!({"Pdf": {
                    "width": 1, "height": 1, "rgba": [0, 0, 0, 255],
                    "size_mm": [100., 150.], "page": 1
                }}),
            ),
            make_underlay(
                2,
                [100., 200.],
                4.,
                serde_json::json!({"Dxf": crate::plan_trace::import::Drawing {
                    nodes: vec![[10., 0.]],
                    ..Default::default()
                }}),
            ),
        ];
        app.sync_underlays();
        let items = [Item::Underlay(1), Item::Underlay(2)];
        let scale_widget = egui::Id::unique("scale_x");
        for scale in [2.5, 3.] {
            app.property_apply(
                &items,
                Change::UnderlayTransform(UnderlayProperty::Scale(0), scale),
                scale_widget,
            );
        }
        assert_eq!(app.history.len(), 1);
        assert_eq!(app.underlays[0].transform().scale, [3., 2.]);
        assert_eq!(app.underlays[1].transform().scale, [3., 4.]);
        app.property_apply(
            &items,
            Change::UnderlayTransform(UnderlayProperty::Scale(1), 0.),
            egui::Id::unique("scale_y"),
        );
        assert_eq!(app.history.len(), 1);
        assert_eq!(app.underlays[1].transform().scale, [3., 4.]);
        app.property_apply(
            &items,
            Change::UnderlayTransform(UnderlayProperty::Rotation, 90.),
            egui::Id::unique("angle"),
        );
        assert!((app.underlays[0].transform().angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let [x, y] = app.drawing.as_ref().unwrap().nodes[0];
        assert!((x - 100.).abs() < 1e-12);
        assert!((y - 230.).abs() < 1e-12);
        assert!(app.fe_mesh.is_some());
        app.underlays_locked = true;
        app.undo();
        assert_eq!(app.history.len(), 2);
        app.underlays_locked = false;
        app.undo();
        assert_eq!(app.underlays[0].transform().angle, 0.);
        assert_eq!(app.drawing.as_ref().unwrap().nodes[0], [130., 200.]);
        app.undo();
        assert_eq!(app.underlays[0].transform().scale, [2., 2.]);
        assert_eq!(app.underlays[1].transform().scale, [4., 4.]);
        assert_eq!(app.drawing.as_ref().unwrap().nodes[0], [140., 200.]);
        assert!(app.fe_mesh.is_some());
    }
}
