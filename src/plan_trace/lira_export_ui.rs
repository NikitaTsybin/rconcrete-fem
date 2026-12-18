use super::*;
#[cfg(target_arch = "wasm32")]
use crate::plan_trace::platform::dialog as rfd;
use crate::plan_trace::{
    lira_export,
    load_combinations::{Combination, Variant},
    loads,
};
pub(super) struct Job {
    rx: mpsc::Receiver<Result<String, String>>,
    stage: std::sync::Arc<std::sync::Mutex<String>>,
    cancel: crate::plan_trace::fem::progress::CancelToken,
    start: Instant,
}

fn lira_combinations(
    cases: &[loads::LoadCase],
    combinations: &[Combination],
) -> Result<lir_binary_writer::Rsn, String> {
    let variants = [
        (Variant::Design, "Расч."),
        (Variant::DesignLong, "Расч. дл."),
        (Variant::Normative, "Норм."),
        (Variant::NormativeLong, "Норм. дл."),
    ];
    let mut columns = Vec::new();
    for combination in combinations {
        let name = combination.display_name();
        for (variant, label) in variants {
            let max_name = lir_binary_writer::RSN_NAME_LIMIT - label.chars().count() - 1;
            let title = if name.chars().count() > max_name {
                let suffix = format!("… #{}", combination.id);
                let head: String = name
                    .chars()
                    .take(max_name - suffix.chars().count())
                    .collect();
                format!("{label} {head}{suffix}")
            } else {
                format!("{label} {name}")
            };
            let factors = combination
                .weights(cases, variant)
                .map_err(|err| format!("РСН «{title}»: {err}"))?
                .into_iter()
                .map(|(_, factor)| factor)
                .collect();
            columns.push(lir_binary_writer::LoadCombination {
                name: title,
                factors,
            });
        }
    }
    let case_factors = cases
        .iter()
        .map(|case| lir_binary_writer::LoadCaseFactors {
            reliability: case.gamma_f,
            duration_fraction: case.gamma_l,
        })
        .collect();
    Ok(lir_binary_writer::Rsn {
        columns,
        case_factors,
    })
}

