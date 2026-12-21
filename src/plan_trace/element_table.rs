//! Project elements use the same controlled grid as the load editor.
//! Row identity is always a contour ID, independent of filters and display order.
#[cfg(test)]
use super::Tool;
use super::{
    egui, family, level_ref_read, model, App, BTreeMap, BTreeSet, Change, Contour, Family, Item,
    Kind, LevelAnchor,
};
use rconcrete_egui_data_editor::{
    controlled::{
        Batch, Cell, CellKey, Column, ColumnId, ControlledEditor, DataSource, Direction as Order,
        Request, RowId, View,
    },
    ColumnType, RowAction,
};
use serde::{Deserialize, Serialize};

const TABS: &[(Kind, &str)] = &[
    (Kind::Slab, "Плиты"),
    (Kind::Support, "Стены"),
    (Kind::Column, "Колонны"),
    (Kind::Beam, "Балки"),
    (Kind::Hole, "Отверстия плит"),
    (Kind::WallOpening, "Проёмы стен"),
    (Kind::Space, "Пространства"),
    (Kind::PointRestraint, "Точечные опоры"),
    (Kind::Restraint, "Линейные опоры"),
    (Kind::Foundation, "Основания"),
    (Kind::RigidLink, "АЖТ"),
    (Kind::MeshRegion, "Области КЭ"),
    (Kind::Triangulation, "Ограничения сетки"),
    (Kind::Punching, "Области суммирования"),
    (Kind::Axis, "Оси"),
    (Kind::Auxiliary, "Вспомогательные линии"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Field {
    Id,
    Name,
    Floor,
    Material,
    Section,
    Design,
    Thickness,
    Physical,
    Shift,
    RigidZ,
    Level,
    Offset,
    Bottom,
    BottomOffset,
    Top,
    TopOffset,
    X,
    Y,
    Angle,
    Subdivide,
    Step,
    Effective,
    Lock,
    Wind,
    WallRigid,
    Cut,
    Ignore,
    Parent,
    OpeningBase,
    OpeningHeight,
    Width,
    Extension,
    RigidY,
    RodZ,
    RegionStep,
}
use Field::*;

impl Field {
    fn label(self) -> &'static str {
        match self {
            Id => "№",
            Name => "Имя",
            Floor => "Этаж",
            Material => "Материал",
            Section => "Сечение",
            Design => "Конструирование",
            Thickness => "Толщина, мм",
            Physical => "Привязка физики",
            Shift => "Смещение физики, мм",
            RigidZ => "Жёсткая вставка Z, мм",
            Level => "Уровень",
            Offset => "Смещение, мм",
            Bottom => "Привязка низа",
            BottomOffset => "Смещение низа, мм",
            Top => "Привязка верха",
            TopOffset => "Смещение верха, мм",
            X => "X, мм",
            Y => "Y, мм",
            Angle => "Угол, °",
            Subdivide => "Разбивать на КЭ",
            Step | RegionStep => "Размер КЭ, мм",
            Effective => "Расчётная длина",
            Lock => "Блок. перемещения",
            Wind => "Воспринимает ветер",
            WallRigid => "АЖТ стены",
            Cut => "Вычитать из плит",
            Ignore => "Игнорировать",
            Parent => "Родитель №",
            OpeningBase => "Низ проёма, мм",
            OpeningHeight => "Высота проёма, мм",
            Width => "Ширина, px",
            Extension => "Продление, мм",
            RigidY => "Жёсткая вставка Y, мм",
            RodZ => "Жёсткая вставка Z, мм",
        }
    }
    fn numeric(self) -> bool {
        matches!(
            self,
            Id | Thickness
                | Shift
                | RigidZ
                | Offset
                | BottomOffset
                | TopOffset
                | X
                | Y
                | Angle
                | Step
                | RegionStep
                | Parent
                | OpeningBase
                | OpeningHeight
                | Width
                | Extension
                | RigidY
                | RodZ
        )
    }
    fn checkbox(self) -> bool {
        matches!(
            self,
            Subdivide | Effective | Lock | Wind | WallRigid | Cut | Ignore
        )
    }
    fn moves(self) -> bool {
        matches!(
            self,
            Floor
                | RigidZ
                | Level
                | Offset
                | Bottom
                | Top
                | BottomOffset
                | TopOffset
                | X
                | Y
                | Angle
                | OpeningBase
                | OpeningHeight
                | RigidY
                | RodZ
        )
    }
    fn column(self, index: usize) -> Column {
        let kind = if self.numeric() {
            ColumnType::Number
        } else if self.checkbox() {
            ColumnType::Checkbox
        } else if self == Name {
            ColumnType::Text
        } else {
            ColumnType::Select(vec![])
        };
        let mut c = Column::new(ColumnId(index as u64), self.label(), kind);
        c.settings.width = match self {
            Id => 68.,
            Name | Material | Section | Design => 190.,
            Floor => 118.,
            X | Y | Angle => 104.,
            _ => (self.label().chars().count() as f32 * 7.5 + 32.).max(135.),
        };
        c.settings.read_only = matches!(self, Id | Parent);
        c.settings.required = self != Name;
        if self == Name {
            c.settings.max_length = Some(256);
        }
        c
    }
    fn choices(self, app: &App, kind: Kind) -> Vec<(String, String)> {
        let lib = &app.stiffnesses;
        let labels = |items: &[&str]| {
            items
                .iter()
                .enumerate()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect::<Vec<_>>()
        };
        match self {
            Floor => app
                .building
                .floors
                .iter()
                .map(|f| (f.id.to_string(), f.name.clone()))
                .collect(),
            Material => lib
                .elastic
                .iter()
                .map(|(id, m)| (id.to_string(), m.name.clone()))
                .collect(),
            Section => lib
                .entries
                .iter()
                .filter(|(_, e)| {
                    Some(e.family.section_family()) == family(kind).map(Family::section_family)
                })
                .map(|(id, e)| (id.to_string(), e.name.clone()))
                .collect(),
            Design => lib
                .designs
                .iter()
                .filter(|(_, d)| d.bar == matches!(kind, Kind::Beam | Kind::Column))
                .map(|(id, d)| (id.to_string(), d.name.clone()))
                .collect(),
            Physical if kind == Kind::Support => {
                labels(&["По центру", "По внешней", "По внутренней"])
            }
            Physical => labels(&["По центру", "По верхней", "По нижней"]),
            Level | Bottom | Top => {
                labels(&[LevelAnchor::Bottom.label(), LevelAnchor::Top.label()])
            }
            _ => vec![],
        }
    }
    fn value(self, app: &App, c: &Contour) -> String {
        let p = &c.placement;
        let lib = &app.stiffnesses;
        let id = |v: Option<u64>| v.map(|id| id.to_string()).unwrap_or_default();
        match self {
            Id => c.id.to_string(),
            Name => c.display_name(),
            Floor => app.building.owner(c.id).to_string(),
            Material => id(lib.material_id(c.id)),
            Section => id(lib.assignments.get(&c.id).copied()),
            Design => id(lib.design_id(c.id)),
            Thickness => lib
                .plate_thickness_mm
                .get(&c.id)
                .map(|v| v.to_string())
                .unwrap_or_default(),
            Physical => match p.physical_anchor {
                model::PhysicalAnchor::Center => "0",
                model::PhysicalAnchor::PositiveFace => "1",
                model::PhysicalAnchor::NegativeFace => "2",
            }
            .into(),
            Shift => p.physical_offset_mm.to_string(),
            RigidZ => p.slab_rigid_z_mm.to_string(),
            RigidY => p.rigid_yz_mm[0].to_string(),
            RodZ => p.rigid_yz_mm[1].to_string(),
            Level | Bottom | Top => {
                if c.is_free_beam() {
                    String::new()
                } else {
                    usize::from(level_ref_read(c, self.slot()).anchor == LevelAnchor::Top)
                        .to_string()
                }
            }
            Offset | BottomOffset | TopOffset => {
                if c.is_free_beam() {
                    String::new()
                } else {
                    level_ref_read(c, self.slot()).offset_mm.to_string()
                }
            }
            X | Y => c
                .points
                .first()
                .map(|xy| xy[usize::from(self == Y)].to_string())
                .unwrap_or_default(),
            Angle => c.column_angle.to_degrees().to_string(),
            Subdivide => p.column_subdivide.to_string(),
            Step => c.mesh_size_mm.to_string(),
            RegionStep => c
                .refinement
                .as_ref()
                .map(|region| region.size.to_string())
                .unwrap_or_default(),
            Effective => c.calculate_effective_length.to_string(),
            Lock => p.movement_locked.to_string(),
            Wind => p.receives_wind.to_string(),
            WallRigid => p.wall_rigid_zones.to_string(),
            Cut => p.cut_other_slabs.to_string(),
            Ignore => p.ignore_opening.to_string(),
            Parent => id(c.parent),
            OpeningBase => p.wall_opening_bottom_mm.to_string(),
            OpeningHeight => p.wall_opening_height_mm.to_string(),
            Width => c
                .auxiliary_style
                .as_ref()
                .map_or(2., |s| s.width)
                .to_string(),
            Extension => p.axis_extension_mm.to_string(),
        }
    }
    fn slot(self) -> usize {
        match self {
            Bottom | BottomOffset => 1,
            Top | TopOffset => 2,
            _ => 0,
        }
    }
    fn change(self, raw: &str) -> Result<Change, &'static str> {
        let id = || {
            raw.parse::<u64>()
                .map_err(|_| "Выберите значение из списка")
        };
        let flag = || raw.parse::<bool>().map_err(|_| "Укажите состояние флажка");
        let number = |min: f64, max: f64| {
            mini_fem::numeric::parse(raw)
                .filter(|x| (min..=max).contains(x))
                .ok_or("Недопустимое число или значение вне диапазона")
        };
        let offset = || number(-1e6, 1e6);
        Ok(match self {
            Name if raw.chars().count() <= 256 => Change::Name(raw.to_string()),
            Floor => Change::Floor(id()?),
            Material => Change::Material(id()?),
            Section => Change::Stiffness(id()?),
            Design => Change::Design(id()?),
            Thickness => Change::Thickness(number(f64::MIN_POSITIVE, 1e6)?),
            Physical => Change::PhysicalAnchor(match raw {
                "0" => model::PhysicalAnchor::Center,
                "1" => model::PhysicalAnchor::PositiveFace,
                "2" => model::PhysicalAnchor::NegativeFace,
                _ => return Err("Недопустимая привязка"),
            }),
            Shift => Change::PhysicalOffset(offset()?),
            RigidZ => Change::SlabRigidZ(offset()?),
            RigidY | RodZ => Change::RigidOffset(usize::from(self == RodZ), offset()?),
            Level | Bottom | Top => Change::Anchor(
                self.slot(),
                if raw == "0" {
                    LevelAnchor::Bottom
                } else {
                    LevelAnchor::Top
                },
            ),
            Offset | BottomOffset | TopOffset => Change::Offset(self.slot(), offset()?),
            X | Y => Change::ColumnCoordinate(usize::from(self == Y), number(-1e12, 1e12)?),
            Angle => Change::ColumnAngle(number(-1e9, 1e9)?.to_radians()),
            Subdivide => Change::ColumnSubdivide(flag()?),
            RegionStep => Change::RegionSize(
                number(100., 1e6).map_err(|_| "Размер КЭ области от 100 до 1 000 000 мм")?,
            ),
            Step => {
                let h = number(0., 1e6)?;
                if h > 0. && h < 100. {
                    return Err("Размер КЭ — 0 или от 100 мм");
                }
                Change::MeshSize(h)
            }
            Effective => Change::EffectiveLength(flag()?),
            Lock => Change::MovementLock(flag()?),
            Wind => Change::ReceivesWind(flag()?),
            WallRigid => Change::WallRigidZones(flag()?),
            Cut => Change::CutOtherSlabs(flag()?),
            Ignore => Change::IgnoreOpening(flag()?),
            Width => Change::AuxiliaryWidth(number(0.1, 20.)? as f32),
            Extension => Change::AxisExtension(number(0., 1e6)?),
            OpeningBase => Change::WallOpeningBottom(number(0., 1e6)?),
            OpeningHeight => Change::WallOpeningHeight(number(f64::MIN_POSITIVE, 1e6)?),
            _ => return Err("Значение недоступно для изменения"),
        })
    }
}

