//! Experimental writer for an existing PLAXIS 3D model's uniform surface loads.
//! An existing unmeshed native project supplies geometry and structural state.
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

const VERSION: &[u8] = b"*** PLAXIS BINARY XML ***\r\nFileFormatVersion=2\r\n";
const SURFACE_PATH: [&str; 7] = [
    "project",
    "model",
    "geometry",
    "surfaces",
    "surface",
    "userfeatures",
    "surfaceload",
];
const POLYGON_PATH: [&str; 7] = [
    "project",
    "model",
    "geometry",
    "surfaces",
    "polygon",
    "userfeatures",
    "surfaceload",
];

type Result<T> = std::result::Result<T, String>;

struct Section<'a> {
    name: &'a str,
    data: &'a [u8],
}

fn read<const N: usize>(data: &[u8], offset: usize) -> Result<[u8; N]> {
    data.get(offset..offset.saturating_add(N))
        .and_then(|slice| slice.try_into().ok())
        .ok_or_else(|| format!("Truncated PLXML field at offset {offset}"))
}

fn offset(data: &[u8], at: usize) -> Result<usize> {
    usize::try_from(u64::from_le_bytes(read(data, at)?))
        .map_err(|_| "PLXML offset exceeds the supported range".to_owned())
}

fn atom(data: &[u8], cursor: &mut usize) -> Result<std::ops::Range<usize>> {
    let n = offset(data, *cursor)?;
    let start = *cursor + 8;
    let end = start
        .checked_add(n)
        .filter(|end| *end <= data.len())
        .ok_or("Invalid PLXML record length")?;
    *cursor = end;
    Ok(start..end)
}

fn split(data: &[u8]) -> Result<(&[u8], Vec<Section<'_>>)> {
    if !data.starts_with(VERSION) {
        return Err("Expected a PLAXIS 3D binary XML version 2 file".into());
    }
    let end = data
        .iter()
        .position(|b| *b == 0x1a)
        .ok_or("Missing PLXML header end")?
        + 1;
    let header = &data[..end];
    if !header
        .windows(b"ApplicationName=Plaxis3DInput.exe".len())
        .any(|field| field == b"ApplicationName=Plaxis3DInput.exe")
    {
        return Err("Expected PLAXIS 3D Input source data".into());
    }
    let mut cursor = end;
    let mut sections: Vec<Section<'_>> = Vec::new();
    while cursor < data.len() {
        let name = std::str::from_utf8(&data[atom(data, &mut cursor)?])
            .map_err(|_| "Invalid PLXML section name")?;
        let payload = &data[atom(data, &mut cursor)?];
        if sections.iter().any(|section| section.name == name)
            || data.get(cursor..cursor + 2) != Some(b"\r\n")
        {
            return Err(format!("Invalid or duplicate PLXML section {name}"));
        }
        sections.push(Section {
            name,
            data: payload,
        });
        cursor += 2;
    }
    Ok((header, sections))
}

fn section<'a>(sections: &[Section<'a>], name: &str) -> Result<&'a [u8]> {
    sections
        .iter()
        .find(|part| part.name == name)
        .map(|part| part.data)
        .ok_or_else(|| format!("Missing PLXML section {name}"))
}

fn scale_state(raw: &[u8], factor: f64) -> Result<(Vec<u8>, Vec<f64>)> {
    let (header, sections) = split(raw)?;
    let mut elements = section(&sections, "Elements")?.to_vec();
    let mut doubles = section(&sections, "DataDouble")?.to_vec();
    let hierarchy = section(&sections, "ElementsHierarchy")?;
    let names = section(&sections, "Names")?;
    if elements.len() % 17 != 0
        || hierarchy.len() % 12 != 0
        || elements.len() / 17 != hierarchy.len() / 12
        || doubles.len() % 8 != 0
    {
        return Err("Inconsistent PLXML section sizes".into());
    }
    let mut parent_stack: Vec<(&str, u32)> = Vec::new();
    let mut originals = Vec::new();
    for (index, item) in hierarchy.chunks_exact(12).enumerate() {
        let at = index * 17;
        let position = u32::from_le_bytes(read(item, 0)?) as usize;
        if position != at {
            return Err("Unsupported PLXML element order".into());
        }
        let mut name_offset = offset(&elements, at)?;
        let name = std::str::from_utf8(&names[atom(names, &mut name_offset)?])
            .map_err(|_| "Invalid PLXML element name")?;
        while parent_stack
            .last()
            .is_some_and(|(_, remaining)| *remaining == 0)
        {
            parent_stack.pop();
        }
        if let Some((_, remaining)) = parent_stack.last_mut() {
            *remaining -= 1;
        } else if index != 0 {
            return Err("Unexpected PLXML root element".into());
        }
        let exact_surface_path = parent_stack.iter().map(|p| p.0);
        let children = u32::from_le_bytes(read(item, 8)?);
        if name == "sigz"
            && (exact_surface_path.clone().eq(SURFACE_PATH) || exact_surface_path.eq(POLYGON_PATH))
        {
            if elements[at + 8] != 4 || children != 0 {
                return Err("Unsupported PLXML surface load value".into());
            }
            let old = f64::from_le_bytes(read(&doubles, offset(&elements, at + 9)?)?);
            let new = old * factor;
            if !old.is_finite() || !new.is_finite() {
                return Err("Nonfinite vertical surface intensity".into());
            }
            originals.push(old / 1000.0);
            let destination = (doubles.len() as u64).to_le_bytes();
            elements[at + 9..at + 17].copy_from_slice(&destination);
            doubles.extend_from_slice(&new.to_le_bytes());
        }
        if children != 0 {
            parent_stack.push((name, children));
        }
    }
    if parent_stack.iter().any(|(_, remaining)| *remaining != 0) || originals.is_empty() {
        return Err("Invalid hierarchy or no supported top-level surface loads".into());
    }
    let mut output = Vec::with_capacity(raw.len() + originals.len() * 8);
    output.extend_from_slice(header);
    for part in sections {
        let data = match part.name {
            "Elements" => &elements,
            "DataDouble" => &doubles,
            _ => part.data,
        };
        output.extend_from_slice(&(part.name.len() as u64).to_le_bytes());
        output.extend_from_slice(part.name.as_bytes());
        output.extend_from_slice(&(data.len() as u64).to_le_bytes());
        output.extend_from_slice(data);
        output.extend_from_slice(b"\r\n");
    }
    Ok((output, originals))
}

