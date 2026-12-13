//! Controlled SPF 2021 write experiment, not an exporter for arbitrary models.
//! Uses a lab-created native seed; retains unparsed document/library records.
//! Build: rustc --edition 2024 scripts/spf_binary_probe.rs -o target/spf-probe.exe
//! Run: target/spf-probe.exe INPUT_NATIVE_SEED.spf OUTPUT_NEW.spf
//! Byte generation uses Rust std only; no SAPFIR API, Python or installed DLLs.
use std::{fs, io::Write, path::Path};

type Result<T> = std::result::Result<T, String>;
const BEGIN: &[u8] = b"TagSyncBegin";
const END: &[u8] = b"TagSyncEnd  ";

fn u32_at(data: &[u8], p: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(p..p + 4)
            .ok_or("Truncated SPF")?
            .try_into()
            .unwrap(),
    ))
}
fn set_u32(data: &mut [u8], p: usize, value: u32) -> Result<()> {
    data.get_mut(p..p + 4)
        .ok_or("Write outside SPF")?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}
fn set_f64(data: &mut [u8], p: usize, value: f64) -> Result<()> {
    if !value.is_finite() {
        return Err("Non-finite SPF value".into());
    }
    data.get_mut(p..p + 8)
        .ok_or("Write outside SPF")?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
fn checksum(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
#[derive(Clone, Copy)]
struct Record {
    start: usize,
    end: usize,
}

fn record_named(data: &[u8], name: &str, tm: u32) -> Result<Record> {
    let text = utf16(name);
    let hits: Vec<_> = data
        .windows(text.len())
        .enumerate()
        .filter_map(|(i, v)| {
            if v != text {
                return None;
            }
            let start = data[..i].windows(BEGIN.len()).rposition(|v| v == BEGIN)?;
            (u32_at(data, start + 12).ok() == Some(6) && u32_at(data, start + 16).ok() == Some(tm))
                .then_some(i)
        })
        .collect();
    if hits.len() != 1 {
        return Err(format!("Expected one seed object {name}"));
    }
    let at = hits[0];
    let start = data[..at]
        .windows(BEGIN.len())
        .rposition(|v| v == BEGIN)
        .ok_or("Missing record begin")?;
    let end = data[at..]
        .windows(END.len())
        .position(|v| v == END)
        .ok_or("Missing record end")?
        + at
        + 16;
    if u32_at(data, start + 12)? != 6
        || u32_at(data, start + 16)? != tm
        || u32_at(data, end - 4)? != 6
    {
        return Err(format!("Wrong native type for {name}"));
    }
    Ok(Record { start, end })
}
fn first_poly(data: &[u8], record: Record, segments: u32) -> Result<usize> {
    let mut found = Vec::new();
    for p in record.start + 16..record.end.saturating_sub(82) {
        if u32_at(data, p)? == 4
            && u32_at(data, p + 4)? == 2
            && u32_at(data, p + 66)? == segments
            && data.get(p + 70..p + 82) == Some(&[1, 0, 0, 0, 7, 0, 0, 0, 2, 0, 0, 0])
            && p + 72 + segments as usize * 128 <= record.end - 16
        {
            found.push(p);
        }
    }
    match found.as_slice() {
        [p] => Ok(*p),
        _ => Err("Ambiguous seed polyline".into()),
    }
}
fn poly_points(data: &mut [u8], p: usize, points: &[[f64; 3]], segments: usize) -> Result<()> {
    for i in 0..segments {
        for (off, point) in [(30, points[i]), (54, points[(i + 1) % points.len()])] {
            for (axis, v) in point.into_iter().enumerate() {
                set_f64(data, p + 70 + i * 128 + off + axis * 8, v)?;
            }
        }
    }
    Ok(())
}
fn rename_equal_length(data: &mut [u8], old: &str, new: &str) -> Result<()> {
    let (old, new) = (utf16(old), utf16(new));
    if old.len() != new.len() {
        return Err("This experiment only changes equal-length names".into());
    }
    let hits: Vec<_> = data
        .windows(old.len())
        .enumerate()
        .filter_map(|(i, s)| (s == old).then_some(i))
        .collect();
    if hits.is_empty() {
        return Err("Name absent from seed".into());
    }
    for p in hits {
        data[p..p + new.len()].copy_from_slice(&new);
    }
    Ok(())
}

/// Produces a controlled two-storey test: two slabs, two walls and one X load.
/// The whole-file guard prevents using these measured offsets on another SPF.
pub fn generate(seed: &[u8]) -> Result<Vec<u8>> {
    // The fingerprint detects an accidental seed mismatch; it is not authentication.
    if seed.len() != 307632 || checksum(seed) != SEED_CHECKSUM {
        return Err(
            "Unsupported seed. Requires the exact lab-created native-seed.spf, not a user project"
                .into(),
        );
    }
    let mut out = seed.to_vec();
    let mut floors = Vec::new();
    for (name, base, height) in [("LAB Floor A", 0., 4.2), ("LAB Floor B", 4.2, 3.6)] {
        let record = record_named(seed, name, 4)?;
        // In this measured storey version, the comment and five f64 values
        // precede the versioned child array. Other versions are not accepted.
        let p = record.start + 158;
        set_f64(&mut out, p, base)?;
        set_f64(&mut out, p + 8, height)?;
        set_f64(&mut out, p + 24, height)?;
        floors.push(record.start);
    }
    let slab = [[0., 0., 0.], [8.5, 0., 0.], [8.5, 5.25, 0.], [0., 5.25, 0.]];
    for name in ["LAB Slab A", "LAB Slab B"] {
        let record = record_named(seed, name, 11)?;
        let p = first_poly(seed, record, 4)?;
        poly_points(&mut out, p, &slab, 4)?;
        set_f64(&mut out, p - 8, 0.25)?;
    }
    let wall = record_named(seed, "LAB Wall A", 10)?;
    let p = first_poly(seed, wall, 1)?;
    poly_points(&mut out, p, &[[0., 0., 0.], [8.5, 0., 0.]], 1)?;
    set_u32(&mut out, p - 4, u32_at(seed, p - 4)? | 0x200000 | 0x48)?;
    for (off, value) in [(0, 0.3), (8, 0.3), (16, 4.2), (24, 4.2), (32, 0.), (40, 0.)] {
        set_f64(&mut out, p + 200 + off, value)?;
    }
    let load = record_named(seed, "LAB Load A", 21)?;
    let p = first_poly(seed, load, 4)?;
    poly_points(
        &mut out,
        p,
        &[[1., 1., 0.], [7., 1., 0.], [7., 4., 0.], [1., 4., 0.]],
        4,
    )?;
    let payload = load.start + 160;
    for (off, value) in [(0, 3.75), (8, 3.75), (96, 1.), (104, 0.), (112, 0.)] {
        set_f64(&mut out, payload + off, value)?;
    }
    for (a, b) in [
        ("LAB Floor A", "FEM Floor 1"),
        ("LAB Floor B", "FEM Floor 2"),
        ("LAB Slab A", "FEM Slab 1"),
        ("LAB Slab B", "FEM Slab 2"),
        ("LAB Wall A", "FEM Wall 1"),
        ("LAB Load A", "FEM Wind A"),
    ] {
        rename_equal_length(&mut out, a, b)?;
    }
    // Clone a measured wall record and assign a new physical object ID.
    let mut added = out[wall.start..wall.end].to_vec();
    let local_p = first_poly(
        &added,
        Record {
            start: 0,
            end: added.len(),
        },
        1,
    )?;
    added[122..130].copy_from_slice(&10u64.to_le_bytes());
    rename_equal_length(&mut added, "FEM Wall 1", "FEM Wall 2")?;
    set_f64(&mut added, local_p + 216, 3.6)?;
    set_f64(&mut added, local_p + 224, 3.6)?;
    poly_points(&mut added, local_p, &[[0., 5.25, 0.], [8.5, 5.25, 0.]], 1)?;
    if u32_at(&out, floors[1] + 204)? != 2 {
        return Err("Unexpected child count".into());
    }
    set_u32(&mut out, floors[1] + 204, 3)?;
    // Native create/delete/save control isolated this document-wide maximum ID.
    // Loading the new wall without advancing it causes the next native object
    // to reuse ID 10, even though the file opens and displays correctly.
    let root = seed
        .windows(16)
        .position(|s| s == b"TagSyncBegin\x02\0\0\0")
        .ok_or("Missing model root")?;
    if u32_at(seed, root + 82)? != 9 {
        return Err("Unexpected native ID counter".into());
    }
    set_u32(&mut out, root + 82, 10)?;
    // Insert before the storey's own trailer, immediately after its last child.
    // Inserting before TagSyncEnd alone is insufficient: SAPFIR skips that object.
    out.splice(load.end..load.end, added);
    Ok(out)
}

const SEED_CHECKSUM: u64 = 0x1cc93a475e574ade;

fn main() {
    let result = (|| -> Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if args.len() != 2 {
            return Err("Usage: spf-probe INPUT_NATIVE_SEED.spf OUTPUT_NEW.spf".into());
        }
        if Path::new(&args[0]) == Path::new(&args[1]) {
            return Err("Never overwrite the source seed".into());
        }
        let input = fs::read(&args[0]).map_err(|e| e.to_string())?;
        let bytes = generate(&input)?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&args[1])
            .map_err(|e| e.to_string())?;
        file.write_all(&bytes).map_err(|e| e.to_string())?;
        println!(
            "Wrote {} bytes: controlled template experiment, not general SPF export",
            bytes.len()
        );
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arbitrary_files_and_corrupt_seeds_are_rejected() {
        assert!(generate(b"not SPF").is_err());
        assert!(generate(&vec![0; 307632]).is_err());
    }
    #[test]
    #[ignore = "requires MINI_FEM_SPF_WRITE_SEED"]
    fn measured_fixture_reproduces_native_verified_output() {
        let path =
            std::env::var_os("MINI_FEM_SPF_WRITE_SEED").expect("set MINI_FEM_SPF_WRITE_SEED");
        let seed = fs::read(path).unwrap();
        let out = generate(&seed).unwrap();
        assert_eq!(out.len(), seed.len() + 1136);
        if let Some(path) = std::env::var_os("MINI_FEM_SPF_WRITE_EXPECTED") {
            assert_eq!(out, fs::read(path).unwrap());
        }
        let mut corrupt = seed;
        corrupt[100] ^= 1;
        assert!(generate(&corrupt).is_err());
    }
}