fn fields(kind: Kind) -> Vec<Field> {
    let mut fields = vec![Id, Name];
    if kind != Kind::Axis {
        fields.push(Floor);
    }
    if family(kind).is_some() {
        fields.extend([
            Material,
            if matches!(kind, Kind::Slab | Kind::Support) {
                Thickness
            } else {
                Section
            },
            Design,
        ]);
    }
    let extra: &[Field] = match kind {
        Kind::Slab => &[Physical, Shift, Level, Offset, RigidZ, Step, Cut, Wind],
        Kind::Support => &[
            Physical,
            Shift,
            Bottom,
            BottomOffset,
            Top,
            TopOffset,
            Step,
            Effective,
            WallRigid,
        ],
        Kind::Column => &[
            X,
            Y,
            Angle,
            Bottom,
            BottomOffset,
            Top,
            TopOffset,
            Subdivide,
            Step,
            Effective,
            RigidY,
            RodZ,
        ],
        Kind::Beam => &[Level, Offset, Step, RigidY, RodZ],
        Kind::Hole => &[Parent, Ignore],
        Kind::MeshRegion => &[Parent, RegionStep],
        Kind::WallOpening => &[Parent, OpeningBase, OpeningHeight],
        Kind::RigidLink => &[Bottom, BottomOffset, Top, TopOffset],
        Kind::Foundation | Kind::PointRestraint | Kind::Restraint => &[Level, Offset],
        Kind::Auxiliary => &[Width],
        Kind::Axis => &[Width, Extension],
        _ => &[],
    };
    fields.extend_from_slice(extra);
    fields.push(Lock);
    fields
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum Op {
    Contains,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}
impl Op {
    fn label(self) -> &'static str {
        match self {
            Self::Contains => "содержит",
            Self::Eq => "=",
            Self::Ne => "≠",
            Self::Lt => "<",
            Self::Le => "≤",
            Self::Gt => ">",
            Self::Ge => "≥",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::plan_trace::app) struct Filter {
    kind: Kind,
    field: Field,
    enabled: bool,
    op: Op,
    value: String,
}
impl Filter {
    fn matches(&self, text: &str) -> bool {
        if !self.enabled || self.value.is_empty() {
            return true;
        }
        if self.op == Op::Contains {
            if self.field.numeric() {
                return text.replace(',', ".").contains(&self.value.replace(',', "."));
            }
            return text.to_lowercase().contains(&self.value.to_lowercase());
        }
        let ordering = if self.field.numeric() {
            let parse = mini_fem::numeric::parse;
            let (Some(a), Some(b)) = (parse(text), parse(&self.value)) else {
                return false;
            };
            a.partial_cmp(&b).unwrap()
        } else {
            text.to_lowercase().cmp(&self.value.to_lowercase())
        };
        match self.op {
            Op::Eq => ordering.is_eq(),
            Op::Ne => !ordering.is_eq(),
            Op::Lt => ordering.is_lt(),
            Op::Le => !ordering.is_gt(),
            Op::Gt => ordering.is_gt(),
            Op::Ge => !ordering.is_lt(),
            Op::Contains => unreachable!(),
        }
    }
}
#[derive(Default)]
pub(in crate::plan_trace::app) struct State {
    pub(in crate::plan_trace::app) open: bool,
    pub(in crate::plan_trace::app) keyboard: bool,
    pub(in crate::plan_trace::app) filters: Vec<Filter>,
    tab: usize,
    pages: BTreeMap<usize, ControlledEditor>,
    redo: Vec<(usize, Kind, Batch)>,
}

struct Source<'a> {
    app: &'a App,
    kind: Kind,
    fields: Vec<Field>,
    choices: Vec<Vec<(String, String)>>,
    rows: BTreeMap<RowId, &'a Contour>,
    locked: BTreeSet<u64>,
    protected: BTreeSet<u64>,
}
impl<'a> Source<'a> {
    fn new(app: &'a App, kind: Kind) -> Self {
        let fields = fields(kind);
        let choices = fields.iter().map(|f| f.choices(app, kind)).collect();
        let rows = app
            .contours
            .iter()
            .filter(|c| c.kind == kind)
            .map(|c| (RowId(c.id), c))
            .collect();
        let mut locked = app.movement_locked_contours();
        let groups = app
            .contours
            .iter()
            .filter(|c| locked.contains(&c.id))
            .filter_map(|c| c.placement.floor_group)
            .collect::<BTreeSet<_>>();
        locked.extend(
            app.contours
                .iter()
                .filter(|c| c.placement.floor_group.is_some_and(|g| groups.contains(&g)))
                .map(|c| c.id),
        );
        let protected = app
            .contours
            .iter()
            .filter(|c| app.is_kind_locked(c.kind) || app.generator_readonly(c.id))
            .filter_map(|c| c.parent)
            .collect();
        Self {
            app,
            kind,
            fields,
            choices,
            rows,
            locked,
            protected,
        }
    }
    fn visible(&self, filters: &[Filter], editor: &ControlledEditor) -> Vec<RowId> {
        let filters = filters
            .iter()
            .filter(|f| {
                f.kind == self.kind
                    && f.enabled
                    && !f.value.is_empty()
                    && self.fields.contains(&f.field)
            })
            .collect::<Vec<_>>();
        let mut ids = self
            .rows
            .iter()
            .filter(|(_, c)| {
                filters
                    .iter()
                    .all(|f| f.matches(&f.field.value(self.app, c)))
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        if let Some((col, order)) = editor.view.sort {
            let i = col.0 as usize;
            if let Some(&f) = self.fields.get(i) {
                if f.numeric() {
                    let values = ids
                        .iter()
                        .map(|id| {
                            (
                                *id,
                                mini_fem::numeric::parse(&f.value(self.app, self.rows[id]))
                                    .unwrap_or_default(),
                            )
                        })
                        .collect::<BTreeMap<_, _>>();
                    ids.sort_by(|a, b| values[a].total_cmp(&values[b]));
                } else {
                    ids.sort_by_cached_key(|id| {
                        let v = f.value(self.app, self.rows[id]);
                        self.choices[i]
                            .iter()
                            .find(|(key, _)| *key == v)
                            .map_or(v.as_str(), |(_, name)| name.as_str())
                            .to_lowercase()
                    });
                }
                if order == Order::Descending {
                    ids.reverse();
                }
            }
        }
        ids
    }
    fn filters(&self, ui: &mut egui::Ui, filters: &mut Vec<Filter>) {
        ui.menu_button("+ Фильтр", |ui| {
            for &field in &self.fields {
                if ui.button(field.label()).clicked() {
                    filters.push(Filter {
                        kind: self.kind,
                        field,
                        enabled: true,
                        op: if field == Name { Op::Contains } else { Op::Eq },
                        value: String::new(),
                    });
                    ui.close();
                }
            }
        });
        let mut remove = None;
        for (index, f) in filters
            .iter_mut()
            .enumerate()
            .filter(|(_, f)| f.kind == self.kind)
        {
            let Some(col) = self.fields.iter().position(|&field| field == f.field) else {
                continue;
            };
            ui.push_id(index, |ui| {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut f.enabled, f.field.label());
                        let ops: &[Op] = if f.field.numeric() {
                            &[Op::Eq, Op::Ne, Op::Lt, Op::Le, Op::Gt, Op::Ge]
                        } else if f.field == Name {
                            &[Op::Contains, Op::Eq, Op::Ne]
                        } else {
                            &[Op::Eq, Op::Ne]
                        };
                        egui::ComboBox::from_id_salt("op")
                            .width(if f.field == Name { 94. } else { 49. })
                            .selected_text(f.op.label())
                            .show_ui(ui, |ui| {
                                for &op in ops {
                                    ui.selectable_value(&mut f.op, op, op.label());
                                }
                            });
                        if f.field.numeric() || f.field == Name {
                            let response = ui.add(
                                egui::TextEdit::singleline(&mut f.value)
                                    .desired_width(100.)
                                    .hint_text("Значение"),
                            );
                            if response.changed() && f.field.numeric() && f.value.contains(',') {
                                f.value = f.value.replace(',', ".");
                            }
                        } else {
                            let bools =
                                vec![("true".into(), "Да".into()), ("false".into(), "Нет".into())];
                            let choices = if f.field.checkbox() {
                                &bools
                            } else {
                                &self.choices[col]
                            };
                            let caption = choices.iter().find(|(k, _)| *k == f.value).map_or(
                                if f.value.is_empty() {
                                    "Любое"
                                } else {
                                    "Недоступно"
                                },
                                |(_, s)| s.as_str(),
                            );
                            egui::ComboBox::from_id_salt("value")
                                .width(145.)
                                .selected_text(caption)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(&mut f.value, String::new(), "Любое");
                                    for (key, name) in choices {
                                        ui.selectable_value(&mut f.value, key.clone(), name);
                                    }
                                });
                        }
                        if ui
                            .small_button("×")
                            .on_hover_text("Удалить фильтр")
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    })
                });
            });
        }
        if let Some(i) = remove {
            filters.remove(i);
        }
    }
    fn prepare(&self, ids: &[RowId], batch: &Batch) -> Result<Vec<(Vec<Item>, Change)>, String> {
        if !batch.append.is_empty() {
            return Err("Создайте объект на схеме".into());
        }
        let visible = ids.iter().copied().collect::<BTreeSet<_>>();
        let mut seen = BTreeSet::new();
        let mut linked = BTreeMap::new();
        let mut representatives = BTreeMap::new();
        let mut groups = BTreeMap::new();
        for patch in &batch.changes {
            let k = patch.key;
            let f = *self
                .fields
                .get(k.column.0 as usize)
                .ok_or("Столбец недоступен")?;
            let c = self.rows.get(&k.row).ok_or("Объект удалён")?;
            if !visible.contains(&k.row)
                || !seen.insert((k.row, k.column))
                || !self.row_editable(k.row)
            {
                return Err("Строка скрыта или заблокирована".into());
            }
            let cell = self.cell(k);
            if cell.read_only || cell.value != patch.old {
                return Err(format!(
                    "№ {} · {} — значение изменилось или заблокировано",
                    c.id,
                    f.label()
                ));
            }
            if cell
                .choices
                .as_ref()
                .is_some_and(|opts| !opts.iter().any(|(v, _)| *v == patch.new))
            {
                return Err(format!("{} — выберите значение из списка", f.label()));
            }
            if let Some(group) = c.placement.floor_group {
                if linked
                    .insert((group, k.column), &patch.new)
                    .is_some_and(|old| old != &patch.new)
                {
                    return Err("Связанным экземплярам нельзя задавать разные значения".into());
                }
            }
            if patch.new == patch.old {
                continue;
            }
            let change = f
                .change(&patch.new)
                .map_err(|msg| format!("№ {} · {} — {msg}", c.id, f.label()))?;
            // Merge edits to different columns of linked copies into a single source.
            // The building synchronizer propagates the whole source, not individual fields.
            let target = c
                .placement
                .floor_group
                .map_or(c.id, |group| *representatives.entry(group).or_insert(c.id));
            groups
                .entry((k.column, patch.new.as_str()))
                .or_insert_with(|| (Vec::new(), change))
                .0
                .push(Item::Contour(target));
        }
        Ok(groups.into_values().collect())
    }
}

