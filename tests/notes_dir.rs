//! Runs `plugins/notes-dir` on a folder of notes made for each test, and reads its replies
//! as gh-tui does. The plugin needs bash, jq and GNU find. Where they are missing, or the
//! plugin is, as in the Nix build, which copies only what Cargo reads, the tests say so and
//! pass.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gh_tui::plugins::{Hue, Reply};

fn plugin() -> Option<PathBuf> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/notes-dir/gh-tui-notes-dir");
    let jq = Command::new("jq").arg("--version").output();
    if script.exists() && jq.is_ok_and(|out| out.status.success()) {
        Some(script)
    } else {
        eprintln!("skipped: plugins/notes-dir or jq is not here");
        None
    }
}

/// A notes root for one test, with the files `files` gives by path, each written the
/// number of hours ago it gives. `None` writes a picture.
fn root(name: &str, files: &[(&str, Option<&str>, u64)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("gh-tui-notes-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for &(path, text, hours) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        match text {
            Some(text) => std::fs::write(&path, text).unwrap(),
            None => std::fs::write(&path, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap(),
        }
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(hours * 3600);
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(when).unwrap();
    }
    root
}

/// The plugin's reply to `action` about `request`, with notes in `root` and the home
/// folder at `home`.
fn run(script: &Path, root: &Path, home: &Path, action: &str, request: &str) -> Reply {
    let mut child = Command::new(script)
        .arg(action)
        .env("GH_TUI_NOTES_ROOT", root)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stdout)))
}

const FILES: &[(&str, Option<&str>, u64)] = &[
    (
        "acme/Rocket/PR-114/rust-review-74b430d.md",
        Some("# Review\n"),
        48,
    ),
    (
        "acme/Rocket/PR-114/review-comments.md",
        Some("# Comments\n"),
        5,
    ),
    ("acme/Rocket/PR-114/fixes.patch", Some("-a\n+b\n"), 72),
    ("acme/Rocket/PR-114/run.log", Some("ok\n"), 1),
    (
        "acme/Rocket/PR-114/lanes/soundness.md",
        Some("# Soundness\n"),
        0,
    ),
    ("acme/Rocket/PR-114/evidence/screen.png", None, 2),
    ("acme/Rocket/PR-114/.hidden/x.md", Some("no\n"), 0),
    ("acme/Rocket/Issue-93/triage.md", Some("# Triage\n"), 30),
];

#[test]
fn show_marks_each_item_with_a_folder_and_lists_its_files_in_order() {
    let Some(script) = plugin() else { return };
    let root = root("show", FILES);
    let request = r#"{"protocol": 1, "repo": "Acme/rocket", "action": "show",
        "prs": [{"pr": {"number": 114}, "data": null}, {"pr": {"number": 7}, "data": null}],
        "issues": [{"issue": {"number": 93}, "data": null}]}"#;
    let reply = run(&script, &root, &root, "show", request);
    assert_eq!(
        reply.show.keys().copied().collect::<Vec<_>>(),
        [93, 114],
        "#7 has no folder"
    );
    let pr = &reply.show[&114];
    assert_eq!(pr.mark, Some('≡'));
    assert_eq!(pr.color, Some(Hue::Subtext));
    assert_eq!(pr.line, "6 files, newest 0 s ago");
    let rows: Vec<(&str, &str, Option<Hue>)> = pr
        .rows
        .iter()
        .map(|row| (row.text.as_str(), row.detail.as_str(), row.color))
        .collect();
    assert_eq!(
        rows,
        [
            ("review-comments", "5 h", None),
            ("rust-review-74b430d", "2 d", None),
            ("run.log", "1 h", Some(Hue::Overlay)),
            ("fixes.patch", "3 d", Some(Hue::Overlay)),
            ("lanes/soundness", "0 s", None),
            ("1 file that is not text", "", Some(Hue::Overlay)),
        ],
        "the top of the folder first, Markdown first, newest first, and no hidden file"
    );
    assert_eq!(reply.show[&93].line, "1 file, newest 1 d ago");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn open_reads_the_issue_then_each_pull_request_on_the_part_in_focus() {
    let Some(script) = plugin() else { return };
    let root = root("open", FILES);
    let request = r#"{"protocol": 1, "repo": "acme/rocket", "action": "open", "focus": 114,
        "prs": [{"pr": {"number": 114}, "data": null}],
        "issues": [{"issue": {"number": 93}, "data": null}]}"#;
    let reply = run(&script, &root, &root, "open", request);
    let reader = reply.reader.expect("a reader");
    assert_eq!(reader.title, "Notes on #93 and #114");
    let labels: Vec<&str> = reader.tabs.iter().map(|tab| tab.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "#93 triage",
            "#114 review-comments",
            "#114 rust-review-74b430d",
            "#114 run.log",
            "#114 fixes.patch",
            "#114 lanes/soundness",
        ],
        "no picture"
    );
    assert_eq!(reader.open, 1, "the first file of #114, in focus");
    assert_eq!(
        reader.tabs[5].path,
        root.join("acme/Rocket/PR-114/lanes/soundness.md")
    );

    let one = r#"{"protocol": 1, "repo": "acme/rocket", "action": "open", "focus": 93,
        "prs": [], "issues": [{"issue": {"number": 93}, "data": null}]}"#;
    let reader = run(&script, &root, &root, "open", one).reader.unwrap();
    assert_eq!(reader.title, "Notes on #93");
    assert_eq!(reader.tabs[0].label, "triage", "one item: no number");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn open_names_the_folder_it_looked_in_when_there_is_none() {
    let Some(script) = plugin() else { return };
    let home = std::env::temp_dir().join(format!("gh-tui-notes-home-{}", std::process::id()));
    let root = home.join("notes/projects");
    std::fs::create_dir_all(&root).unwrap();
    let request = r#"{"protocol": 1, "repo": "Acme/Rocket", "action": "open", "focus": 7,
        "prs": [{"pr": {"number": 7}, "data": null}], "issues": []}"#;
    let reply = run(&script, &root, &home, "open", request);
    assert_eq!(reply.reader, None);
    assert_eq!(
        reply.message.as_deref(),
        Some("No notes folder: looked in ~/notes/projects/acme/Rocket/PR-7")
    );
    std::fs::remove_dir_all(home).unwrap();
}
