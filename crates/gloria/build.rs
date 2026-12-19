//! Compile the files of the bindings (`src/js/*.js`) with the engine, and write their code to
//! `OUT_DIR/bindings.snapshot` (docs/js-engine-design.md, section 2c, "The code from the build"). `js/mod.rs` includes
//! the bytes, and the engines decode the code: no engine parses or compiles the files at run time.

use std::path::Path;

fn main() {
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("Cargo gives the directory")).join("src/js");
    let mut files: Vec<_> = std::fs::read_dir(&dir).expect("src/js is a directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "js")).collect();
    files.sort();
    // A new file changes `mod.rs`, which includes it.
    println!("cargo:rerun-if-changed=src/js/mod.rs");
    let mut texts: Vec<&'static str> = Vec::new();
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        texts.push(String::leak(std::fs::read_to_string(f).expect("a file of the bindings is UTF-8 text")));
    }
    let (data, errors) = gloria_js::snapshot::encode(&texts);
    // A file without code compiles at run time, as before, and the test `the_first_install_compiles_no_file` fails.
    for (i, e) in errors {
        println!("cargo:warning={}: {e}", files[i].display());
    }
    let out = Path::new(&std::env::var("OUT_DIR").expect("Cargo gives OUT_DIR")).join("bindings.snapshot");
    std::fs::write(out, data).expect("OUT_DIR is writable");
}