impl DataSource for Source<'_> {
    fn row_editable(&self, id: RowId) -> bool {
        let Some(c) = self.rows.get(&id) else {
            return false;
        };
        !self.app.input_locked
            && self.app.mesh_job.is_none()
            && self.app.analysis_job.is_none()
            && self.app.alternative_job.is_none()
            && !self.app.is_kind_locked(c.kind)
            && !self.app.generator_readonly(c.id)
            && c.placement.cut_source.is_none()
            && c.placement.rigid_link_targets.is_none()
    }
    fn cell(&self, k: CellKey) -> Cell {
        let c = self.rows[&k.row];
        let i = k.column.0 as usize;
        let f = self.fields[i];
        let mut cell = Cell::new(f.value(self.app, c));
        let free = c.is_free_beam() && matches!(f, Level | Offset);
        cell.read_only = matches!(f, Id | Parent)
            || free
            || (f.moves() && self.locked.contains(&c.id))
            || (f == Floor
                && (!self.app.building.enabled
                    || c.parent.is_some()
                    || c.placement.floor_group.is_some()
                    || self.protected.contains(&c.id)))
            || (!self.app.building.enabled
                && matches!(f, Level | Offset | Bottom | BottomOffset | Top | TopOffset));
        if free {
            cell.display = Some(
                if f == Level {
                    "Свободная"
                } else {
                    "—"
                }
                .into(),
            );
        }
        if !f.numeric() && !f.checkbox() && f != Name && !free {
            cell.choices = Some(self.choices[i].clone());
        }
        if f.numeric() && !matches!(f, Id | Parent) {
            if let Some(v) = mini_fem::numeric::parse(&cell.value) {
                cell.display = Some(self.app.display_text.number(v));
            }
        }
        cell
    }
    fn action_enabled(&self, id: RowId, action: &str) -> bool {
        action == "show"
            || (action == "remove"
                && self.row_editable(id)
                && !self.protected.contains(&id.0)
                && !self.app.object_hidden_without_sections(self.rows[&id]))
    }
    fn paint_action(&self, ui: &egui::Ui, row: RowId, action: &str, r: &egui::Response) -> bool {
        let p = r.rect.center();
        let color = if self.action_enabled(row, action) {
            ui.style().interact(r).fg_stroke.color
        } else {
            ui.visuals().weak_text_color()
        };
        let stroke = egui::Stroke::new(1.6, color);
        if action == "show" {
            ui.painter()
                .arrow(p - egui::vec2(8., 0.), egui::vec2(16., 0.), stroke);
        } else {
            for dy in [-4., 4.] {
                let d = egui::vec2(4., dy);
                ui.painter().line_segment([p - d, p + d], stroke);
            }
        }
        true
    }
}