fn scale_history(history: &str, factor: f64, mut originals: Vec<f64>) -> Result<String> {
    if !history.contains("\"UnitLength\" \"m\"") || !history.contains("\"UnitForce\" \"kN\"") {
        return Err("Source command history must explicitly use m and kN".into());
    }
    let mut found = Vec::new();
    let mut output = String::with_capacity(history.len());
    for line in history.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        if text.starts_with("_surfload ") || text.starts_with("surfload ") {
            let (command, tail) = text
                .rsplit_once(" \"sigz\" ")
                .ok_or("Unsupported surface load in project history")?;
            let old: f64 = tail
                .parse()
                .map_err(|_| "Invalid intensity in project history")?;
            let new = old * factor;
            if !old.is_finite() || !new.is_finite() {
                return Err("Nonfinite intensity in project history".into());
            }
            found.push(old);
            output.push_str(command);
            output.push_str(" \"sigz\" ");
            output.push_str(&new.to_string());
            output.push_str(&line[text.len()..]);
        } else {
            output.push_str(line);
        }
    }
    found.sort_unstable_by(f64::total_cmp);
    originals.sort_unstable_by(f64::total_cmp);
    if found.len() != originals.len()
        || found
            .iter()
            .zip(originals)
            .any(|(a, b)| (*a - b).abs() > 1e-8 * b.abs().max(1.0))
    {
        return Err("PLXML intensities and command history disagree".into());
    }
    Ok(output)
}

fn write_new(source: &Path, dest: &Path, factor: f64) -> Result<usize> {
    if source.extension().and_then(|s| s.to_str()) != Some("p3d")
        || dest.extension().and_then(|s| s.to_str()) != Some("p3d")
        || !factor.is_finite()
        || factor <= 0.0
    {
        return Err("Use two .p3d paths and a finite positive multiplier".into());
    }
    let source_data = source.with_extension("p3dat");
    if source_data.join("data.mesh.plxml").exists()
        || source_data.join("data.lastmeshmetrics").exists()
    {
        return Err("This prototype requires an unmeshed source project".into());
    }
    let read_err = |error: std::io::Error| error.to_string();
    let state = fs::read(source_data.join("data.plxml")).map_err(read_err)?;
    let history = fs::read_to_string(source).map_err(read_err)?;
    let (new_state, originals) = scale_state(&state, factor)?;
    let count = originals.len();
    let new_history = scale_history(&history, factor, originals)?;

    let dest_data = dest.with_extension("p3dat");
    fs::create_dir(&dest_data).map_err(read_err)?;
    let state_path = dest_data.join("data.plxml");
    if let Err(error) = fs::write(&state_path, new_state) {
        let _ = fs::remove_file(&state_path);
        let _ = fs::remove_dir(&dest_data);
        return Err(error.to_string());
    }
    let result = OpenOptions::new().create_new(true).write(true).open(dest);
    let mut out = match result {
        Ok(file) => file,
        Err(error) => {
            let _ = fs::remove_file(&state_path);
            let _ = fs::remove_dir(&dest_data);
            return Err(error.to_string());
        }
    };
    if let Err(error) = out.write_all(new_history.as_bytes()) {
        drop(out);
        let _ = fs::remove_file(dest);
        let _ = fs::remove_file(&state_path);
        let _ = fs::remove_dir(&dest_data);
        return Err(error.to_string());
    }
    Ok(count)
}

fn main() -> std::process::ExitCode {
    let arguments: Vec<_> = env::args_os().skip(1).collect();
    let [input, output, factor] = arguments.as_slice() else {
        eprintln!("Usage: plaxis_offline_writer source.p3d output.p3d intensity_multiplier");
        return std::process::ExitCode::FAILURE;
    };
    let Some(factor) = factor.to_str().and_then(|s| s.parse().ok()) else {
        eprintln!("Invalid intensity multiplier");
        return std::process::ExitCode::FAILURE;
    };
    let started = std::time::Instant::now();
    match write_new(&PathBuf::from(input), &PathBuf::from(output), factor) {
        Ok(n) => {
            println!(
                "Wrote {n} surface loads in {:.6} s",
                started.elapsed().as_secs_f64()
            );
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
