use super::*;
use crate::plan_trace::fem;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Query {
    kind: String,
    offset: usize,
    limit: Option<usize>,
    object_id: Option<u64>,
    floor_id: Option<u64>,
    case_id: Option<u64>,
    combination_id: Option<u64>,
    variant: Option<crate::plan_trace::load_combinations::Variant>,
    selected_only: bool,
}
impl Query {
    fn page(&self, rows: impl Iterator<Item = Value>) -> Result<Value, String> {
        let limit = self.limit.unwrap_or(30);
        if !(1..=100).contains(&limit) {
            return Err("limit от 1 до 100".into());
        }
        let mut items: Vec<_> = rows.skip(self.offset).take(limit + 1).collect();
        let next = (items.len() > limit).then(|| {
            items.pop();
            self.offset + limit
        });
        Ok(json!({"kind":self.kind,"offset":self.offset,"items":items,"next_offset":next}))
    }
}
impl App {
    fn mcp_current(&self) -> bool {
        !self.mcp_busy()
            && self.analysis.is_some()
            && self
                .analysis_input
                .as_ref()
                .is_some_and(|k| k.same_static_input(&self.analysis_key()))
    }
    pub(super) fn mcp_read(&self, name: &str, args: &Value) -> Result<Value, String> {
        let q: Query = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        match name {
            "fem_project" => Ok(json!({
              "revision":self.mcp_revision()?, "active_floor_id":self.building.active,
              "building":self.building.enabled,"floors":self.building.floors.len(),"objects":self.contours.len(),
              "selected":self.contours.iter().filter(|c|self.is_selected(c.id)).count(),
              "cases":self.load_cases.len(),"combinations":self.combinations.len(),"gravity":self.gravity,
              "element_type":self.element_type,"stiffness_variant":self.stiffness_variant,
              "nonlinear":self.nonlinear_options,"buckling":self.buckling_options,"frequencies":self.calculate_frequencies,
              "effective_lengths":self.calculate_effective_lengths,"sketch_sections":self.sketch_sections,
              "mesh_size_mm":self.mesh_size,"mesh_options":self.mesh_options,
              "permissions":{"create":self.mcp.edits,"calculate":self.mcp.calculate},"input_locked":self.input_locked,
              "units":"mm, kN, kN m, rad. Load magnitudes carry their own units. Mesh indices start at 0."})),
            "fem_status" => Ok(json!({"busy":self.mcp_busy(),"status":self.status,
                "intersections_ready":self.full_preview_matches(),"mesh":self.fe_mesh.as_ref().map(|m|
                json!({"partial":self.mesh_partial,"step_mm":self.mesh_built_size,"nodes":m.nodes.len(),
                "display_triangles":m.elements.len(),"quads":m.quads.len()})),
                "can_solve":!self.mcp_busy()&&self.analysis_ready(),"current_results":self.mcp_current()})),
            "fem_model" => self.mcp_model(&q),
            "fem_mesh" => self.mcp_mesh(&q),
            "fem_results" => self.mcp_results(&q),
            _ => Err("Нет такой команды FEM".into()),
        }
    }
    fn mcp_model(&self, q: &Query) -> Result<Value, String> {
        let s = &self.stiffnesses;
        if q.kind != "objects" && (q.selected_only || q.object_id.is_some() || q.floor_id.is_some())
        {
            return Err("Фильтры применяются к objects".into());
        }
        match q.kind.as_str(){
            "objects"=>q.page(self.contours.iter().filter(|c|
                q.object_id.is_none_or(|id|id==c.id)&&q.floor_id.is_none_or(|id|id==self.building.owner(c.id))
                &&(!q.selected_only||self.is_selected(c.id))).map(|c|json!({
                "object":c,"heights_mm":self.source_heights(c),"floor_id":self.building.owner(c.id),"selected":self.is_selected(c.id),
                "design_id":s.design_id(c.id),"material_id":s.material_id(c.id),"section_id":s.assignments.get(&c.id),
                "properties":s.resolved_entry_for(c.id,self.stiffness_variant)}))),
            "floors"=>q.page(self.building.floors.iter().map(|f|json!(f))),
            "materials"=>q.page(s.elastic.iter().map(|(id,v)|json!({"id":id,"material":v}))),
            "sections"=>q.page(s.entries.iter().map(|(id,v)|json!({"id":id,"section":v}))),
            "designs"=>q.page(s.designs.iter().map(|(id,v)|json!({"id":id,"design":v}))),
            "cases"=>q.page(self.load_cases.iter().map(|v|json!(v))),
            "combinations"=>q.page(self.combinations.iter().map(|v|json!(v))),
            _=>Err("Неизвестная категория модели".into())
        }
    }
    fn mcp_mesh(&self, q: &Query) -> Result<Value, String> {
        if self.mesh_job.is_some() || self.intersections_running() {
            return Err("Дождитесь построения".into());
        }
        if q.kind == "intersections" {
            if !self.full_preview_matches() {
                return Err("Сначала выполните пересечение всей схемы".into());
            }
            return q
                .page(self.intersection_segments(true).map(
                    |(number, l)| json!({"number":number,"ends_mm":l.ends,"owners":l.owners}),
                ));
        }
        let m = self.fe_mesh.as_ref().ok_or("Сначала постройте сетку")?;
        let building = m.building.as_ref();
        match q.kind.as_str(){
            "nodes"=>q.page(m.nodes.iter().enumerate().map(|(i,n)|json!({"index":i,"id":n.id,"xy_mm":n.xy,"floor_id":building.and_then(|b|b.node_floors.get(i))}))),
            "triangles"=>q.page(m.elements.iter().enumerate().map(|(i,e)|json!({"index":i,"display_triangle":e,"slab_id":building.and_then(|b|b.element_slabs.get(i))}))),
            "quads"=>q.page(m.quads.iter().map(|v|json!(v))),
            "edges"=>q.page(m.edges.iter().map(|v|json!(v))),
            "spatial_nodes"|"surfaces"|"bars"=>{
                let generated;
                let scene=if let Some(scene)=self.spatial_mesh_scene(){scene}else{
                    generated=fem::shell::scene(m,&vec![fem::element::Material::default();m.elements.len()],&self.support_height,self.mesh_built_size,&self.meshed_contours())?;
                    &generated
                };
                match q.kind.as_str(){
                    "spatial_nodes"=>q.page(scene.xyz.iter().enumerate().map(|(i,p)|json!({"index":i,"xyz_mm":p}))),
                    "surfaces"=>q.page(scene.surfaces.iter().enumerate().map(|(i,v)|json!({"index":i,"nodes":v.nodes,"support":v.support,"display":v.display}))),
                    _=>q.page(scene.beams.iter().enumerate().map(|(i,v)|json!({"index":i,"id":v.id,"nodes":v.nodes,"end_releases":v.end_releases,"roll_angle_rad":v.roll_angle_rad,"rigid_offset_mm":v.rigid_offset_mm})))
                }
            }
            _=>Err("Неизвестная категория сетки".into())
        }
    }
    fn mcp_results(&self, q: &Query) -> Result<Value, String> {
        if !self.mcp_current() {
            return Err("Нет актуальных результатов МКЭ".into());
        }
        let a = self.analysis.as_ref().ok_or("Нет расчёта")?;
        use crate::plan_trace::load_combinations::{combine, Variant};
        if q.case_id.is_some() && q.combination_id.is_some()
            || q.variant.is_some() && q.combination_id.is_none()
        {
            return Err("Выберите case_id или combination_id с вариантом".into());
        }
        if (q.case_id.is_some() || q.combination_id.is_some())
            && matches!(
                q.kind.as_str(),
                "summary" | "lengths" | "modes" | "buckling"
            )
        {
            return Err("Общая сводка запрашивается без ID".into());
        }
        match q.kind.as_str() {
            "summary" => {
                return q.page(a.cases.iter().map(|c| {
                    json!({"case_id":c.id,"free_dofs":a.free_dofs,
              "applied_kn":c.applied_kn,"balance_kn":c.balance_kn,"balance_m_knm":c.balance_m_knm,
              "relative_residual":c.relative_residual,"spatial":c.shell.is_some()})
                }))
            }
            "lengths" => {
                return q.page(
                    a.lengths
                        .as_ref()
                        .ok_or("Нет расчётных длин")?
                        .as_ref()
                        .map_err(Clone::clone)?
                        .iter()
                        .map(|v| json!(v)),
                )
            }
            "modes" => return q.page(
                a.modal
                    .as_ref()
                    .ok_or("Нет модального анализа")?
                    .as_ref()
                    .map_err(Clone::clone)?
                    .1
                    .iter()
                    .enumerate()
                    .map(
                        |(i, m)| json!({"index":i,"hz":m.hz,"effective_mass_t":m.effective_mass_t}),
                    ),
            ),
            "buckling" => {
                return q.page(
                    a.buckling
                        .as_ref()
                        .ok_or("Нет расчёта устойчивости")?
                        .as_ref()
                        .map_err(Clone::clone)?
                        .modes
                        .iter()
                        .enumerate()
                        .map(|(i, m)| json!({"index":i,"factor":m.factor})),
                )
            }
            _ => {}
        }
        let combined;
        let mut source = q.case_id.map_or_else(
            || json!({"active":self.result_caption()}),
            |id| json!({"case_id":id}),
        );
        let c = if let Some(id) = q.combination_id {
            let combination = self
                .combinations
                .iter()
                .find(|x| x.id == id)
                .ok_or("Нет такого сочетания")?;
            let variant = combination
                .fixed_variant
                .or(q.variant)
                .unwrap_or(Variant::Design);
            let weights = combination.weights(&self.load_cases, variant)?;
            if self.analysis_input.as_ref().is_some_and(|input| {
                weights
                    .iter()
                    .any(|&(k, w)| w != 0. && input.transferred_case(k))
            }) {
                return Err("В сочетании есть нерассчитанные загружения передачи усилий".into());
            }
            combined = combine(a, id, &weights)?;
            source = json!({"combination_id":id,"variant":variant});
            &combined
        } else {
            match q.case_id {
                Some(id) => a
                    .cases
                    .iter()
                    .find(|c| c.id == id)
                    .ok_or("Нет такого загружения")?,
                None if self.result_field == 33 => {
                    return Err("Для просмотра нагрузок задайте case_id или combination_id".into())
                }
                None => self
                    .selected_full_result()
                    .ok_or("Укажите case_id или выберите результат в FEM")?,
            }
        };
        let shell = || c.shell.as_ref().ok_or("Нет пространственных результатов");
        let mut page=match q.kind.as_str(){
            "nodes"=>q.page(c.w_mm.iter().enumerate().map(|(i,w)|json!({"index":i,"w_mm":w,"rotations_rad":c.rotations_rad.get(i),"reaction_kn":c.reaction_kn.get(i)}))),
            "elements"=>q.page(c.moments.iter().enumerate().map(|(i,m)|json!({"index":i,"moments":m,"shears":c.shears.get(i),"loads_kn_m2":c.loads_kn_m2.get(i),"loads_xy_kn_m2":c.loads_xy_kn_m2.get(i),"foundation_pressure_kn_m2":c.foundation_pressure_kn_m2.get(i)}))),
            "cuts"=>q.page(c.punching.iter().map(|(id,v)|json!({"id":id,"result":v}))),
            "spatial_nodes"=>{
                let s=shell()?;
                q.page(s.translations_mm.iter().enumerate().map(|(i,t)|json!({"index":i,"translations_mm":t,"rotations_rad":s.rotations_rad.get(i),"restrained_reaction_kn":s.restrained_reactions_kn.get(i)})))
            }
            "reactions"=>q.page(shell()?.support_reactions_kn.iter().map(|(id,r)|json!({"id":id,"reaction_kn":r}))),
            "surfaces"=>q.page(shell()?.surface_forces.iter().enumerate().map(|(i,v)|json!({"index":i,"forces":v}))),
            "bars"=>q.page(shell()?.beam_forces.iter().enumerate().map(|(i,v)|json!({"index":i,"forces":v}))),
            _=>Err("Неизвестная категория результатов".into())
        }?;
        page["source"] = source;
        Ok(page)
    }
}
