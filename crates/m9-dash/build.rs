use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            let web_path = rel.to_string_lossy().replace('\\', "/");
            out.push((web_path, path));
        }
    }
}

fn write_asset_fn(
    f: &mut fs::File,
    fn_name: &str,
    dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files = Vec::new();
    if dir.exists() {
        collect_files(dir, dir, &mut files);
    }

    writeln!(
        f,
        "pub fn {fn_name}(path: &str) -> Option<&'static [u8]> {{"
    )?;
    if files.is_empty() {
        writeln!(f, "    let _ = path;")?;
        writeln!(f, "    None")?;
    } else {
        writeln!(f, "    match path {{")?;
        for (rel, full) in &files {
            let abs = fs::canonicalize(full)?;
            let abs_str = abs.to_string_lossy().replace('\\', "/");
            writeln!(f, "        {rel:?} => Some(include_bytes!({abs_str:?})),")?;
        }
        writeln!(f, "        _ => None,")?;
        writeln!(f, "    }}")?;
    }
    writeln!(f, "}}")?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_dir = PathBuf::from(env::var("OUT_DIR")?);
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .ok_or("cannot locate workspace root")?;

    let dest = out_dir.join("embedded_assets.rs");
    let mut f = fs::File::create(&dest)?;

    write_asset_fn(
        &mut f,
        "get_frontend_asset",
        &workspace_root.join("frontend").join("dist"),
    )?;
    write_asset_fn(
        &mut f,
        "get_docs_asset",
        &workspace_root.join("docs").join("dist"),
    )?;
    write_asset_fn(
        &mut f,
        "get_blueprint_asset",
        &manifest_dir.join("blueprints"),
    )?;

    Ok(())
}