#[cfg(test)]
#[test]
fn lira_combination_variants_follow_case_order_and_preserve_case_parameters() {
    let cases = [(35, 2., 0.25), (2, 1.2, 0.7), (90, 1.25, 0.5)].map(|(id, gamma_f, gamma_l)| {
        loads::LoadCase {
            id,
            name: id.to_string(),
            kind: loads::LoadType::Temporary,
            gamma_f,
            gamma_l,
        }
    });
    let combinations = [
        Combination {
            id: 4,
            name: String::new(),
            coefficients: [(2, 0.), (35, -0.75), (99, 12.)].into(),
            fixed_variant: None,
        },
        Combination {
            id: 7,
            name: "Длинное название сочетания ".repeat(4),
            coefficients: [(35, 2.)].into(),
            fixed_variant: None,
        },
    ];
    let rsn = lira_combinations(&cases, &combinations).unwrap();
    assert_eq!(rsn.columns.len(), 8);
    for (column, (name, weights)) in rsn.columns.iter().zip([
        ("Расч. 4", [-0.75, 0., 1.]),
        ("Расч. дл. 4", [-0.1875, 0., 0.5]),
        ("Норм. 4", [-0.375, 0., 0.8]),
        ("Норм. дл. 4", [-0.09375, 0., 0.4]),
    ]) {
        assert_eq!(column.name, name);
        assert_eq!(column.factors, weights);
    }
    assert_eq!(rsn.columns[4].factors, [2., 1., 1.]);
    assert_eq!(
        rsn.columns[7].name.chars().take(10).collect::<String>(),
        "Норм. дл. "
    );
    assert_eq!(
        rsn.columns[7].name.chars().count(),
        lir_binary_writer::RSN_NAME_LIMIT
    );
    assert!(rsn.columns[7].name.ends_with("… #7"));
    for (factors, case) in rsn.case_factors.iter().zip(&cases) {
        assert_eq!(factors.reliability, case.gamma_f);
        assert_eq!(factors.duration_fraction, case.gamma_l);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
#[ignore = "requires MINI_FEM_LIRA_WALL_PROJECT pointing to a local slab project"]
fn local_project_lira_wall_export() {
    use crate::plan_trace::{columns, fem};

    let mut app = App::default();
    let path = std::env::var_os("MINI_FEM_LIRA_WALL_PROJECT").expect("fixture path");
    app.load_project_path(path.into()).unwrap();
    if std::env::var_os("MINI_FEM_LIRA_UNALIGNED_MESH").is_some() {
        app.mesh_options.align_joints = false;
    }
    let ctx = egui::Context::default();
    app.start_mesh(&ctx);
    while app.mesh_job.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.poll_mesh();
    }
    let mesh = app
        .fe_mesh
        .as_ref()
        .unwrap_or_else(|| panic!("{}", app.status));
    eprintln!("{}", app.status);
    if std::env::var_os("MINI_FEM_MESH_ONLY").is_some() {
        assert!(!mesh.nodes.is_empty() && !mesh.elements.is_empty());
        return;
    }
    let (scene, loads) = fem::lira_model(
        mesh,
        &app.contours,
        &app.materials,
        &app.load_cases,
        app.gravity,
        app.mesh_built_size,
        &app.support_height,
    )
    .unwrap();
    if std::env::var_os("MINI_FEM_REPORT_MESH_QUALITY").is_some() {
        let length = |v: [f64; 3]| v.into_iter().map(|x| x * x).sum::<f64>().sqrt();
        let subtract = |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|i| a[i] - b[i]);
        let mut worst = scene
            .surfaces
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let xyz = s.nodes.iter().map(|&n| scene.xyz[n]).collect::<Vec<_>>();
                let mut height = f64::INFINITY;
                let mut edge = f64::INFINITY;
                for j in 0..xyz.len() {
                    let a = xyz[j];
                    let b = xyz[(j + 1) % xyz.len()];
                    let c = xyz[(j + 2) % xyz.len()];
                    let u = subtract(b, a);
                    let v = subtract(c, a);
                    let twice_area = length(std::array::from_fn(|k| {
                        let m = (k + 1) % 3;
                        let n = (k + 2) % 3;
                        u[m] * v[n] - u[n] * v[m]
                    }));
                    height = height
                        .min(twice_area / length(u).max(length(v)).max(length(subtract(c, b))));
                    edge = edge.min(length(u));
                }
                (height < 1. || edge < 1.).then_some((height, edge, i + 1, s.support, xyz))
            })
            .collect::<Vec<_>>();
        worst.sort_by(|a, b| a.0.total_cmp(&b.0));
        for threshold in [0.0001, 0.001, 0.01, 0.1, 1.] {
            eprintln!(
                "Quality below {threshold} mm: all={}, slabs={}, walls={}",
                worst.iter().filter(|s| s.0.min(s.1) < threshold).count(),
                worst
                    .iter()
                    .filter(|s| s.0.min(s.1) < threshold && s.3.is_none())
                    .count(),
                worst
                    .iter()
                    .filter(|s| s.0.min(s.1) < threshold && s.3.is_some())
                    .count()
            );
        }
        for row in worst.iter().take(16) {
            eprintln!("{row:?}");
        }
    }
    for index in [185745, 188579] {
        if let Some(s) = scene.surfaces.get(index - 1) {
            eprintln!(
                "КЭ {index}: {:?} {:?}",
                s.support,
                s.nodes.iter().map(|&n| scene.xyz[n]).collect::<Vec<_>>()
            );
            if let Some(c) = app.contours.iter().find(|c| Some(c.id) == s.support) {
                eprintln!("Объект {}: {:?} {:?}", c.id, c.points, c.placement);
            }
        }
    }
    let rigid = columns::append_contour_rigid_links(
        columns::rigid(&app.contours, &app.support_height, mesh, &scene),
        mesh,
        &scene,
    )
    .unwrap();
    let (c1, horizontal) = fem::lira_foundation(mesh, &app.contours, app.gravity).unwrap();
    let mut export = lira_export::encode_with_rigid_and_springs(
        &scene,
        &loads,
        &app.load_cases,
        app.gravity,
        "Проверка",
        &rigid,
        &horizontal,
    )
    .unwrap();
    lira_export::append_foundation(&mut export, &scene, &c1, app.gravity).unwrap();
    let (bytes, _, errors) = encoding_rs::WINDOWS_1251.encode(&export.text);
    assert!(!errors);
    if let Some(path) = std::env::var_os("MINI_FEM_LIRA_EXPORT_OUTPUT") {
        std::fs::write(path, bytes).unwrap();
    }
    let library = app.stiffnesses.for_variant(app.stiffness_variant);
    let binary = std::env::var_os("MINI_FEM_LIRA_BINARY_OUTPUT");
    let before = std::env::var_os("MINI_FEM_LIRA_CONSISTENT_BINARY_OUTPUT");
    let projected = binary.as_ref().map(|_| {
        fem::lira_model_with_line_projection(
            mesh,
            &app.contours,
            &app.materials,
            &app.load_cases,
            app.gravity,
            app.mesh_built_size,
            &app.support_height,
            fem::LiraLineProjection::NearestNode,
        )
        .unwrap()
        .1
    });
    let owners =
        lira_export::element_owners(&scene, mesh, &app.contours, app.mesh_built_size).unwrap();
    let blocks = lira_export::object_block_ids(&owners);
    for (path, binary_loads) in before
        .as_ref()
        .zip(Some(loads.as_slice()))
        .into_iter()
        .chain(binary.as_ref().zip(projected.as_deref()))
    {
        let path = std::path::PathBuf::from(path);
        let title = path.file_stem().unwrap().to_str().unwrap();
        let ids = lira_export::element_section_ids(&owners, &library, true);
        let mut binary = lira_export::encode_with_section_ids(
            &scene,
            binary_loads,
            &app.load_cases,
            app.gravity,
            title,
            &rigid,
            &horizontal,
            Some(&ids),
        )
        .unwrap();
        lira_export::append_foundation(&mut binary, &scene, &c1, app.gravity).unwrap();
        let combinations = lira_combinations(&app.load_cases, &app.combinations).unwrap();
        let bytes = lir_binary_writer::write_mesh_with_blocks(
            &binary.text,
            title,
            &binary.section_styles(&library),
            &combinations,
            &blocks,
            || Ok(()),
        )
        .unwrap();
        std::fs::write(&path, bytes).unwrap();
        for (case, load) in app.load_cases.iter().zip(binary_loads) {
            eprintln!(
                "LIR {}: case {}, vertical nodes {}, resultant {:?}",
                title,
                case.id,
                load.nodal
                    .iter()
                    .filter(|value| value.abs() >= 1e-14)
                    .count(),
                load.resultant(&scene),
            );
        }
    }
    let mut metadata =
        lira_export::material_metadata(&export, &library, &app.contours, "Проверка", app.gravity);
    lira_export::append_object_blocks(&mut metadata, &blocks).unwrap();
    eprintln!(
        "Экспорт: {} узлов, {} КЭ, {} АЖТ, {} загружений",
        export.nodes,
        export.elements,
        export.rigid_bodies,
        app.load_cases.len()
    );
}

