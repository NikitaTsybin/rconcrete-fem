//! One explicit, non-persistent connection per open App. All model access is on
//! the editor thread. Transport workers cannot mutate the model.
use super::{model, App, Contour, Kind};
use crate::plan_trace::loads::{Direction, ForceUnits, LoadData, Magnitude};
use eframe::egui;
use serde::Deserialize;
use serde_json::{json, Value};
#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
use web::Link;
#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(not(target_arch = "wasm32"))]
use native::Link;
mod sections;
pub(super) use sections::Sections;
mod read;

#[derive(Default)]
pub(super) struct Exchange {
    link: Option<Link>,
    edits: bool,
    calculate: bool,
    last: String,
}

impl Exchange {
    pub(super) fn controls(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(if self.link.is_some(){"MCP · обмен включён"}else{"MCP"})
            .id_salt("fem_live_mcp").show(ui,|ui|{
                if let Some(link)=&self.link{
                    ui.small(link.url());
                    match link.code(){
                        None=>{ui.label("Подключение…");}
                        Some(code) if code.is_empty()=>{ui.label("Агент подключён");}
                        Some(code)=>{
                            ui.small("Одноразовый код. Передайте его только своему агенту.");
                            ui.monospace(&code);
                            if ui.button("Скопировать для Codex").clicked(){
                                ui.ctx().copy_text(format!("Подключись к открытой модели RConcrete FEM по MCP Streamable HTTP {}. Вызови fem_connect с кодом {code}, затем fem_project. Опиши схему. Пока ничего не меняй и не запускай расчёты.",link.url()));
                            }
                        }
                    }
                    ui.checkbox(&mut self.edits,"Разрешить добавление объектов и этажей");
                    ui.checkbox(&mut self.calculate,"Разрешить построение сетки и расчёт");
                    if ui.button("Остановить обмен").clicked(){*self=Self::default();}
                }else{
                    ui.small("Доступ к открытой модели и результатам, включая несохранённые изменения. Изначально только чтение.");
                    #[cfg(not(target_arch="wasm32"))]
                    ui.small("Требуется локальный посредник FEM на 127.0.0.1:8766.");
                    if ui.button("Начать обмен").clicked(){
                        *self=Self{link:Some(Link::start(ui.ctx().clone())),..Default::default()};
                    }
                }
                if !self.last.is_empty(){ui.small(&self.last);}
            });
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    kind: String,
    points_mm: Vec<[f64; 2]>,
    #[serde(default)]
    name: String,
    floor_id: Option<u64>,
    parent_id: Option<u64>,
    thickness_mm: Option<f64>,
    material_id: Option<u64>,
    section_id: Option<u64>,
    case_id: Option<u64>,
    intensity: Option<f64>,
    direction: Option<Direction>,
    restraint_mask: Option<u8>,
}
impl App {
    pub(super) fn poll_mcp(&mut self, ctx: &egui::Context) {
        let Some(link) = &mut self.mcp.link else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
        let request = match link.next() {
            Ok(None) => return,
            Ok(Some(r)) => r,
            Err(e) => {
                self.mcp = Exchange {
                    last: e,
                    ..Default::default()
                };
                return;
            }
        };
        let name = request["name"].as_str().unwrap_or("");
        let response = match self
            .mcp_call(name, request["arguments"].clone(), ctx)
            .and_then(|v| {
                let text = v.to_string();
                if text.len() > 2_000_000 {
                    return Err("Слишком большой ответ. Уменьшите limit или уточните фильтр".into());
                }
                Ok((v, text))
            }) {
            Ok((v, text)) => {
                if name != "fem_status" {
                    self.mcp.last = format!("Выполнено · {name}");
                }
                json!({"isError":false,"content":[{"type":"text","text":text}],"structuredContent":v})
            }
            Err(e) => {
                self.mcp.last = format!("{name} · {e}");
                json!({"isError":true,"content":[{"type":"text","text":e}]})
            }
        };
        if let Some(link) = &self.mcp.link {
            link.reply(json!({"ticket":request["ticket"],"result":response}));
        }
        ctx.request_repaint();
    }
    fn mcp_revision(&self) -> Result<String, String> {
        // Hash only the engineering inputs; no screen state, camera or underlay bytes.
        use std::hash::{DefaultHasher, Hasher};
        struct Digest(DefaultHasher);
        impl std::io::Write for Digest {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.write(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut digest = Digest(DefaultHasher::new());
        serde_json::to_writer(
            &mut digest,
            &(
                &self.contours,
                self.next_id,
                &self.building,
                &self.stiffnesses,
                &self.load_cases,
                &self.combinations,
                self.mesh_size,
                &self.mesh_options,
                &self.support_height,
                self.gravity,
                self.stiffness_variant,
                self.sketch_sections,
                self.mesh_generation,
                (
                    self.element_type,
                    &self.nonlinear_options,
                    &self.buckling_options,
                    self.calculate_effective_lengths,
                    self.calculate_frequencies,
                    self.modal_mass_options,
                ),
            ),
        )
        .map_err(|e| e.to_string())?;
        Ok(format!("{:016x}", digest.0.finish()))
    }
    fn mcp_busy(&self) -> bool {
        self.mesh_job.is_some()
            || self.analysis_job.is_some()
            || self.alternative_job.is_some()
            || self.intersections_running()
            || self.reinforcement_busy()
    }
    pub(super) fn mcp_call(
        &mut self,
        name: &str,
        args: Value,
        ctx: &egui::Context,
    ) -> Result<Value, String> {
        if !args.is_object() {
            return Err("Ожидался объект параметров".into());
        }
        match name {
            "fem_create" | "fem_add_floor" | "fem_start" => {
                if name != "fem_start" && !self.mcp.edits {
                    return Err("Добавление объектов не разрешено".into());
                }
                if name == "fem_start" && !self.mcp.calculate {
                    return Err("Запуск расчёта не разрешён".into());
                }
                if self.mcp_busy()
                    || self.mode.is_some()
                    || self.drag.is_some()
                    || self.arc_placement.is_some()
                    || self.scaling_op.is_some()
                    || self.clipboard_op.is_some()
                    || self.property_copy.is_some()
                    || !self.draft.is_empty()
                    || ctx.input(|i| i.pointer.any_down())
                {
                    return Err("Завершите текущую операцию или расчёт".into());
                }
                if args["revision"].as_str() != Some(self.mcp_revision()?.as_str()) {
                    return Err("Схема изменилась. Запросите fem_project".into());
                }
                if name == "fem_add_floor" {
                    if self.fe_mesh.is_some() {
                        return Err("Сначала снимите сетку".into());
                    }
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct FloorArgs {
                        #[serde(rename = "revision")]
                        _revision: String,
                        name: Option<String>,
                        height_mm: Option<f64>,
                    }
                    let f: FloorArgs = serde_json::from_value(args).map_err(|e| e.to_string())?;
                    let mut editor = std::mem::take(&mut self.floor_editor);
                    let result = editor.append_floor(self, f.name, f.height_mm);
                    self.floor_editor = editor;
                    Ok(json!({"floor_id":result?,"revision":self.mcp_revision()?}))
                } else if name == "fem_create" {
                    let objects: Vec<Object> = serde_json::from_value(args["objects"].clone())
                        .map_err(|e| e.to_string())?;
                    let ids = self.mcp_create(objects)?;
                    Ok(json!({"created":ids,"revision":self.mcp_revision()?}))
                } else {
                    self.mcp_start(&args, ctx)
                }
            }
            "fem_sections" | "fem_forces" | "fem_design" | "fem_check" | "fem_ndm_strip" => {
                if self.mcp_busy() {
                    return Err("Дождитесь завершения расчёта".into());
                }
                self.mcp_sections()?.call(name, args)
            }
            _ => self.mcp_read(name, &args),
        }
    }
    fn mcp_start(&mut self, args: &Value, ctx: &egui::Context) -> Result<Value, String> {
        let action = args["action"].as_str().ok_or("Укажите action")?;
        if self.operation_has_selection() && action != "solve" {
            return Err("Снимите выделение, чтобы обработать всю схему".into());
        }
        if self.input_locked && action != "solve" {
            return Err("Исходные данные заблокированы".into());
        }
        if self.contours.is_empty() {
            return Err("Пустая схема".into());
        }
        if action != "mesh" && args.get("step_mm").is_some() {
            return Err("Шаг задаётся при построении сетки".into());
        }
        match action {
            "intersect" => self.start_intersections(ctx),
            "mesh" => {
                self.refresh_intersection_state();
                if !self.full_preview_matches() {
                    return Err("Сначала выполните intersect для всей схемы".into());
                }
                if let Some(v) = args.get("step_mm") {
                    self.mesh_size = v
                        .as_f64()
                        .filter(|v| (100.0..=1e6).contains(v))
                        .ok_or("Недопустимый шаг КЭ")?;
                }
                self.start_mesh(ctx);
            }
            "solve" => {
                if !self.analysis_ready() {
                    return Err("Сначала постройте совместимую сетку всей схемы".into());
                }
                self.start_variant_analyses(ctx);
                if !self.mcp_busy()
                    && ctx
                        .data_mut(|d| {
                            d.get_temp::<[u8; 3]>(egui::Id::unique("automatic_restraint_prompt"))
                        })
                        .is_some()
                {
                    return Err("Проверьте закрепления и подтвердите их в FEM".into());
                }
            }
            _ => return Err("Допустимы intersect, mesh, solve".into()),
        }
        if !self.mcp_busy() {
            return Err(self.status.clone());
        }
        Ok(json!({"started":action,"revision":self.mcp_revision()?}))
    }

    fn mcp_create(&mut self, objects: Vec<Object>) -> Result<Vec<u64>, String> {
        if self.input_locked || self.fe_mesh.is_some() {
            return Err("Для создания объектов нужна разблокированная схема без сетки".into());
        }
        if !(1..=100).contains(&objects.len()) {
            return Err("За одну операцию можно добавить от 1 до 100 объектов".into());
        }
        let mut staged = self.contours.clone();
        let mut changes = vec![];
        let mut next = self.next_id;
        for o in objects {
            let kind = match o.kind.as_str() {
                "slab" => Kind::Slab,
                "hole" => Kind::Hole,
                "wall" => Kind::Support,
                "column" => Kind::Column,
                "beam" => Kind::Beam,
                "point_support" => Kind::PointRestraint,
                "line_support" => Kind::Restraint,
                "area_load" => Kind::LoadArea,
                "line_load" => Kind::LoadLine,
                "point_load" => Kind::LoadPoint,
                _ => return Err("Неизвестный тип объекта".into()),
            };
            if self.is_kind_locked(kind) {
                return Err("Категория заблокирована".into());
            }
            if o.name.chars().count() > 256
                || o.points_mm.is_empty()
                || o.points_mm.len() > 4096
                || o.points_mm
                    .iter()
                    .flatten()
                    .any(|x| !x.is_finite() || x.abs() > 1e9)
            {
                return Err("Проверьте координаты в мм".into());
            }
            let floor = o.floor_id.unwrap_or(self.building.active);
            if !self.building.floors.iter().any(|f| f.id == floor)
                || (!self.building.enabled && floor != self.building.active)
            {
                return Err("Неизвестный этаж".into());
            }
            if kind == Kind::Hole {
                let id = o.parent_id.ok_or("Укажите parent_id плиты")?;
                if !self
                    .contours
                    .iter()
                    .any(|c| c.id == id && c.kind == Kind::Slab)
                    || self.building.owner(id) != floor
                    || !self.contour_editable(id)
                {
                    return Err("Нужна доступная плита на том же этаже".into());
                }
            } else if o.parent_id.is_some() {
                return Err("parent_id применяется к отверстию".into());
            }
            let plate = matches!(kind, Kind::Slab | Kind::Support);
            let bar = matches!(kind, Kind::Beam | Kind::Column);
            if o.thickness_mm
                .is_some_and(|h| !plate || !h.is_finite() || h <= 0. || h > 1e6)
                || o.material_id.is_some_and(|id| {
                    !(plate || bar) || !self.stiffnesses.elastic.contains_key(&id)
                })
                || o.section_id.is_some_and(|id| {
                    !bar || self
                        .stiffnesses
                        .entries
                        .get(&id)
                        .is_none_or(|e| e.family.is_plate())
                })
                || o.restraint_mask
                    .is_some_and(|v| !kind.is_restraint() || v == 0 || v > 63)
            {
                return Err("Проверьте толщину, материал, сечение и закрепления".into());
            }
            let load = if kind.is_load() {
                let case_id = o
                    .case_id
                    .filter(|id| self.load_cases.iter().any(|c| c.id == *id))
                    .ok_or("Нет загружения")?;
                let direction = o.direction.unwrap_or(Direction::Z);
                if direction == Direction::NormalXoy {
                    return Err("Задайте X, Y или Z".into());
                }
                Some(LoadData {
                    direction,
                    case_id,
                    moment: false,
                    additive: false,
                    name: o.name.clone(),
                    mesh_constraint: false,
                    magnitude: Magnitude {
                        value: o.intensity.ok_or("Нет интенсивности")?,
                        units: ForceUnits::KiloNewton,
                    },
                    closed: kind == Kind::LoadArea,
                })
            } else {
                if o.case_id.is_some() || o.intensity.is_some() || o.direction.is_some() {
                    return Err("Параметры нагрузки заданы для конструкции".into());
                }
                None
            };
            let mut c = Contour {
                kind,
                id: next,
                points: o.points_mm,
                name: o.name,
                load,
                parent: o.parent_id,
                support_open: matches!(kind, Kind::Support | Kind::Beam | Kind::Restraint),
                curves: vec![],
                placement: Default::default(),
                auxiliary_style: None,
                mesh_size_mm: 0.,
                column_angle: 0.,
                calculate_effective_length: false,
                restraint_mask: o.restraint_mask.unwrap_or(4),
                use_foundation: false,
                foundation: None,
                grid: None,
                refinement: None,
            };
            c.rebuild()?;
            model::validate_candidate(&staged, &c)?;
            staged.push(c);
            changes.push((
                next,
                kind,
                floor,
                o.thickness_mm,
                o.material_id,
                o.section_id,
            ));
            next = next.checked_add(1).ok_or("Исчерпаны номера объектов")?;
        }
        // Validate the whole batch before changing any model or history state.
        self.history
            .push(std::mem::replace(&mut self.contours, staged));
        self.next_id = next;
        for &(id, _, floor, _, _, _) in &changes {
            self.building.contour_floors.insert(id, floor);
        }
        self.sync_building_objects();
        for &(id, kind, _, h, material, section) in &changes {
            self.assign_sketch_section(kind, id);
            if let Some(v) = h {
                self.stiffnesses.plate_thickness_mm.insert(id, v);
            }
            if let Some(v) = section {
                self.stiffnesses.assignments.insert(id, v);
            }
            if let Some(v) = material {
                self.stiffnesses.contour_materials.insert(id, v);
            }
        }
        self.sync_stiffness_sources();
        self.slab_cache = None;
        self.spatial.cache_reset();
        self.invalidate_scene_buffers();
        self.rebuild_index();
        self.refresh_intersection_state();
        self.status = format!("MCP · добавлено объектов: {}. Отмена Ctrl+Z", changes.len());
        Ok(changes.iter().map(|c| c.0).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_changes_are_atomic_revision_guarded_and_undoable() {
        let mut app = App::new_project();
        let ctx = egui::Context::default();
        let old = app.mcp_revision().unwrap();
        let slab = json!({"kind":"slab","points_mm":[[0,0],[4000,0],[4000,4000],[0,4000]],"thickness_mm":190});
        let batch = json!({"revision":old,"objects":[slab,
            {"kind":"point_support","points_mm":[[0,0]],"restraint_mask":7},
            {"kind":"area_load","points_mm":[[0,0],[4000,0],[4000,4000],[0,4000]],"case_id":app.load_cases[0].id,"intensity":5.0}]});
        assert!(app.mcp_call("fem_create", batch.clone(), &ctx).is_err());
        app.mcp.edits = true;
        let bad =
            json!({"revision":old,"objects":[slab,{"kind":"column","points_mm":[[1,2],[2,3]]}]});
        assert!(app.mcp_call("fem_create", bad, &ctx).is_err());
        assert_eq!(old, app.mcp_revision().unwrap());
        assert!(app.history.is_empty());
        let r = app.mcp_call("fem_create", batch.clone(), &ctx).unwrap();
        assert_eq!(r["created"].as_array().unwrap().len(), 3);
        assert_eq!(
            app.stiffnesses.plate_thickness_mm[&r["created"][0].as_u64().unwrap()],
            190.
        );
        assert!(app.mcp_call("fem_create", batch, &ctx).is_err());
        let page = app
            .mcp_call("fem_model", json!({"kind":"objects","limit":2}), &ctx)
            .unwrap();
        assert_eq!(page["next_offset"], 2);
        assert_eq!(page["items"][0]["object"]["id"], r["created"][0]);
        app.contours[0].name = "Правка в окне".into();
        let reread = app
            .mcp_call(
                "fem_model",
                json!({"kind":"objects","object_id":r["created"][0]}),
                &ctx,
            )
            .unwrap();
        assert_eq!(reread["items"][0]["object"]["name"], "Правка в окне");
        assert_ne!(r["revision"], app.mcp_revision().unwrap());
        assert!(app.undo_contour_edit());
        assert!(app.contours.is_empty());
    }
    #[test]
    fn new_floor_preserves_the_view_and_calculation_requires_its_own_permission() {
        let mut app = App::new_project();
        let ctx = egui::Context::default();
        let active = app.building.active;
        app.mcp.edits = true;
        let args = json!({"revision":app.mcp_revision().unwrap(),"height_mm":3500});
        let r = app.mcp_call("fem_add_floor", args, &ctx).unwrap();
        assert_eq!(app.building.active, active);
        let batch = json!({"revision":r["revision"],"objects":[{"kind":"slab","floor_id":r["floor_id"],"points_mm":[[0,0],[3000,0],[3000,4000],[0,4000]]}]});
        let created = app.mcp_call("fem_create", batch, &ctx).unwrap();
        assert_eq!(
            app.building.owner(created["created"][0].as_u64().unwrap()),
            r["floor_id"].as_u64().unwrap()
        );
        let start = json!({"revision":created["revision"],"action":"intersect"});
        assert!(app.mcp_call("fem_start", start, &ctx).is_err());
        assert!(!app.mcp_busy());
        assert!(app
            .mcp_call("fem_results", json!({"kind":"summary"}), &ctx)
            .is_err());
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
#[ignore = "Started by integrations/fem_mcp/live_editor.py on an isolated port"]
fn live_editor_over_http() {
    use std::time::{Duration, Instant};
    let port = std::env::var("FEM_TEST_RELAY_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    assert_ne!(port, 8766);
    let mut app = App::new_project();
    let ctx = egui::Context::default();
    let original = (
        app.active_load,
        app.active_combination,
        app.result_by_combinations,
    );
    app.mcp.link = Some(Link::start_on(ctx.clone(), port));
    let start = Instant::now();
    while app.mcp.link.is_some() {
        assert!(start.elapsed() < Duration::from_secs(120), "{}", app.status);
        app.poll_intersections(&ctx);
        app.poll_mesh();
        app.poll_analysis();
        app.poll_alternative_analysis();
        app.sync_combination_result();
        app.poll_mcp(&ctx);
        // Simulate the user granting both permissions only after the first denied edit.
        if !app.mcp.edits && app.mcp.last.starts_with("fem_create ·") {
            assert!(app.contours.is_empty());
            app.mcp.edits = true;
            app.mcp.calculate = true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.project_path.is_none());
    assert_eq!(app.building.floors.len(), 2);
    assert_eq!(app.contours.len(), 3);
    assert!(app.analysis.is_some(), "{}", app.status);
    assert_eq!(
        original,
        (
            app.active_load,
            app.active_combination,
            app.result_by_combinations
        )
    );
    assert!(!app.mcp.edits && !app.mcp.calculate);
}
