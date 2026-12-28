use std::path::{Path, PathBuf};

const EXCLUDED: &[&str] = &["crates/cordless-send/src/tvpipe"];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if EXCLUDED.iter().any(|e| path.ends_with(e)) {
            continue;
        }
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn workspace_follows_the_comment_rules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["crates", "tools"] {
        sources(&root.join(dir), &mut files);
    }
    assert!(!files.is_empty());
    let mut found = Vec::new();
    for file in files {
        let crate_root = file.ends_with("src/lib.rs")
            || file.ends_with("src/main.rs")
            || file.parent().is_some_and(|p| p.ends_with("examples"));
        let source = std::fs::read_to_string(&file).unwrap();
        let name = file.strip_prefix(&root).unwrap().display().to_string();
        match crate::check(&source, crate_root) {
            Ok(lines) => found.extend(lines.iter().map(|l| format!("{name}:{l}"))),
            Err(e) => found.push(format!("{name}: {e}")),
        }
    }
    assert!(
        found.is_empty(),
        "comments only on public items, constants and file headers:\n{}",
        found.join("\n")
    );
}