impl App {
    fn apply_element_batch(
        &mut self,
        kind: Kind,
        ids: &[RowId],
        batch: Batch,
    ) -> Result<(), String> {
        let edits = Source::new(self, kind).prepare(ids, &batch)?;
        if edits.is_empty() {
            return Ok(());
        }
        // Validate all jambs on one proposed geometry before mutating the project.
        let mut proposed = None;
        if kind == Kind::WallOpening {
            let mut after = self.contours.clone();
            for (items, change) in &edits {
                for item in items {
                    let opening = after
                        .iter_mut()
                        .find(|c| c.id == item.id())
                        .ok_or("Проём удалён")?;
                    match change {
                        Change::WallOpeningBottom(x) => {
                            opening.placement.wall_opening_bottom_mm = *x
                        }
                        Change::WallOpeningHeight(x) => {
                            opening.placement.wall_opening_height_mm = *x
                        }
                        _ => continue,
                    }
                }
            }
            if after != self.contours {
                for (a, b) in after.iter().zip(&self.contours) {
                    if a != b {
                        self.validate_wall_opening_ui(a, &after)?;
                    }
                }
                proposed = Some(after);
            }
        }
        let keep_mesh = edits.iter().all(|(_, change)| {
            matches!(
                change,
                Change::Name(_)
                    | Change::MovementLock(_)
                    | Change::Design(_)
                    | Change::EffectiveLength(_)
                    | Change::PhysicalAnchor(_)
                    | Change::PhysicalOffset(_)
                    | Change::ReceivesWind(_)
                    | Change::AuxiliaryWidth(_)
                    | Change::AxisExtension(_)
            )
        });
        let mut snapshot = self.property_snapshot(keep_mesh);
        snapshot.element_edit = Some((kind, batch));
        self.push_property_snapshot(snapshot);
        if let Some(after) = proposed {
            self.contours = after;
        }
        for (items, change) in &edits {
            if !matches!(
                change,
                Change::WallOpeningBottom(_) | Change::WallOpeningHeight(_)
            ) {
                self.write_property_values(items, change);
            }
        }
        self.sync_building_objects();
        self.spatial.cache_reset();
        if !keep_mesh {
            self.sync_stiffness_sources();
            self.clear_mesh();
            self.rebuild_index();
        }
        self.slab_cache = None;
        self.invalidate_scene_buffers();
        Ok(())
    }

