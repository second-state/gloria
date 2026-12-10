//! docs/embedding.md quotes the example program `examples/minimal_host.rs`. This test compares each quoted block
//! with the file, so that the guide and the program do not differ.

const GUIDE: &str = include_str!("../../../docs/embedding.md");
const EXAMPLE: &str = include_str!("../examples/minimal_host.rs");

/// The text between the two marks `// [name]` of the example.
fn block_of_example(name: &str) -> String {
    let mark = format!("// [{name}]\n");
    let mut parts = EXAMPLE.split(mark.as_str());
    let (_, block) = (parts.next(), parts.next().unwrap_or_else(|| panic!("the example has no block {name}")));
    assert!(parts.next().is_some(), "the block {name} has no end mark");
    // The end mark can have spaces before it.
    block.trim_end_matches(' ').to_string()
}

#[test]
fn the_guide_quotes_the_example() {
    let mut count = 0;
    for part in GUIDE.split("<!-- minimal_host: ").skip(1) {
        let (name, rest) = part.split_once(" -->\n```rust\n").expect("a quoted block starts with a rust fence");
        let (quoted, _) = rest.split_once("```").expect("a quoted block ends");
        assert_eq!(quoted, block_of_example(name), "the block {name} of the guide is not the block of the example");
        count += 1;
    }
    assert_eq!(count, 7);
}
