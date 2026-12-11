use mini_fem_dwg_reader::plain_text::{normalize, TextLimits, Warning};
#[path = "data/legacy_decode_text.rs"]
mod legacy;
#[test]
fn established_dxf_plain_text_meaning_is_retained() {
    for input in [
        "обычный текст",
        r"{nested {text} group}",
        r"\U+0421\U+0442\U+0435\U+043D\U+044B",
        r"a\Pb\~c\\d",
        r"{\fArial|b0|i0;\W.9;\H2x;AB}",
        r"\Lunderline\l \Ooverline\o",
    ] {
        assert_eq!(
            normalize(input, &TextLimits::default()).unwrap().text,
            legacy::decode_text(input)
        );
    }
}
#[test]
fn explicit_improvements_over_existing_dxf_helper() {
    let input = r"before\Zkeep;after";
    assert_eq!(legacy::decode_text(input), "beforeafter");
    let v = normalize(input, &TextLimits::default()).unwrap();
    assert_eq!(v.text, input);
    assert_eq!(v.warnings[&Warning::UnknownEscape('Z')], 1);
    assert_eq!(legacy::decode_text(r"\{A\}"), "");
    assert_eq!(
        normalize(r"\{A\}", &TextLimits::default()).unwrap().text,
        "{A}"
    );
    assert_eq!(legacy::decode_text(r"\U+D83D\U+DE00"), "");
    assert_eq!(
        normalize(r"\U+D83D\U+DE00", &TextLimits::default())
            .unwrap()
            .text,
        "😀"
    );
    assert_eq!(legacy::decode_text("%%c12"), "%%c12");
    assert_eq!(
        normalize("%%c12", &TextLimits::default()).unwrap().text,
        "∅12"
    );
}
#[test]
fn long_unknown_stream_remains_linear_and_bounded() {
    let input = r"\Ztext;".repeat(10_000);
    let n = normalize(&input, &TextLimits::default()).unwrap();
    assert_eq!(n.text, input);
    assert_eq!(n.warnings[&Warning::UnknownEscape('Z')], 10_000);
    let limits = TextLimits {
        max_commands: 1000,
        ..TextLimits::default()
    };
    assert!(normalize(&input, &limits).is_err());
}
