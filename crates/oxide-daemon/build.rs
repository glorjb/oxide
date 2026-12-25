//! Compiles the whole `ui/` folder into the program, so Oxide ships as one file.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

/// Folders and files that are only for development.
const SKIP: &[&str] = &["test", "package.json"];

fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if SKIP.contains(&rel.as_str()) {
            continue;
        }
        if path.is_dir() {
            walk(&path, root, out)?;
        } else {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let var = |name| env::var(name).map_err(io::Error::other);
    let ui = fs::canonicalize(Path::new(&var("CARGO_MANIFEST_DIR")?).join("../../ui"))?;
    println!("cargo:rerun-if-changed={}", ui.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut files = Vec::new();
    walk(&ui, &ui, &mut files)?;
    files.sort();
    let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (name, path) in &files {
        code.push_str(&format!("    ({name:?}, include_bytes!({:?})),\n", path.display().to_string()));
    }
    code.push_str("];\n");
    fs::write(Path::new(&var("OUT_DIR")?).join("ui_files.rs"), code)
}