impl App {
    pub(super) fn export_lira(&mut self, ctx: &egui::Context, binary: bool) {
        if self.lira_export_job.is_some() {
            return;
        }
        let Some(mesh) = self.fe_mesh.as_ref() else {
            self.status = "Сначала выполните триангуляцию".into();
            return;
        };
        if !model::same_mesh_input(&self.mesh_input, &self.contours)
            || self.mesh_built_size != self.mesh_size
        {
            self.status = "Перестройте сетку перед экспортом".into();
            return;
        }
        let (filter, extension, default_name) = if binary {
            ("Модель ЛИРА", "lir", "Модель ЛИРА.lir")
        } else {
            ("ЛИРА TXT", "txt", "Модель ЛИРА.txt")
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter(filter, &[extension])
            .set_file_name(default_name)
            .save_file()
        else {
            return;
        };
        let path = if path.extension().is_none() {
            path.with_extension(extension)
        } else {
            path
        };
        let file_stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if binary
            && (file_stem != lir_binary_writer::document_name(file_stem)
                || !path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("lir")))
        {
            self.status =
                "Имя файла ЛИРА должно содержать до 30 символов и одну точку перед .lir".into();
            return;
        }
        let mesh = mesh.clone();
        let contours = self.contours.clone();
        let materials = self.materials.clone();
        let library = self.stiffnesses.for_variant(self.stiffness_variant);
        let cases = self.load_cases.clone();
        let combinations = if binary {
            self.combinations.clone()
        } else {
            Vec::new()
        };
        let settings = self.support_height.clone();
        let gravity = self.gravity;
        let step = self.mesh_built_size;
        let title = if binary {
            file_stem.to_owned()
        } else {
            self.project_path
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .unwrap_or("Rconcrete FEM")
                .to_owned()
        };
        let (tx, rx) = mpsc::channel();
        let stage = std::sync::Arc::new(std::sync::Mutex::new("Подготовка модели".to_owned()));
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.lira_export_job = Some(Job {
            rx,
            stage: stage.clone(),
            cancel: cancel.clone(),
            start: Instant::now(),
        });
        let ctx = ctx.clone();
        crate::plan_trace::platform::spawn(move || {
            crate::plan_trace::fem::progress::install_cancel(cancel);
            let repaint = ctx.clone();
            crate::plan_trace::fem::progress::install(move |label, _| {
                *stage.lock().unwrap() = label;
                repaint.request_repaint();
            });
            let result = (|| -> Result<String, String> {
                let contours = mesh.calculation_sources(&contours)?;
                crate::plan_trace::fem::progress::stage("Экспорт ЛИРА: сборка модели и нагрузок");
                use crate::plan_trace::fem::{lira_model_with_line_projection, LiraLineProjection};
                let line_projection = if binary {
                    LiraLineProjection::NearestNode
                } else {
                    LiraLineProjection::Consistent
                };
                let (mut scene, loads) = lira_model_with_line_projection(
                    &mesh,
                    &contours,
                    &materials,
                    &cases,
                    gravity,
                    step,
                    &settings,
                    line_projection,
                )?;
                if mesh.building.is_none() && !settings.enabled {
                    for &node in mesh
                        .support_boundary
                        .iter()
                        .filter(|(id, _)| !settings.columns.contains_key(id))
                        .flat_map(|(_, nodes)| nodes)
                    {
                        scene.fixed.extend([3 * node, 3 * node + 1, 3 * node + 2]);
                    }
                }
                crate::plan_trace::fem::progress::check_cancel()?;
                crate::plan_trace::fem::progress::stage("Экспорт ЛИРА: подготовка АЖТ");
                let rigid = crate::plan_trace::columns::rigid(&contours, &settings, &mesh, &scene);
                let expected = crate::plan_trace::columns::rigid_joints(
                    &contours,
                    &settings,
                    mesh.building.as_ref().map(|d| &d.layout),
                    Some(&scene),
                    mesh.building.as_ref().map_or(500., |d| d.wall_mesh_step),
                )
                .len();
                if rigid.len() != expected {
                    return Err("Не найдены ведущие узлы АЖТ. Перестройте сетку".into());
                }
                let rigid =
                    crate::plan_trace::columns::append_contour_rigid_links(rigid, &mesh, &scene)?;
                crate::plan_trace::fem::progress::stage(
                    "Экспорт ЛИРА: формирование расчётной схемы",
                );
                let (c1, horizontal) =
                    crate::plan_trace::fem::lira_foundation(&mesh, &contours, gravity)?;
                let owners = lira_export::element_owners(&scene, &mesh, &contours, step)?;
                let blocks = lira_export::object_block_ids(&owners);
                let section_ids = lira_export::element_section_ids(&owners, &library, binary);
                let mut export = crate::plan_trace::lira_export::encode_with_section_ids(
                    &scene,
                    &loads,
                    &cases,
                    gravity,
                    &title,
                    &rigid,
                    &horizontal,
                    Some(&section_ids),
                )?;
                crate::plan_trace::lira_export::append_foundation(
                    &mut export,
                    &scene,
                    &c1,
                    gravity,
                )?;
                crate::plan_trace::fem::progress::check_cancel()?;
                if binary {
                    crate::plan_trace::fem::progress::stage("Экспорт ЛИРА: кодирование LIR");
                    let combinations = lira_combinations(&cases, &combinations)?;
                    let bytes = lir_binary_writer::write_mesh_with_blocks(
                        &export.text,
                        &title,
                        &export.section_styles(&library),
                        &combinations,
                        &blocks,
                        crate::plan_trace::fem::progress::check_cancel,
                    )?;
                    crate::plan_trace::fem::progress::check_cancel()?;
                    crate::plan_trace::platform::write(&path, bytes)
                        .map_err(|e| format!("Не удалось сохранить LIR: {e}"))?;
                    return Ok(format!(
                        "Экспорт ЛИРА LIR: {} узлов, {} КЭ, {} АЖТ, {} загружений, {} РСН · {}",
                        export.nodes,
                        export.elements,
                        export.rigid_bodies,
                        cases.len(),
                        combinations.columns.len(),
                        path.display()
                    ));
                }
                crate::plan_trace::fem::progress::stage("Экспорт ЛИРА: кодирование TXT");
                let (bytes, _, errors) = encoding_rs::WINDOWS_1251.encode(&export.text);
                if errors {
                    return Err(
                        "Имена содержат символы вне Windows-1251. Переименуйте загружения/проект"
                            .into(),
                    );
                }
                crate::plan_trace::fem::progress::check_cancel()?;
                crate::plan_trace::fem::progress::stage("Экспорт ЛИРА: запись файла");
                let mut metadata = crate::plan_trace::lira_export::material_metadata(
                    &export, &library, &contours, &title, gravity,
                );
                lira_export::append_object_blocks(&mut metadata, &blocks)?;
                crate::plan_trace::platform::write(
                    &path.with_extension("ald"),
                    metadata.as_bytes(),
                )
                .map_err(|e| format!("Не удалось сохранить комментарии жёсткостей ALD: {e}"))?;
                crate::plan_trace::platform::write(&path, bytes)
                    .map_err(|e| format!("Не удалось сохранить TXT: {e}"))?;
                Ok(format!(
                    "Экспорт ЛИРА TXT + ALD: {} узлов, {} КЭ, {} АЖТ, {} загружений · {}",
                    export.nodes,
                    export.elements,
                    export.rigid_bodies,
                    cases.len(),
                    path.display()
                ))
            })();
            #[cfg(target_arch = "wasm32")]
            {
                crate::plan_trace::fem::progress::install_cancel(std::sync::Arc::new(
                    std::sync::atomic::AtomicBool::new(false),
                ));
                crate::plan_trace::fem::progress::install(|_, _| {});
            }
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn poll_lira_export(&mut self) {
        let Some(job) = &self.lira_export_job else {
            return;
        };
        let result = match job.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Фоновый экспорт завершился без результата".into()))
            }
        };
        if let Some(result) = result {
            let elapsed = job.start.elapsed().as_secs_f64();
            self.lira_export_job = None;
            self.status = match result {
                Ok(message) => format!("{message} · {elapsed:.1} с"),
                Err(error) => format!("Экспорт ЛИРА: {error}"),
            };
        }
    }
    pub(super) fn lira_export_progress(&self, ui: &mut egui::Ui) {
        if let Some(job) = &self.lira_export_job {
            let stopping = job.cancel.load(std::sync::atomic::Ordering::Relaxed);
            let label = if stopping {
                "Остановка экспорта…".into()
            } else {
                job.stage.lock().unwrap().clone()
            };
            ui.add(egui::ProgressBar::new(0.).animate(false).text(format!(
                "{label} · {:.1} с",
                job.start.elapsed().as_secs_f64()
            )));
            if ui
                .add_enabled(!stopping, egui::Button::new("Остановить экспорт"))
                .clicked()
            {
                job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}
