//! Stable project-wide space classifications and their area-load settings.
use super::*;
use crate::plan_trace::loads::Magnitude;
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct AreaLoad {
    pub id: u64,
    pub case: Option<u64>,
    pub magnitude: Magnitude,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct SpaceType {
    pub name: String,
    pub purpose: String,
    pub loads: Vec<AreaLoad>,
}
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(in super::super) struct Data {
    pub types: BTreeMap<u64, SpaceType>,
    pub next_id: u64,
    pub owned: Vec<super::loads::Owned>,
}
impl Default for Data {
    fn default() -> Self {
        Self {
            types: BTreeMap::new(),
            next_id: 1,
            owned: vec![],
        }
    }
}
impl Data {
    pub fn validate(&self, cases: &[crate::plan_trace::loads::LoadCase]) -> Result<(), String> {
        if self.types.len() > 10000 || self.next_id == 0 || self.next_id > 1_000_000_000_000 {
            return Err("Слишком много типов пространств".into());
        }
        let mut owned = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        if self.owned.len() > 100000
            || self.owned.iter().any(|o| {
                o.id == 0
                    || o.space == 0
                    || o.template == 0
                    || !owned.insert(o.id)
                    || !keys.insert((o.space, o.template))
            })
        {
            return Err("Некорректные связи нагрузок пространств".into());
        }
        for (id, t) in &self.types {
            if *id == 0
                || *id > 1_000_000_000_000
                || t.name.len() > 1024
                || t.purpose.len() > 4096
                || t.loads.len() > 1000
            {
                return Err("Некорректный тип пространства".into());
            }
            let mut ids = std::collections::BTreeSet::new();
            for l in &t.loads {
                if l.id == 0
                    || l.id > 1_000_000_000_000
                    || !ids.insert(l.id)
                    || !l.magnitude.value.is_finite()
                    || l.magnitude.value.abs() > 1e9
                    || l.case.is_some_and(|id| !cases.iter().any(|c| c.id == id))
                {
                    return Err("Некорректная нагрузка типа пространства".into());
                }
            }
        }
        Ok(())
    }
    pub fn add(&mut self, name: String) -> u64 {
        let id = self
            .next_id
            .max(self.types.keys().next_back().copied().unwrap_or(0) + 1);
        self.next_id = id + 1;
        self.types.insert(
            id,
            SpaceType {
                name,
                purpose: String::new(),
                loads: vec![],
            },
        );
        id
    }
}
#[derive(Default)]
pub(in super::super) struct State {
    pub data: Data,
    pub cache: std::cell::RefCell<Option<super::volume::Cache>>,
    pub load_cache: Option<super::loads::Cache>,
    pub readonly: std::collections::BTreeSet<u64>,
}
impl State {
    pub fn restore(data: Data) -> Self {
        Self {
            data,
            ..Default::default()
        }
    }
}
impl App {
    pub(in super::super) fn migrate_space_types(&mut self) {
        for c in self.contours.iter_mut().filter(|c| c.kind == Kind::Space) {
            if c.placement.space_type_id.is_none() && !c.placement.space_type.is_empty() {
                let name = c.placement.space_type.clone();
                let id = self
                    .spaces
                    .data
                    .types
                    .iter()
                    .find(|(_, t)| t.name == name)
                    .map(|(&id, _)| id)
                    .unwrap_or_else(|| self.spaces.data.add(name));
                c.placement.space_type_id = Some(id);
            }
        }
    }
    pub(in super::super) fn space_type_name<'a>(&'a self, c: &'a Contour) -> &'a str {
        c.placement
            .space_type_id
            .and_then(|id| self.spaces.data.types.get(&id))
            .map_or(c.placement.space_type.as_str(), |t| t.name.as_str())
    }
    pub(in super::super) fn space_types_tree(&mut self, ui: &mut egui::Ui) {
        let mut changed = None;
        let mut edit = None;
        egui::CollapsingHeader::new("Типы пространств").id_salt("space_types").open(self.smoke_space_types.then_some(true)).show(ui,|ui| {
            let mut data=Data {types:self.spaces.data.types.clone(),next_id:self.spaces.data.next_id,..Default::default()};
            let used=self.contours.iter().filter_map(|c|c.placement.space_type_id).collect::<std::collections::BTreeSet<_>>();
            ui.small("Нагрузки автоматически применяются на нижнем уровне пространств этого типа. Интенсивности расчётные; строки одного загружения суммируются.");
            ui.add_enabled_ui(!self.input_locked && self.mesh_job.is_none() && self.analysis_job.is_none(),|ui| {
                if ui.button("+ Тип пространства").clicked() {let number=data.next_id;data.add(format!("Тип пространства {number}"));}
                let mut remove=None;
                for (&id,t) in &mut data.types {
                    let mut toggle=false;
                    let mut state=egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(),ui.make_persistent_id(("space_type",id)),false);
                    if self.smoke_space_types {state.set_open(true);}
                    let mut header=state.show_header(ui,|ui| {
                        toggle=ui.add(egui::Label::new(t.name.as_str()).truncate().sense(egui::Sense::click())).clicked();
                    });
                    if toggle {header.toggle();}
                    header.body(|ui| {
                        let width=ui.available_width().max(100.);
                        ui.label("Наименование");let response=ui.add_sized([width,20.],egui::TextEdit::singleline(&mut t.name).char_limit(300));if response.changed(){edit=Some(response.id);}
                        ui.label("Назначение");let response=ui.add_sized([width,20.],egui::TextEdit::singleline(&mut t.purpose).char_limit(1000));if response.changed(){edit=Some(response.id);}
                        if ui.button("+ Распределённая нагрузка").clicked() {
                            let key=t.loads.iter().map(|l|l.id).max().unwrap_or(0)+1;
                            t.loads.push(AreaLoad {id:key,case:None,magnitude:Magnitude{value:1.,units:self.load_units}});
                        }
                        let mut delete=None;
                        let value_width=70.;
                        let case_width=(ui.available_width()-value_width-34.).max(80.);
                        egui::Grid::new(("space_type_loads",id)).num_columns(3).striped(true).min_col_width(0.).spacing([6.,4.]).show(ui,|ui| {
                            ui.label("Загружение");
                            ui.label(self.load_units.intensity_label(2)).on_hover_text("Расчётная интенсивность; положительное значение — вниз по Z");
                            ui.label("");
                            ui.end_row();
                            for l in &mut t.loads {
                                    let label=l.case.and_then(|id|self.load_cases.iter().find(|c|c.id==id)).map_or("Загружение…",|c|c.name.as_str());
                                    let before=l.case;
                                    let response=egui::ComboBox::from_id_salt(("case",l.id)).width(case_width).truncate().selected_text(label).show_ui(ui,|ui| {
                                        ui.selectable_value(&mut l.case,None,"Не задано");
                                        for c in &self.load_cases {ui.selectable_value(&mut l.case,Some(c.id),c.display_name());}
                                    }).response.on_hover_text(label);
                                    if before!=l.case {edit=Some(response.id);}
                                    let mut value=l.magnitude.in_units(self.load_units,self.gravity);
                                    let response=ui.push_id(("value",l.id),|ui|ui.add_sized([value_width,ui.spacing().interact_size.y],mini_fem::numeric::drag(&mut value).speed(0.01).range(-1e6..=1e6).max_decimals(4).update_while_editing(false))).inner.on_hover_text("Расчётная интенсивность; положительное значение — вниз по Z");
                                    if response.changed(){l.magnitude=Magnitude{value,units:self.load_units};edit=Some(response.id);}
                                    if ui.small_button("−").on_hover_text("Удалить нагрузку типа").clicked(){delete=Some(l.id);}
                                    ui.end_row();
                            }
                        });
                        if let Some(key)=delete {t.loads.retain(|l|l.id!=key);}
                        if ui.add_enabled(!used.contains(&id),egui::Button::new("Удалить тип")).on_disabled_hover_text("Тип назначен пространствам").clicked(){remove=Some(id);}
                    });
                }
                if let Some(id)=remove {data.types.remove(&id);}
            });
            if data.types!=self.spaces.data.types || data.next_id!=self.spaces.data.next_id {changed=Some(data);}
        });
        if let Some(data) = changed.filter(|d| d.validate(&self.load_cases).is_ok()) {
            if let Some(widget) = edit {
                self.remember_space_types_edit(widget);
            } else {
                self.push_space_types_undo();
            }
            self.spaces.data.types = data.types;
            self.spaces.data.next_id = data.next_id;
        }
    }
}
