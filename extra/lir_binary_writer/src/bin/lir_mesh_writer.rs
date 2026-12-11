use std::{env, fs, io::Write, path::Path};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [input, output] = args.as_slice() else {
        return Err("Usage: lir_mesh_writer scheme.txt scheme.lir".into());
    };
    let output = Path::new(output);
    let name = output
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or("Invalid LIR filename")?;
    if output.extension().is_none_or(|part| part != "lir")
        || name != lir_binary_writer::document_name(name)
    {
        return Err("Use an .lir filename with a single dot and up to 30 Windows-1251 characters before .lir".into());
    }
    let text = fs::read(input)?;
    let (text, _, _) = encoding_rs::WINDOWS_1251.decode(&text);
    let text = text.replace("\r\n", "\n");
    let start = std::time::Instant::now();
    let data = lir_binary_writer::write_mesh_with_progress(&text, name, || Ok(()))?;
    fs::File::create_new(output)?.write_all(&data)?;
    println!(
        "{} bytes in {:.2} s",
        data.len(),
        start.elapsed().as_secs_f64()
    );
    Ok(())
}
