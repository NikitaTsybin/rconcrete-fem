//! External read-only regression for fractional background scale, ODA5.4.1
//! §20.4.46 p149 (BL is a documentation typo; DXF MTEXT group45 is a double).
//! The private drawing is not copied/distributed; its path is supplied at runtime.
use mini_fem_dwg_reader::{read_drawing, Limits};

#[test]
#[ignore = "requires explicit DWG_BACKGROUND_FIXTURE; see VALIDATION.md"]
fn external_r2018_fractional_mtext_background_preserves_complete_drawing() {
    let bytes = std::fs::read(
        std::env::var_os("DWG_BACKGROUND_FIXTURE").expect("explicit external fixture path"),
    )
    .unwrap();
    assert_eq!(bytes.len(), 966_082);
    let drawing = read_drawing(&bytes, &Limits::default()).unwrap();
    assert_eq!(drawing.object_count, 19_279);
    assert_eq!(drawing.mtexts.len(), 1479);
    assert_eq!(drawing.hatches.len(), 261);
    assert!(drawing.skipped_features.is_empty());
    assert_eq!(
        drawing
            .modelspace_instances(&Limits::default())
            .unwrap()
            .len(),
        11_328
    );
    let text = drawing
        .mtexts
        .iter()
        .find(|t| t.info.handle == 0x2e02)
        .unwrap();
    assert_eq!(text.background_flags, Some(3));
    assert_eq!(text.background.as_ref().unwrap().scale, 1.25);
    assert!(!text.text.to_utf8().unwrap().is_empty());
}
