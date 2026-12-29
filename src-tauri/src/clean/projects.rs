//! Rebuildable folders inside the projects in ~/src: Cargo `target`, `node_modules`, `.svelte-kit`.
//! `dist`, `build` and `.venv` are left alone: they are small, may be in use (unpacked browser
//! extensions), and can't always be recreated exactly.

use super::{Cat, Pending};
use crate::safety;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Folder that holds the projects, relative to home.
const ROOT: &str = "src";
/// How deep inside a project to look.
const MAX_DEPTH: usize = 4;
const LOCKFILES: &[&str] = &["bun.lock", "bun.lockb", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"];

/// One item per project. `open` lists files running processes have loaded.
pub(super) fn scan(home: &Path, open: &[PathBuf]) -> Vec<Pending> {
    subdirs(&home.join(ROOT))
        .into_iter()
        .filter_map(|project| {
            let mut paths = Vec::new();
            find(&project, MAX_DEPTH, &mut paths);
            paths.retain(|p| safety::check(p, home).is_ok());
            if paths.is_empty() {
                return None;
            }
            let name = project.file_name()?.to_string_lossy().to_string();
            let in_use = open.iter().any(|f| paths.iter().any(|p| f.starts_with(p)));
            Some(Pending {
                id: format!("project:{name}"),
                category: Cat::Projects,
                label: name,
                paths,
                recommended: true,
                blocked_reason: in_use.then(|| "In use".to_string()),
            })
        })
        .collect()
}

/// Real (not symlinked) child folders, sorted.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn find(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for d in subdirs(dir) {
        let name = d.file_name().unwrap_or_default().to_string_lossy();
        if is_rebuildable(dir, &name) {
            out.push(d);
        } else if depth > 0 && !name.starts_with('.') && name != "node_modules" {
            find(&d, depth - 1, out);
        }
    }
}

/// The name alone is not enough: the files that recreate the folder must sit next to it.
fn is_rebuildable(parent: &Path, name: &str) -> bool {
    let has = |f: &str| parent.join(f).is_file();
    match name {
        // Cargo writes CACHEDIR.TAG into every target folder it creates.
        "target" => has("Cargo.toml") && has("target/CACHEDIR.TAG"),
        "node_modules" => has("package.json") && LOCKFILES.iter().any(|l| has(l)),
        ".svelte-kit" => has("svelte.config.js") || has("svelte.config.ts"),
        _ => false,
    }
}

/// Executables and libraries loaded by running processes (dev builds, dev servers, compilers).
pub(super) fn open_files() -> Vec<PathBuf> {
    // lsof exits non-zero when some processes can't be read; its output is still good.
    Command::new("/usr/sbin/lsof")
        .args(["-w", "-d", "txt", "-Fn"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.strip_prefix('n'))
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn home(files: &[&str]) -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let h = t.path().canonicalize().unwrap();
        for f in files {
            let p = h.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"x").unwrap();
        }
        (t, h)
    }

    #[test]
    fn finds_rebuildable_folders() {
        let (_t, h) = home(&[
            "src/app/package.json",
            "src/app/bun.lock",
            "src/app/node_modules/dep/package.json",
            "src/app/svelte.config.js",
            "src/app/.svelte-kit/x",
            "src/app/dist/x",
            "src/app/src-tauri/Cargo.toml",
            "src/app/src-tauri/target/CACHEDIR.TAG",
        ]);
        let items = scan(&h, &[]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "project:app");
        assert!(items[0].recommended && items[0].blocked_reason.is_none());
        let a = h.join("src/app");
        assert_eq!(items[0].paths, vec![a.join(".svelte-kit"), a.join("node_modules"), a.join("src-tauri/target")]);
    }

    #[test]
    fn skips_lookalikes() {
        let (_t, h) = home(&[
            // No Cargo.toml, no CACHEDIR.TAG, no lockfile, outside ~/src.
            "src/a/target/CACHEDIR.TAG",
            "src/b/Cargo.toml",
            "src/b/target/notes.txt",
            "src/c/package.json",
            "src/c/node_modules/x",
            "other/Cargo.toml",
            "other/target/CACHEDIR.TAG",
        ]);
        assert!(scan(&h, &[]).is_empty());
    }

    #[test]
    fn running_build_blocks_project() {
        let (_t, h) = home(&["src/app/Cargo.toml", "src/app/target/CACHEDIR.TAG"]);
        let items = scan(&h, &[h.join("src/app/target/debug/app")]);
        assert_eq!(items[0].blocked_reason.as_deref(), Some("In use"));
    }
}