    pub(in crate::plan_trace::app) fn element_table_window(&mut self, ctx: &egui::Context) {
        self.element_table.keyboard = false;
        if !self.element_table.open {
            return;
        }
        let mut state = std::mem::take(&mut self.element_table);
        let mut open = true;
        egui::Window::new("Таблица элементов")
            .id(egui::Id::unique("element_table"))
            .default_size([1320., 520.])
            .min_size(egui::vec2(440., 220.))
            .resizable(true)
            .open(&mut open)
            .show(ctx, |ui| {
                let mut counts = [0usize; TABS.len()];
                for c in &self.contours {
                    if let Some(i) = TABS.iter().position(|(k, _)| *k == c.kind) {
                        counts[i] += 1;
                    }
                }
                ui.horizontal_wrapped(|ui| {
                    for (i, (_, label)) in TABS.iter().enumerate() {
                        if i < 4 || counts[i] > 0 || i == state.tab {
                            ui.selectable_value(
                                &mut state.tab,
                                i,
                                format!("{label} ({})", counts[i]),
                            );
                        }
                    }
                });
                ui.separator();
                let tab = state.tab;
                let kind = TABS[tab].0;
                let source = Source::new(self, kind);
                let editor = state.pages.entry(tab).or_default();
                ui.push_id(("element_filters", tab), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(128.)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| source.filters(ui, &mut state.filters));
                        });
                });
                let ids = source.visible(&state.filters, editor);
                let visible = ids.iter().copied().collect::<BTreeSet<_>>();
                editor.marked.retain(|id| visible.contains(id));
                let mut reveal = false;
                let mut properties = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "Показано {} из {} · выделено {}",
                        ids.len(),
                        source.rows.len(),
                        editor.marked.len()
                    ));
                    if ui
                        .add_enabled(
                            !editor.marked.is_empty(),
                            egui::Button::new("Выделить на схеме"),
                        )
                        .clicked()
                    {
                        // Deferred until the immutable view is released.
                        reveal = true;
                    }
                    properties = ui.add_enabled(!editor.marked.is_empty(), egui::Button::new("Свойства"))
                        .on_hover_text("Открыть все свойства отмеченных объектов, доступных для выбора на схеме")
                        .clicked();
                });
                ui.separator();
                editor.show_toolbar = false;
                editor.set_compact(true);
                editor.set_frozen_columns(2);
                editor.options_mut().row_number_width = 0.;
                editor.set_max_height(Some(ui.available_height().max(85.)));
                if editor.actions.is_empty() {
                    for (id, name, hint) in [
                        ("remove", "Удалить", "Удалить объект"),
                        ("show", "На схеме", "Выделить на схеме"),
                    ] {
                        let mut action = RowAction::new(id, name);
                        action.tooltip = hint.into();
                        action.width = 74.;
                        editor.actions.push(action);
                    }
                }
                let cols = source
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| f.column(i))
                    .collect::<Vec<_>>();
                let out = editor.show(
                    ui,
                    ("fem_elements", tab),
                    View {
                        rows: &ids,
                        columns: &cols,
                        source: &source,
                    },
                );
                state.keyboard = out.owns_keyboard;
                drop(source);
                if reveal || properties {
                    self.select_contour_tree(
                        ids.iter()
                            .filter(|id| editor.marked.contains(id))
                            .map(|id| id.0)
                            .collect(),
                    );
                    if properties && ids.iter().any(|id|editor.marked.contains(id) && self.is_selected(id.0)) {
                        self.open_properties_window();
                    }
                }
                for req in out.requests {
                    match req {
                        Request::Sort(col, order) => editor.view.sort = order.map(|o| (col, o)),
                        Request::Edit(batch) => {
                            if let Err(msg) = self.apply_element_batch(kind, &ids, batch) {
                                editor.reject(msg);
                            } else {
                                state.redo.clear();
                            }
                        }
                        Request::Action { row, id, .. } => {
                            if !visible.contains(&row)
                                || !Source::new(self, kind).action_enabled(row, &id)
                            {
                                continue;
                            }
                            self.select_contour_tree(vec![row.0]);
                            if id == "remove" && self.is_selected(row.0) {
                                self.remove();
                                editor.marked.remove(&row);
                                state.redo.clear();
                            }
                        }
                        Request::Undo
                            if !self.input_locked
                                && self.mesh_job.is_none()
                                && self.analysis_job.is_none()
                                && self.alternative_job.is_none() =>
                        {
                            let last = self
                                .history
                                .len()
                                .checked_sub(1)
                                .and_then(|i| self.properties.undo.get(&i))
                                .and_then(|s| s.element_edit.clone());
                            if let Some((k, batch)) = last {
                                if self.undo_contour_edit() {
                                    state.redo.push((self.history.len(), k, batch));
                                }
                            } else {
                                self.undo();
                                state.redo.clear();
                            }
                        }
                        Request::Redo => {
                            if let Some((index, k, batch)) = state.redo.last() {
                                if *index != self.history.len() {
                                    state.redo.clear();
                                } else if *k != kind {
                                    editor.reject("Откройте вкладку отменённой правки");
                                } else if let Err(msg) =
                                    self.apply_element_batch(kind, &ids, batch.clone())
                                {
                                    editor.reject(msg);
                                } else {
                                    state.redo.pop();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
        state.open = open;
        state.keyboard &= open;
        self.element_table = state;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plates() -> App {
        let mut app = App::new_project();
        for x in [0., 5000., 10000.] {
            app.begin(Kind::Slab);
            app.choose_tool(Tool::Rectangle);
            app.sketch_click([x, 0.], false);
            app.sketch_click([x + 4000., 4000.], false);
        }
        app.sync_building_objects();
        app.sync_stiffness_sources();
        for (c, name) in app
            .contours
            .iter_mut()
            .zip(["Плита А", "Стилобат", "Плита Б"])
        {
            c.name = name.into();
        }
        app
    }

    #[test]
    fn window_draws_filtered_rows_and_keeps_the_source_intact() {
        let mut app = plates();
        let original = app.contours.clone();
        app.element_table.open = true;
        app.element_table.filters.push(Filter {
            kind: Kind::Slab,
            field: Name,
            enabled: true,
            op: Op::Contains,
            value: "плита".into(),
        });
        let ctx = egui::Context::default();
        for _ in 0..4 {
            let out = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1700., 950.),
                    )),
                    ..Default::default()
                },
                |ui| app.element_table_window(ui.ctx()),
            );
            let has = |s: &str| {
                out.shapes.iter().any(
                    |shape| matches!(&shape.shape,egui::Shape::Text(t) if t.galley.job.text==s),
                )
            };
            if has("Плита А") && has("Плита Б") {
                assert!(!has("Стилобат"));
                assert_eq!(app.contours, original);
                return;
            }
        }
        panic!("Filtered plate rows were not drawn");
    }

    #[test]
    fn filtered_batch_targets_visible_ids_and_rolls_back_as_one_edit() {
        let mut app = plates();
        let grid = ControlledEditor::default();
        let src = Source::new(&app, Kind::Slab);
        let filters = [Filter {
            kind: Kind::Slab,
            field: Name,
            enabled: true,
            op: Op::Contains,
            value: "плита".into(),
        }];
        let mut ids = src.visible(&filters, &grid);
        assert_eq!(ids.len(), 2);
        ids.reverse();
        let cols = src
            .fields
            .iter()
            .enumerate()
            .map(|(i, f)| f.column(i))
            .collect::<Vec<_>>();
        let column = ColumnId(src.fields.iter().position(|&f| f == Thickness).unwrap() as u64);
        let edit = grid
            .paste(
                &View {
                    rows: &ids,
                    columns: &cols,
                    source: &src,
                },
                CellKey {
                    row: ids[0],
                    column,
                },
                "275\n350",
            )
            .unwrap();
        let old = app.stiffnesses.plate_thickness_mm.clone();
        let mut invalid = edit.clone();
        invalid.changes.last_mut().unwrap().new = "-1".into();
        assert!(app.apply_element_batch(Kind::Slab, &ids, invalid).is_err());
        assert!(app
            .apply_element_batch(Kind::Slab, &ids[..1], edit.clone())
            .is_err());
        assert_eq!(old, app.stiffnesses.plate_thickness_mm);
        app.apply_element_batch(Kind::Slab, &ids, edit).unwrap();
        assert_eq!(app.stiffnesses.plate_thickness_mm[&ids[0].0], 275.);
        assert_eq!(app.stiffnesses.plate_thickness_mm[&ids[1].0], 350.);
        let hidden = app.contours[1].id;
        assert_eq!(app.stiffnesses.plate_thickness_mm[&hidden], old[&hidden]);
        assert!(app.undo_contour_edit());
        assert_eq!(old, app.stiffnesses.plate_thickness_mm);
    }

    #[test]
    fn category_filters_survive_archive_and_locks_prevent_editing() {
        let mut app = plates();
        app.element_table.filters = vec![
            Filter {
                kind: Kind::Slab,
                field: Thickness,
                enabled: false,
                op: Op::Gt,
                value: "300".into(),
            },
            Filter {
                kind: Kind::Support,
                field: Name,
                enabled: true,
                op: Op::Contains,
                value: "шахта".into(),
            },
        ];
        let json = serde_json::to_vec(&app.project_snapshot()).unwrap();
        let mut restored = App::default();
        restored
            .apply_project(
                serde_json::from_slice(&json).unwrap(),
                std::path::PathBuf::from("elements.slab.zip"),
            )
            .unwrap();
        assert_eq!(restored.element_table.filters, app.element_table.filters);
        restored.input_locked = true;
        let grid = ControlledEditor::default();
        let src = Source::new(&restored, Kind::Slab);
        let ids = src.visible(&restored.element_table.filters, &grid);
        assert_eq!(ids.len(), 3);
        assert!(!src.row_editable(ids[0]));
        assert!(!src.action_enabled(ids[0], "remove"));
        assert!(src.action_enabled(ids[0], "show"));
        restored.element_table.filters[0].enabled = true;
        assert!(Source::new(&restored, Kind::Slab)
            .visible(&restored.element_table.filters, &grid)
            .is_empty());
    }
}
