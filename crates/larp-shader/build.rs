//! `LARP_SHADER_SOURCES`: the digest of the translator's sources as the
//! shader cache keys on them (`src_hash.rs`, `larp_shader::SOURCES`):
//! every `.rs` file under `src`, without comments, doc comments and
//! `#[cfg(test)]` items, but the data files of the rules by hash
//! (`emit/by_hash/*.rs` and `emit/sites/table.rs`), which each program's
//! key takes what applies to it of (`emit::rules_for`), and the modules only
//! tests compile (`src_hash::test_only`). With no `rerun-if-changed` line
//! this runs again whenever a file of the package changes.

#[path = "src_hash.rs"]
mod src_hash;

fn main() {
    let root = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let files = src_hash::keyed_files(&root).expect("larp-shader sources");
    let digest = src_hash::digest(&root, &files).expect("larp-shader sources read");
    println!("cargo:rustc-env=LARP_SHADER_SOURCES={digest}");
    println!("cargo:rustc-env=LARP_SHADER_SOURCE_FILES={}", files.len());
}
