//! Exercise the real CLI with a private records directory and a stand-in for gh.

use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

struct Repo(PathBuf);

impl Repo {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("gh-tui-todo-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let gh = dir.join("gh");
        fs::write(
            &gh,
            r#"#!/bin/sh
echo "$*" >> calls
if [ "$1" = config ]; then echo ann; exit 0; fi
case "$*" in
    *'search(query:'*) cat "$FIXTURES/merged.json"; exit ;;
    *'issues(states:'*) cat "$FIXTURES/issues.json"; exit ;;
    *'api graphql'*) cat "$FIXTURES/rocket.json"; exit ;;
esac
cat > request
if [ -e refuse ]; then printf '\033[31mPermission denied\033[0m\n' >&2; exit 1; fi
if [ -e broken ]; then echo '{}'; exit 0; fi
if [ -e probe ] && [ -z "$PROBE" ]; then
    export PROBE=1
    timeout 5 "$GH_TUI" -R acme/rocket todo issue T1
    [ "$?" = 1 ] || exit 1
    timeout 5 "$GH_TUI" -R acme/rocket todo edit T1 --title Changed
    [ "$?" = 1 ] || exit 1
    timeout 5 "$GH_TUI" -R acme/rocket note 1 --text Other --basis issue.0 || exit 1
fi
echo '{"number":120, "title":"Test", "html_url":"https://github.com/acme/rocket/issues/120",
       "user":{"login":"ann"}, "author_association":"OWNER",
       "created_at":"2026-12-20T09:00:00Z", "updated_at":"2026-12-20T09:00:00Z"}'
