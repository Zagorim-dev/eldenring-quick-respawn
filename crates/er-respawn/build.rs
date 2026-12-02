//! Embeds the cover shader source without comments or indentation, which keeps the DLL smaller.

use std::{env, fs, path::Path};

const SHADERS: [&str; 3] = ["common.hlsl", "grace.hlsl", "gate.hlsl"];

/// The line without its `//` comment (a `//` inside a string literal is kept).
fn code(line: &str) -> &str {
    let mut in_string = false;
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_string = !in_string,
            b'/' if !in_string && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn main() {
    let dir = Path::new("src/cover/shaders");
    let mut out = String::new();
    for name in SHADERS {
        let path = dir.join(name);
        println!("cargo::rerun-if-changed={}", path.display());
        let source = fs::read_to_string(&path).expect("shader source is readable");
        for line in source.lines() {
            let line = code(line).trim();
            if !line.is_empty() {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let dest = Path::new(&env::var("OUT_DIR").expect("OUT_DIR is set")).join("cover.hlsl");
    fs::write(dest, out).expect("stripped shader source is writable");
}
