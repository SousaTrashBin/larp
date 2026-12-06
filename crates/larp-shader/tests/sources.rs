//! What identifies the translator (`larp_shader::SOURCES`, part of every
//! kept translation's key) is made of every source of the crate but the
//! data entries of the rules by hash and the files only tests compile
//! (`src_hash::keyed_files`, the walk `build.rs` makes).
//!
//! Here, not in `src/`: a test there is left out of the key by
//! `src_hash::canonical` anyway, but this one reads the folder as the build
//! script does.

#[path = "../src_hash.rs"]
#[allow(dead_code)]
mod src_hash;

use std::path::Path;

/// What a file of data entries begins with (`emit/by_hash/`, and
/// `emit/sites/table.rs`): each program's key takes its own entries, not
/// the translator's.
const DATA_ENTRIES: &str = "// The entries of ";

#[test]
fn the_key_holds_every_source_but_the_data_entries_and_test_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let keyed: Vec<String> = src_hash::keyed_files(root)
        .unwrap()
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(keyed.len().to_string(), larp_shader::SOURCE_FILES, "build.rs walked other files");
    assert_eq!(src_hash::digest(root, &keyed.iter().map(Into::into).collect::<Vec<_>>()).unwrap(), larp_shader::SOURCES);
    for name in &keyed {
        let text = std::fs::read_to_string(root.join(name)).unwrap();
        assert!(!text.starts_with(DATA_ENTRIES), "{name}: data entries are not the translator's sources");
    }
    for name in ["src/emit/lower.rs", "src/emit/mod.rs", "src/lib.rs", "src/emit/bitcode/opt.rs"] {
        assert!(keyed.iter().any(|k| k == name), "{name} not keyed");
    }
    assert!(!keyed.iter().any(|k| k == "src/emit/buffer_tests.rs"), "buffer tests in the translator's key");
    assert!(!keyed.iter().any(|k| k.starts_with("src/emit/by_hash/") || k == "src/emit/sites/table.rs"));
}

/// Only a module its parent declares with `#[cfg(test)]` is exempt: the
/// buffer tests are; a module the translator compiles is not, even one that
/// holds `#[cfg(test)]` blocks of its own (`emit/lower.rs`).
#[test]
fn only_modules_declared_for_tests_are_left_out() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(src_hash::test_only(&src, "emit/buffer_tests.rs"));
    for name in ["emit/lower.rs", "emit/mod.rs", "lib.rs", "emit/bitcode/opt.rs"] {
        assert!(!src_hash::test_only(&src, name), "{name}");
    }
}