"#,
        )
        .unwrap();
        fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
        Self(dir)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = self.gh_tui();
        cmd.arg("todo").args(args);
        cmd
    }

    fn gh_tui(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gh-tui"));
        cmd.current_dir(&self.0)
            .env_clear()
            .env("GH_TUI", env!("CARGO_BIN_EXE_gh-tui"))
            .env("XDG_DATA_HOME", &self.0)
            .env(
                "PATH",
                format!("{}:{}", self.0.display(), std::env::var("PATH").unwrap()),
            )
            .env("USER", "local")
            .env(
                "FIXTURES",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"),
            )
            .args(["-R", "acme/rocket"]);
        cmd
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        assert!(out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn fail(&self, args: &[&str]) -> String {
        let out = self.command(args).output().unwrap();
        assert!(!out.status.success(), "{args:?} {out:?}");
        String::from_utf8(out.stderr).unwrap()
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    fn records(&self) -> Value {
        serde_json::from_str(&self.read("gh-tui/acme/rocket.json")).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn todos_keep_their_ids_and_history_across_commands() {
    let repo = Repo::new("life");
    assert_eq!(
        repo.run(&["add", "Ask", "--note", "Private", "--by", "cy"]),
        "T1\n"
    );
    let records = repo.records();
    let todo = &records["todos"]["1"];
    assert_eq!(
        todo,
        &json!({"title":"Ask", "note":"Private", "by":"cy", "at":todo["at"], "done":null, "issue":null})
    );
    todo["at"]
        .as_str()
        .unwrap()
        .parse::<jiff::Timestamp>()
        .unwrap();
    assert_eq!(records["next_todo"], 2);
    repo.run(&["edit", "T1", "--title", "Follow up", "--note", "new"]);
    repo.run(&["done", "T1"]);
    assert_eq!(repo.run(&["list", "--json"]).trim(), "[]");
    let all: Value = serde_json::from_str(&repo.run(&["list", "--all", "--json"])).unwrap();
    assert_eq!(all[0]["id"], "T1");
    assert_eq!(all[0]["title"], "Follow up");
    assert_eq!(all[0]["note"], "new");
    assert_eq!(all[0]["at"], todo["at"]);
    assert!(all[0]["done"].is_string());
    repo.run(&["done", "T1", "--undo"]);
    assert!(repo.run(&["list"]).contains("Follow up"));
    repo.run(&["remove", "T1"]);
    assert_eq!(repo.run(&["add", "Next", "--by", "me"]), "T2\n");
    assert!(!repo.0.join("calls").exists());
}

#[test]
fn the_default_author_comes_from_offline_gh_config_or_me() {
    let repo = Repo::new("author");
    repo.run(&["add", "One"]);
    assert_eq!(repo.records()["todos"]["1"]["by"], "ann");
    let status = repo
        .command(&["add", "Two"])
        .env("GH_TOKEN", "test")
        .output()
        .unwrap()
        .status;
    assert!(status.success());
    assert_eq!(repo.records()["todos"]["2"]["by"], "@me");
    assert_eq!(repo.read("calls"), "config get -h github.com user\n");
}

#[test]
fn invalid_changes_leave_the_todo_alone() {
    let repo = Repo::new("invalid");
    repo.run(&["add", "One", "--by", "ann"]);
    let before = repo.records();
    for args in [
        &["add", "  ", "--by", "ann"][..],
        &["done", "1"],
        &["done", "#1"],
        &["done", "T0"],
        &["remove", "T2"],
        &["edit", "T1"],
        &["edit", "T1", "--title", "two\nlines"],
        &["link", "T1"],
        &["link", "T1", "0"],
        &["link", "T1", "2", "--remove"],
        &["issue", "T2"],
    ] {
        repo.fail(args);
    }
    assert_eq!(repo.records(), before);
    repo.run(&["done", "T1"]);
    repo.fail(&["issue", "T1"]);
    repo.fail(&["link", "T1", "2"]);
    assert!(!repo.0.join("calls").exists());
}

#[test]
fn a_todo_and_a_pull_request_can_share_a_number_but_never_a_note() {
    let repo = Repo::new("legacy");
    let dir = repo.0.join("gh-tui/acme");
    fs::create_dir_all(&dir).unwrap();
    let old = json!({"records":{"1":{
        "note":"On the PR", "by":"cy", "at":"2026-12-20T09:00:00Z", "basis":"1234567.0"
    }}});
    fs::write(dir.join("rocket.json"), old.to_string()).unwrap();
    assert_eq!(
        repo.run(&["add", "One", "--note", "Private", "--by", "ann"]),
        "T1\n"
    );
    assert!(repo.fail(&["link", "T1", "1"]).contains("pull request"));
    repo.run(&["done", "T1"]);
    repo.run(&["remove", "T1"]);
    assert_eq!(repo.records()["records"], old["records"]);
}

#[test]
fn linking_is_offline_and_keeps_both_notes_once() {
    let repo = Repo::new("link");
    for title in ["First", "Second"] {
        repo.run(&["add", title, "--note", title, "--by", "ann"]);
    }
    repo.run(&["edit", "T1", "--note", "First\n\nDetails"]);
    repo.run(&["link", "T1", "1"]);
    assert_eq!(repo.records()["records"]["1"]["note"], "First\n\nDetails");
    repo.fail(&["link", "T2", "1"]);
    repo.fail(&["edit", "T1", "--title", "Changed"]);
    repo.fail(&["issue", "T1"]);
    repo.run(&["link", "T1", "--remove"]);
    repo.run(&["link", "T1", "1"]);
    repo.run(&["link", "T1", "--remove"]);
    repo.run(&["link", "T2", "1"]);
    repo.run(&["link", "T2", "--remove"]);
    repo.run(&["link", "T2", "1"]);
    let records = repo.records();
    assert_eq!(
        records["records"]["1"]["note"],
        "First\n\nDetails\n\nSecond"
    );
    assert_eq!(records["todos"]["2"]["issue"], 1);
    assert_eq!(records["todos"]["2"]["note"], "Second");
    assert!(!repo.run(&["list"]).contains("Second"));
    assert!(repo.run(&["list", "--all"]).contains("#1"));
    assert!(!repo.0.join("calls").exists());
}

#[test]
fn repeated_done_does_not_replace_the_records_file_or_reset_retention() {
    let repo = Repo::new("noop");
    repo.run(&["add", "One", "--by", "ann"]);
    repo.run(&["done", "T1"]);
    let path = repo.0.join("gh-tui/acme/rocket.json");
    let before = fs::metadata(&path).unwrap();
    assert_eq!(before.mode() & 0o077, 0);
    repo.run(&["done", "T1"]);
    assert_eq!(before.ino(), fs::metadata(&path).unwrap().ino());
}

#[test]
fn concurrent_adds_never_reuse_ids_or_lose_todos() {
    let repo = Repo::new("concurrent");
    let children: Vec<_> = (0..12)
        .map(|i| {
            repo.command(&["add", &format!("Task {i}"), "--by", "ann"])
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let mut ids = Vec::new();
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{out:?}");
        ids.push(String::from_utf8(out.stdout).unwrap());
    }
    for i in 1..=12 {
        assert!(ids.contains(&format!("T{i}\n")));
    }
    assert_eq!(repo.records()["todos"].as_object().unwrap().len(), 12);
}

#[test]
fn issue_posts_the_title_and_body_once_while_other_notes_can_still_change() {
    let repo = Repo::new("issue");
    let note = "Local\n\"detail\" @/tmp/secret";
    repo.run(&["add", "Test", "--note", note, "--by", "cy"]);
    fs::write(repo.0.join("probe"), "").unwrap();
    assert_eq!(repo.run(&["issue", "T1"]), "120\n");
    repo.fail(&["issue", "T1"]);
    assert_eq!(
        repo.read("calls"),
        "api --method POST repos/acme/rocket/issues --input -\n"
    );
    let sent: Value = serde_json::from_str(&repo.read("request")).unwrap();
    assert_eq!(sent, json!({"title":"Test", "body":note}));
    let records = repo.records();
    assert_eq!(records["records"]["1"]["note"], "Other");
    assert_eq!(records["records"]["120"]["note"], note);
    assert_eq!(records["records"]["120"]["basis"], "issue.0");
    assert_eq!(records["todos"]["1"]["issue"], 120);
    assert_eq!(records["todos"]["1"]["title"], "Test");
}

#[test]
fn a_refusal_or_invalid_response_leaves_the_todo_intact() {
    for mode in ["refuse", "broken"] {
        let repo = Repo::new(mode);
        repo.run(&["add", "Test", "--by", "cy"]);
        let before = repo.records();
        fs::write(repo.0.join(mode), "").unwrap();
        let err = repo.fail(&["issue", "T1"]);
        if mode == "refuse" {
            assert!(
                err.contains("Permission denied") && !err.contains('\x1b'),
                "{err}"
            );
        } else {
            assert!(err.contains("GitHub"), "{err}");
        }
        assert_eq!(repo.records(), before);
        assert_eq!(repo.read("calls").lines().count(), 1);
    }
}

#[test]
fn a_failed_local_link_after_a_post_tells_how_to_recover() {
    let repo = Repo::new("recover");
    repo.run(&["add", "First", "--by", "cy"]);
    repo.run(&["link", "T1", "120"]);
    repo.run(&["add", "Second", "--by", "cy"]);
    let err = repo.fail(&["issue", "T2"]);
    assert!(
        err.contains("#120") && err.contains("todo link T2 120"),
        "{err}"
    );
    assert!(repo.records()["todos"]["2"]["issue"].is_null());
    assert_eq!(repo.read("calls").lines().count(), 1);
}

#[test]
fn list_units_filters_local_todos_and_their_issues() {
    let repo = Repo::new("list-units");
    let list = |filter: &str| {
        let out = repo
            .gh_tui()
            .args(["list", "--units", "--filter", filter])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    repo.run(&["add", "Call cy", "--note", "Private"]);
    let open = list("is:todo stage:todo todo.by:@me todo.title:call todo.note:private");
    assert!(open.contains("T1") && open.contains("Call cy"), "{open}");
    repo.run(&["link", "T1", "88"]);
    let linked = list("has:todo -is:todo todo.note:private");
    assert!(
        linked.contains("#88") && linked.contains("IMU drift"),
        "{linked}"
    );
    assert!(!linked.contains("Private"));
}
