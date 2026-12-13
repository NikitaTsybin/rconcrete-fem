#[test]
fn records_are_not_lines_and_node_identity_is_preserved() {
    let g=parse("(0/1; Тест/)(1/10 7 1 2/42 2 1 2 3/44 3 1 2 3 4/56 8 5/)(4/0 0 0/1 0 0/0 1 0/1 1 0/0 0 0/)").unwrap();
    assert_eq!(g.nodes.len(), 5);
    assert_eq!(g.elements.len(), 4);
    assert_eq!(g.nodes[4].id, 5);
    assert_eq!(g.nodes[0].xyz, g.nodes[4].xyz);
    assert_eq!(g.elements[2].nodes, vec![1, 2, 3, 4]);
    assert_eq!(g.elements[0].stiffness, 7);
}
#[test]
fn rejects_invalid_geometry_without_silent_renumbering() {
    assert!(parse("(4/0 0 0//1 0 0/)(1/10 1 1 3/)").is_err());
    assert!(parse("(4/0 0 0/)(1/10 1 1 2/)").is_err());
    assert!(parse("(4/NaN 0 0/)(1/56 1 1/)").is_err());
    assert!(parse("(4/0 0 0/)(1/42 1 1/)").is_err());
    assert!(parse("(4/0 0 0/)").is_err());
}
#[test]
fn skipped_types_keep_original_element_numbers() {
    let g = parse("(4/1D0 2,5 -3e0/)(1/999 1 1/56 2 1/)").unwrap();
    assert_eq!(g.elements[0].id, 2);
    assert_eq!(g.skipped[&999], 1);
    assert_eq!(g.nodes[0].xyz, [1., 2.5, -3.]);
}
