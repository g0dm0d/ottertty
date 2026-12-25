//! Names the build after its sources, so that a window can tell that the server is another one.
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = vec![root.join("Cargo.lock")];
    for krate in fs::read_dir(root.join("crates")).into_iter().flatten().flatten() {
        collect(&krate.path().join("src"), &mut files);
    }
    files.sort();
    let mut hash = DefaultHasher::new();
    for f in &files {
        println!("cargo::rerun-if-changed={}", f.display());
        (f.strip_prefix(&root).ok(), fs::read(f).ok()).hash(&mut hash);
    }
    println!("cargo::rustc-env=OTTERTTY_BUILD={:016x}", hash.finish());
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    // A new file changes its folder.
    println!("cargo::rerun-if-changed={}", dir.display());
    for f in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = f.path();
        if path.is_dir() { collect(&path, files) } else { files.push(path) }
    }
}
