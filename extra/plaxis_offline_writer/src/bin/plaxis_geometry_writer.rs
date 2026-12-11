use plaxis_offline_writer::project;
use std::{env, fs, io::Write, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = env::args_os().skip(1).collect::<Vec<_>>();
    let [source, output] = arguments.as_slice() else {
        return Err("Usage: plaxis_geometry_writer model.txt model.p3d".into());
    };
    let started = std::time::Instant::now();
    let output = PathBuf::from(output);
    if output.extension().and_then(|s| s.to_str()) != Some("p3d") || output.exists() {
        return Err("A new .p3d output path is required".into());
    }
    let source = fs::read_to_string(source)?;
    let name = output
        .file_stem()
        .and_then(|v| v.to_str())
        .filter(|name| !name.contains('.'))
        .ok_or("Use a project filename with a single dot before .p3d")?;
    let native = project::encode(&source, name)?;
    let data = output.with_extension("p3dat");
    fs::create_dir(&data)?;
    fs::write(data.join("data.plxml"), &native.xml)?;
    fs::File::create_new(&output)?.write_all(project::project_history())?;
    println!(
        "{:.3} s, {} plates, {} beams, {} surface loads, {} line loads",
        started.elapsed().as_secs_f64(),
        native.plates,
        native.beams,
        native.area_loads,
        native.line_loads
    );
    Ok(())
}
