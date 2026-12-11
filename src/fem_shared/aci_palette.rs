//! ACI display palette. Verified against Autodesk AutoCAD 2021's documented
//! EntityColor.LookUpRgb API (256 entries); no CAD dependency at runtime.
pub(super) fn rgb(index: u16) -> [u8; 3] {
    const BASIC: [[u8; 3]; 10] = [
        [0, 0, 0],
        [255, 0, 0],
        [255, 255, 0],
        [0, 255, 0],
        [0, 255, 255],
        [0, 0, 255],
        [255, 0, 255],
        [255, 255, 255],
        [128, 128, 128],
        [192, 192, 192],
    ];
    if index < 10 {
        return BASIC[index as usize];
    }
    if index > 255 {
        return [255; 3];
    }
    if index >= 250 {
        let v = (51 + (index - 250) * 204 / 5) as u8;
        return [v; 3];
    }
    let hue = (index - 10) / 10;
    let shade = (index - 10) % 10;
    let value = [255u16, 204, 153, 127, 76][(shade / 2) as usize];
    let rise = value * (hue % 4) / 4;
    let fall = value * (4 - hue % 4) / 4;
    let channels = match hue / 4 {
        0 => [value, rise, 0],
        1 => [fall, value, 0],
        2 => [0, value, rise],
        3 => [0, fall, value],
        4 => [rise, 0, value],
        _ => [value, 0, fall],
    };
    channels.map(|c| {
        if shade % 2 == 0 {
            c as u8
        } else {
            ((c + value) / 2) as u8
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_indices_match_autocad_2021_entity_color_lookup_rgb() {
        let mut digest = 14695981039346656037u64;
        for i in 0..256 {
            for c in super::rgb(i) {
                digest = (digest ^ c as u64).wrapping_mul(1099511628211);
            }
        }
        // Independent read-only SDK output, not calculated by the implementation.
        assert_eq!(digest, 0x56820d9c28c8376d);
        assert_eq!(super::rgb(12), [204, 0, 0]);
        assert_eq!(super::rgb(251), [91; 3]);
    }
}
