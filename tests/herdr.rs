//! Runs `plugins/herdr` with a fake `herdr` and a fake `ssh` first on `PATH`. The fake herdr
//! prints the tabs, panes and workspaces each test gives it, and the fake ssh runs the
//! command it is given here. With git checkouts made for the test, it reads the plugin's
//! replies as gh-tui does. The plugin needs bash, jq, git and timeout. Where they are
//! missing, or the plugin is, as in the Nix build, which copies only what Cargo reads, the
//! tests say so and pass.

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gh_tui::plugins::{Hue, Reply, Tone};
use serde_json::{Value, json};

/// Answers as herdr 0.9.5 does, from the JSON files beside it, and writes each call to
/// `calls`. Like herdr, it writes an error to stderr and fails. With no `tabs.json`, it
/// prints nothing, as when herdr is not running. With `--machine ID`, it answers from the
/// folder `ID`, and hangs when that folder has a file `hang`. With no folder `ID`, it says
/// that it does not know the machine, as herdr does, in plain text.
const HERDR: &str = r#"#!/usr/bin/env bash
dir=$(dirname "$0")
echo "$*" >>"$dir/calls"
if [[ $1 == --machine ]]; then
  if [[ ! -d $dir/$2 ]]; then
    echo "error: unknown machine '$2'; use \`herdr machine list\`" >&2
    exit 2
  fi
  dir=$dir/$2
  shift 2
  [[ -e $dir/hang ]] && exec sleep 30
fi
case "$1 $2" in
  "--help ") echo "Config: $dir/config.toml" ;;
  "tab list") cat "$dir/tabs.json" 2>/dev/null ;;
  "pane list") cat "$dir/panes.json" 2>/dev/null ;;
  "workspace list") cat "$dir/workspaces.json" 2>/dev/null ;;
  "machine list") cat "$dir/machines.json" 2>/dev/null || echo '[]' ;;
  "tab get")
    [[ -e $dir/tabs.json ]] || exit 1
    answer=$(jq -c --arg id "$3" '[.result.tabs[] | select(.tab_id == $id)] | first
      | if . == null then {error: {code: "tab_not_found", message: "tab \($id) not found"}}
        else {result: {tab: .}} end' "$dir/tabs.json")
    if [[ $answer == '{"error"'* ]]; then
      echo "$answer" >&2
      exit 1
    fi
    echo "$answer" ;;
  "agent list") cat "$dir/agents.json" 2>/dev/null ;;
  "agent focus") jq --arg id "$3" '{result: {agent: (.result.agents[] | select(.pane_id == $id))}}' "$dir/agents.json" ;;
  "tab create") cat "$dir/created.json" 2>/dev/null ;;
  "pane run") [[ ! -e $dir/run-fails ]] ;;
  "tab focus") echo '{"result": {}}' ;;
  *)
    echo '{"error": {"message": "the fake herdr does not know this"}}' >&2
    exit 1 ;;
esac
"#;

/// Runs its last argument, the remote command, on this machine, and writes each call to
/// `ssh-calls`.
const SSH: &str = r#"#!/usr/bin/env bash
echo "$*" >>"$(dirname "$0")/ssh-calls"
exec bash -c "${@: -1}"
"#;

/// A folder for one test, with the fake herdr in `bin` and the checkouts the test makes.
struct Herdr {
    root: PathBuf,
    script: PathBuf,
}

impl Herdr {
    fn new(name: &str) -> Option<Self> {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins/herdr/gh-tui-herdr");
        let works = |program: &str| {
            Command::new(program)
                .arg("--version")
                .output()
                .is_ok_and(|out| out.status.success())
        };
        if !script.exists() || !works("jq") || !works("git") {
            eprintln!("skipped: plugins/herdr, jq or git is not here");
            return None;
        }
        let root = std::env::temp_dir().join(format!("gh-tui-herdr-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, text) in [("herdr", HERDR), ("ssh", SSH)] {
            std::fs::write(bin.join(name), text).unwrap();
            std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let herdr = Self { root, script };
        herdr.write(
            "workspaces.json",
            json!({"result": {"workspaces": [{"workspace_id": "w1", "label": "rocket"}]}}),
        );
        Some(herdr)
    }

    /// A folder in no checkout.
    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.root.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A git checkout whose `origin` is `remote`.
    fn checkout(&self, name: &str, remote: &str) -> PathBuf {
        let folder = self.folder(name);
        for args in [&["init", "-q"][..], &["remote", "add", "origin", remote]] {
            let status = git().arg("-C").arg(&folder).args(args).status().unwrap();
            assert!(status.success(), "git {args:?}");
        }
        folder
    }

    /// Writes `file` beside the fake herdr, or for a saved machine in `ID/file`.
    fn write(&self, file: &str, json: Value) {
        let path = self.root.join("bin").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, json.to_string()).unwrap();
    }

    fn tabs(&self, tabs: Value) {
        self.write("tabs.json", json!({"result": {"tabs": tabs}}));
    }

    fn panes(&self, panes: Value) {
        self.write("panes.json", json!({"result": {"panes": panes}}));
    }

    /// What the fake herdr was asked, one call to a line.
    fn calls(&self) -> String {
        std::fs::read_to_string(self.root.join("bin/calls")).unwrap_or_default()
    }

    /// What the fake ssh was asked to run, one call to a line.
    fn ssh_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("bin/ssh-calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The plugin's reply to `action` about `request`.
    fn run(&self, action: &str, request: Value) -> Reply {
        let path = std::env::join_paths(
            std::iter::once(self.root.join("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let mut child = git_env(Command::new(&self.script))
            .arg(action)
            .env("PATH", path)
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("XDG_DATA_HOME", self.root.join("data"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(request.to_string().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stdout)))
    }
}

impl Drop for Herdr {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Git without the user's config, which could rewrite remote URLs.
fn git_env(command: Command) -> Command {
    let mut command = command;
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

fn git() -> Command {
    git_env(Command::new("git"))
}

fn tab(id: &str, label: &str) -> Value {
    json!({"tab_id": id, "label": label, "workspace_id": "w1", "agent_status": "working"})
}

fn pane(tab: &str, cwd: &Path) -> Value {
    json!({"tab_id": tab, "cwd": cwd, "foreground_cwd": cwd})
}

/// A request about issues of acme/rocket, each with the data the plugin keeps about it.
fn request(action: &str, issues: &[(u64, Value)]) -> Value {
    let issues: Vec<Value> = issues
        .iter()
        .map(|(number, data)| {
            json!({"issue": {"number": number,
                             "url": format!("https://github.com/acme/rocket/issues/{number}")},
                   "data": data})
        })
        .collect();
    json!({"protocol": 1, "repo": "acme/rocket", "action": action, "prs": [], "issues": issues})
}

fn agent(tab: &str, cwd: &Path, name: &str, id: &str) -> Value {
    json!({"tab_id": tab, "pane_id": "w1:p2", "cwd": cwd, "agent": name,
           "agent_session": {"agent": name, "kind": "id", "value": id,
                             "source": format!("herdr:{name}")}})
}

fn linked(reply: &Reply) -> Vec<u64> {
    reply.data.keys().copied().collect()
}

#[test]
fn show_links_an_item_to_the_tab_named_after_it_in_a_checkout() {
    let Some(herdr) = Herdr::new("show-one") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t3", "#896")]));
    herdr.panes(json!([pane("w1:t3", &rocket)]));
    let mut request = request("show", &[(896, Value::Null)]);
    request["prs"] = json!([{"pr": {"number": 897}, "data": null}]);
    let reply = herdr.run("show", request);
    assert_eq!(reply.data[&896], json!({"tab": "w1:t3"}));
    let shown = &reply.show[&896];
    assert_eq!(shown.mark, Some('●'));
    assert_eq!(
        shown.line, "agent working · rocket › #896",
        "drawn in the same reply"
    );
    assert_eq!(reply.show[&897].line, "No tab. Press h to make one.");
}

#[test]
fn show_marks_an_agent_as_herdr_does_in_the_style_its_config_asks_for() {
    let Some(herdr) = Herdr::new("marks") else {
        return;
    };
    let statuses = ["working", "blocked", "done", "idle", "unknown"];
    let tabs: Vec<Value> = (1..)
        .zip(statuses)
        .map(|(n, status)| {
            json!({"tab_id": format!("w1:t{n}"), "label": status, "workspace_id": "w1",
                   "agent_status": status})
        })
        .collect();
    herdr.tabs(json!(tabs));
    let issues: Vec<(u64, Value)> = (1..=5)
        .map(|n| (n, json!({"tab": format!("w1:t{n}")})))
        .collect();
    let marks = || {
        let reply = herdr.run("show", request("show", &issues));
        (1..=5)
            .map(|n| (reply.show[&n].mark.unwrap(), reply.show[&n].color.unwrap()))
            .collect::<Vec<_>>()
    };
    let colors = [Hue::Yellow, Hue::Red, Hue::Teal, Hue::Green, Hue::Overlay];
    assert_eq!(
        marks(),
        ['●', '●', '●', '○', '·']
            .into_iter()
            .zip(colors)
            .collect::<Vec<_>>()
    );
    std::fs::write(
        herdr.root.join("bin/config.toml"),
        "[ui]\nstatus_indicators = \"symbols\"\n",
    )
    .unwrap();
    assert_eq!(
        marks(),
        ['◐', '×', '✓', '○', '·']
            .into_iter()
            .zip(colors)
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_name_is_the_number_alone_or_followed_by_a_space() {
    let Some(herdr) = Herdr::new("names") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([
        tab("w1:t1", "#896 parser"),
        tab("w1:t2", "#8970"),
        tab("w1:t3", "898"),
        tab("w1:t4", "#899x"),
    ]));
    herdr.panes(json!(
        ["w1:t1", "w1:t2", "w1:t3", "w1:t4"].map(|id| pane(id, &rocket))
    ));
    let none = Value::Null;
    let reply = herdr.run(
        "show",
        request(
            "show",
            &[
                (896, none.clone()),
                (897, none.clone()),
                (898, none.clone()),
                (899, none),
            ],
        ),
    );
    assert_eq!(linked(&reply), [896]);
    assert_eq!(reply.data[&896], json!({"tab": "w1:t1"}));
}

#[test]
fn a_remote_matches_on_any_host_in_any_case_with_or_without_git() {
    let Some(herdr) = Herdr::new("remotes") else {
        return;
    };
    let remotes = [
        "git@github.com:acme/rocket.git",
        "https://github.com/Acme/Rocket",
        "ssh://git@github.example.com/acme/rocket.git/",
        "https://github.com/notacme/rocket",
        "git@github.com:acme/rocket-old.git",
    ];
    let mut tabs = Vec::new();
    let mut panes = Vec::new();
    let mut items = Vec::new();
    for (number, remote) in (1u64..).zip(remotes) {
        let checkout = herdr.checkout(&format!("c{number}"), remote);
        let id = format!("w1:t{number}");
        tabs.push(tab(&id, &format!("#{number}")));
        panes.push(pane(&id, &checkout));
        items.push((number, Value::Null));
    }
    herdr.tabs(Value::from(tabs));
    herdr.panes(Value::from(panes));
    let reply = herdr.run("show", request("show", &items));
    assert_eq!(linked(&reply), [1, 2, 3]);
}

#[test]
fn a_tab_is_in_the_checkout_when_one_of_its_panes_is() {
    let Some(herdr) = Herdr::new("folders") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let inside = rocket.join("src");
    std::fs::create_dir_all(&inside).unwrap();
    let other = herdr.checkout("other", "git@github.com:acme/other.git");
    let outside = herdr.folder("outside");
    herdr.tabs(json!([
        tab("w1:t1", "#1"),
        tab("w1:t2", "#2"),
        tab("w1:t3", "#3"),
        tab("w1:t4", "#4"),
        tab("w1:t5", "#5"),
    ]));
    herdr.panes(json!([
        {"tab_id": "w1:t1", "cwd": outside, "foreground_cwd": inside},
        pane("w1:t2", &outside),
        pane("w1:t3", &other),
        pane("w1:t4", &outside),
        pane("w1:t4", &inside),
    ]));
    let items: Vec<(u64, Value)> = (1..=5).map(|number| (number, Value::Null)).collect();
    let reply = herdr.run("show", request("show", &items));
    assert_eq!(
        linked(&reply),
        [1, 4],
        "#2 is outside any checkout, #3 is in acme/other, #5 has no pane"
    );
}

#[test]
fn an_item_keeps_an_open_tab_and_trades_a_closed_one_for_its_named_tab() {
    let Some(herdr) = Herdr::new("kept") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([
        tab("w1:t1", "work"),
        tab("w1:t2", "#896"),
        tab("w1:t3", "#897"),
        tab("w1:t4", "#898"),
    ]));
    herdr.panes(json!(
        ["w1:t2", "w1:t3", "w1:t4"].map(|id| pane(id, &rocket))
    ));
    let reply = herdr.run(
        "show",
        request(
            "show",
            &[
                (896, json!({"tab": "w1:t1"})),
                (897, json!({"tab": "w1:t9"})),
                (
                    898,
                    json!({"tab": "m1:t1", "machine": "m1", "machine_label": "farm"}),
                ),
            ],
        ),
    );
    assert_eq!(
        linked(&reply),
        [897],
        "#896's tab is open, and #898's machine did not answer"
    );
    assert_eq!(reply.data[&897], json!({"tab": "w1:t3"}));
    assert_eq!(reply.show[&896].line, "agent working · rocket › work");
    assert_eq!(reply.show[&897].line, "agent working · rocket › #897");
    assert_eq!(reply.show[&898].line, "farm did not answer");
}

#[test]
fn show_links_nothing_when_herdr_is_not_running() {
    let Some(herdr) = Herdr::new("not-running") else {
        return;
    };
    herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let reply = herdr.run(
        "show",
        request(
            "show",
            &[(896, Value::Null), (897, json!({"tab": "w1:t9"}))],
        ),
    );
    assert!(reply.data.is_empty());
    assert_eq!(reply.show[&896].line, "No tab. Press h to make one.");
    assert_eq!(reply.show[&897].line, "herdr is not running");
}

#[test]
fn two_named_tabs_link_nothing_and_say_so() {
    let Some(herdr) = Herdr::new("two") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t1", "#896"), tab("w1:t2", "#896 parser")]));
    herdr.panes(json!([pane("w1:t1", &rocket), pane("w1:t2", &rocket)]));
    let reply = herdr.run("show", request("show", &[(896, Value::Null)]));
    assert!(reply.data.is_empty());
    let shown = &reply.show[&896];
    assert_eq!(shown.mark, None);
    assert_eq!(
        shown.line,
        "2 tabs are named #896. Rename all but one to link it."
    );
}

#[test]
fn go_links_and_focuses_the_one_named_tab() {
    let Some(herdr) = Herdr::new("go-one") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t3", "#896 parser")]));
    herdr.panes(json!([pane("w1:t3", &rocket)]));
    for data in [Value::Null, json!({"tab": "w1:t9"})] {
        let reply = herdr.run("go", request("go", &[(896, data)]));
        assert_eq!(reply.data[&896], json!({"tab": "w1:t3"}));
        assert_eq!(
            reply.message.as_deref(),
            Some("Linked #896 to herdr tab #896 parser")
        );
        assert_eq!(reply.tone, Tone::Good);
        assert_eq!(reply.pick, None);
    }
    assert!(
        herdr.calls().contains("tab focus w1:t3\n"),
        "{}",
        herdr.calls()
    );
}

#[test]
fn go_offers_each_named_tab_first_when_there_are_two() {
    let Some(herdr) = Herdr::new("go-two") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t1", "#896"), tab("w1:t2", "#896 parser")]));
    herdr.panes(json!([pane("w1:t1", &rocket), pane("w1:t2", &rocket)]));
    let reply = herdr.run("go", request("go", &[(896, Value::Null)]));
    assert!(reply.data.is_empty());
    let pick = reply.pick.expect("a pick");
    let items: Vec<(&str, &str)> = pick
        .items
        .iter()
        .map(|item| (item.label.as_str(), item.detail.as_str()))
        .collect();
    assert_eq!(
        items,
        [
            ("Use tab #896", "rocket"),
            ("Use tab #896 parser", "rocket"),
            ("rocket", "local"),
        ]
    );
    assert_eq!(
        pick.items[1].value,
        json!({"tab": "w1:t2", "label": "#896 parser"})
    );
}

#[test]
fn go_after_the_tab_was_closed_asks_for_a_workspace_then_goes_to_the_new_tab() {
    let Some(herdr) = Herdr::new("go-closed") else {
        return;
    };
    herdr.tabs(json!([tab("w1:t1", "work")]));
    let closed = json!({"tab": "w1:t9"});
    let reply = herdr.run("go", request("go", &[(896, closed.clone())]));
    assert_eq!(reply.message, None);
    let pick = reply.pick.expect("a pick");
    assert_eq!(pick.title, "Workspace for #896");
    let items: Vec<(&str, &str)> = pick
        .items
        .iter()
        .map(|item| (item.label.as_str(), item.detail.as_str()))
        .collect();
    assert_eq!(items, [("rocket", "local")]);

    herdr.write(
        "created.json",
        json!({"result": {"tab": {"tab_id": "w1:t2", "label": "#896"}}}),
    );
    let mut picked = request("create", &[(896, closed)]);
    picked["picked"] = pick.items[0].value.clone();
    let reply = herdr.run("create", picked);
    assert_eq!(
        reply.message.as_deref(),
        Some("Made herdr tab #896 in rocket")
    );
    assert_eq!(reply.data[&896], json!({"tab": "w1:t2"}));

    herdr.tabs(json!([tab("w1:t1", "work"), tab("w1:t2", "#896")]));
    let reply = herdr.run("go", request("go", &[(896, reply.data[&896].clone())]));
    assert_eq!(reply.message.as_deref(), Some("Went to herdr tab #896"));
    assert!(
        herdr.calls().ends_with("tab focus w1:t2\n"),
        "{}",
        herdr.calls()
    );
}

#[test]
fn create_with_a_picked_tab_says_which_tab_it_linked() {
    let Some(herdr) = Herdr::new("create") else {
        return;
    };
    herdr.tabs(json!([tab("w1:t2", "#896 parser")]));
    let mut picked = request("create", &[(896, Value::Null)]);
    picked["picked"] = json!({"tab": "w1:t2", "label": "#896 parser"});
    let reply = herdr.run("create", picked);
    assert_eq!(reply.data[&896], json!({"tab": "w1:t2"}));
    assert_eq!(
        reply.message.as_deref(),
        Some("Linked #896 to herdr tab #896 parser")
    );

    let mut unit = request("create", &[(130, Value::Null)]);
    unit["picked"] = json!({"tab": "w1:t2", "from": 12});
    let reply = herdr.run("create", unit);
    assert_eq!(
        reply.message.as_deref(),
        Some("Linked #130 to the tab of #12")
    );
}

/// Saves machine `m1`, labelled `mac`, which herdr reaches with `ssh mac`, and `m2`, which is
/// turned off.
fn saved_machines(herdr: &Herdr) {
    herdr.write(
        "machines.json",
        json!([
            {"id": "m1", "label": "mac", "enabled": true, "target": "mac"},
            {"id": "m2", "label": "off", "enabled": false, "target": "off"},
        ]),
    );
    herdr.write(
        "m1/workspaces.json",
        json!({"result": {"workspaces": [{"workspace_id": "w1", "label": "engine"}]}}),
    );
}

#[test]
fn show_links_a_tab_on_a_saved_machine_and_asks_its_git_once() {
    let Some(herdr) = Herdr::new("saved") else {
        return;
    };
    // The fake ssh runs here, so the folders on "mac" are folders here.
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let other = herdr.checkout("other", "git@github.com:acme/other.git");
    saved_machines(&herdr);
    herdr.write(
        "m1/tabs.json",
        json!({"result": {"tabs": [tab("w1:t21", "#909"), tab("w1:t22", "#910")]}}),
    );
    herdr.write(
        "m1/panes.json",
        json!({"result": {"panes": [pane("w1:t21", &rocket), pane("w1:t22", &other)]}}),
    );
    let request = request("show", &[(909, Value::Null), (910, Value::Null)]);
    let reply = herdr.run("show", request.clone());
    assert_eq!(
        reply.data[&909],
        json!({"tab": "w1:t21", "machine": "m1", "machine_label": "mac"})
    );
    assert_eq!(linked(&reply), [909], "#910's tab is in acme/other");
    assert_eq!(reply.show[&909].line, "agent working · mac: engine › #909");
    let ssh = herdr.ssh_calls();
    assert_eq!(ssh.len(), 2, "one for each folder: {ssh:?}");
    assert!(
        ssh.iter().all(|call| call.contains(" mac git -C ")),
        "{ssh:?}"
    );
    assert!(!herdr.calls().contains("--machine m2"), "m2 is turned off");

    herdr.run("show", request);
    assert_eq!(herdr.ssh_calls().len(), 2, "both answers were kept");
}

#[test]
fn a_saved_machine_that_hangs_holds_show_up_for_a_second_then_is_left_alone() {
    let Some(herdr) = Herdr::new("hang") else {
        return;
    };
    saved_machines(&herdr);
    herdr.write("m1/hang", json!(true));
    let request = request("show", &[(909, Value::Null)]);
    let started = Instant::now();
    let reply = herdr.run("show", request.clone());
    assert!(
        started.elapsed() < Duration::from_millis(1900),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(reply.show[&909].line, "No tab. Press h to make one.");

    let started = Instant::now();
    herdr.run("show", request);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(
        herdr.calls().matches("--machine m1 tab list").count(),
        1,
        "not asked again within a minute"
    );
}

#[test]
fn a_saved_machine_an_item_has_a_tab_on_still_gets_two_seconds() {
    let Some(herdr) = Herdr::new("hang-linked") else {
        return;
    };
    saved_machines(&herdr);
    herdr.write("m1/hang", json!(true));
    let started = Instant::now();
    let data = json!({"tab": "w1:t21", "machine": "m1", "machine_label": "mac"});
    let reply = herdr.run("show", request("show", &[(909, data)]));
    assert!(started.elapsed() >= Duration::from_secs(2));
    assert_eq!(reply.show[&909].line, "mac did not answer");
    assert!(reply.data.is_empty());
}

#[test]
fn go_makes_a_new_tab_only_when_the_saved_machine_says_its_tab_was_closed() {
    let Some(herdr) = Herdr::new("go-saved") else {
        return;
    };
    saved_machines(&herdr);
    herdr.write(
        "m1/tabs.json",
        json!({"result": {"tabs": [tab("w1:t22", "work")]}}),
    );
    let data = json!({"tab": "w1:t21", "machine": "m1", "machine_label": "mac"});
    let reply = herdr.run("go", request("go", &[(909, data)]));
    let pick = reply.pick.expect("a pick");
    assert_eq!(pick.title, "Workspace for #909");
    let loads: Vec<&str> = pick.load.iter().map(|load| load.label.as_str()).collect();
    assert_eq!(loads, ["mac"]);

    // herdr no longer knows the machine: the tab may still be there.
    let data = json!({"tab": "w1:t21", "machine": "m9", "machine_label": "old"});
    let reply = herdr.run("go", request("go", &[(909, data)]));
    assert_eq!(
        reply.message.as_deref(),
        Some("herdr on old did not answer")
    );
    assert_eq!(reply.tone, Tone::Bad);
    assert_eq!(reply.pick, None);
}

/// Writes its folder and arguments to `gh-tui-calls` and exits with `$FAKE_GH_TUI_EXIT`.
/// With `$FAKE_GH_TUI_OLD`, it is a gh-tui from before `preview`.
const GH_TUI: &str = r#"#!/usr/bin/env bash
if [[ $1 == preview && $2 == --help ]]; then
  [[ -n ${FAKE_GH_TUI_OLD:-} ]] && exit 2
  exit 0
fi
echo "$PWD|$*" >>"$(dirname "$0")/gh-tui-calls"
exit "${FAKE_GH_TUI_EXIT:-0}"
"#;

/// What `gh-tui-herdr preview` did.
struct Previewed {
    status: Option<i32>,
    stderr: String,
    /// Each call to the fake gh-tui, as `FOLDER|ARGS`.
    calls: Vec<String>,
}

impl Herdr {
    /// Runs `gh-tui-herdr preview` in `cwd` with `env` and nothing on stdin, as a herdr key
    /// would with no one at the keyboard, with a fake gh-tui on PATH.
    fn preview(&self, cwd: &Path, env: &[(&str, &str)]) -> Previewed {
        let fake = self.root.join("gh-tui-bin");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join("gh-tui"), GH_TUI).unwrap();
        std::fs::set_permissions(fake.join("gh-tui"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let path = std::env::join_paths(
            [self.root.join("bin"), fake.clone()]
                .into_iter()
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let mut command = git_env(Command::new(&self.script));
        command
            .arg("preview")
            .current_dir(cwd)
            .env("PATH", path)
            .stdin(Stdio::null());
        // Tests can run inside herdr, whose panes have these.
        for name in [
            "HERDR_TAB_ID",
            "HERDR_PANE_ID",
            "HERDR_ACTIVE_TAB_ID",
            "HERDR_ACTIVE_PANE_ID",
            "HERDR_ACTIVE_PANE_CWD",
        ] {
            command.env_remove(name);
        }
        command.envs(env.iter().copied());
        let output = command.output().unwrap();
        let calls = std::fs::read_to_string(fake.join("gh-tui-calls")).unwrap_or_default();
        Previewed {
            status: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            calls: calls.lines().map(str::to_owned).collect(),
        }
    }
}

#[test]
fn preview_shows_the_item_the_tab_is_named_after_from_its_panes_folder() {
    let Some(herdr) = Herdr::new("preview") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let elsewhere = herdr.folder("elsewhere");
    herdr.tabs(json!([tab("w1:t2", "rework"), tab("w1:t3", "#877 parser")]));
    let folder = rocket.to_str().unwrap();
    let env = [
        ("HERDR_ACTIVE_TAB_ID", "w1:t3"),
        ("HERDR_ACTIVE_PANE_CWD", folder),
    ];
    let previewed = herdr.preview(&elsewhere, &env);
    assert_eq!(previewed.status, Some(0), "{}", previewed.stderr);
    assert_eq!(previewed.calls, [format!("{folder}|preview 877")]);
    assert!(herdr.calls().contains("tab get w1:t3"), "{}", herdr.calls());
}

#[test]
fn preview_in_a_tab_reads_that_tab_from_the_folder_it_is_in() {
    let Some(herdr) = Herdr::new("preview-in-tab") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t3", "#877")]));
    let previewed = herdr.preview(&rocket, &[("HERDR_TAB_ID", "w1:t3")]);
    assert_eq!(previewed.status, Some(0), "{}", previewed.stderr);
    // bash's $PWD is the folder with its links resolved.
    let folder = rocket.canonicalize().unwrap();
    assert_eq!(
        previewed.calls,
        [format!("{}|preview 877", folder.display())]
    );
}

#[test]
fn preview_says_why_it_shows_nothing_and_never_prints_the_label() {
    let Some(herdr) = Herdr::new("preview-nothing") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let folder = rocket.to_str().unwrap();
    let cases = [
        ("no tab", vec![], "there is no tab to read"),
        (
            "not named",
            vec![("HERDR_ACTIVE_TAB_ID", "w1:t2")],
            "This tab is not named after an issue or a pull request, such as #877.",
        ),
        (
            "no such tab",
            vec![("HERDR_ACTIVE_TAB_ID", "w1:t9")],
            "herdr has no tab w1:t9.",
        ),
        (
            "folder gone",
            vec![
                ("HERDR_ACTIVE_TAB_ID", "w1:t3"),
                ("HERDR_ACTIVE_PANE_CWD", "/nowhere/\x1b[31mred"),
            ],
            "The tab's folder is not there: /nowhere/?[31mred",
        ),
    ];
    herdr.tabs(json!([
        tab("w1:t2", "rework \x1b[31m#877"),
        tab("w1:t3", "#877")
    ]));
    for (case, env, said) in cases {
        let mut env = env;
        if !env.iter().any(|(name, _)| *name == "HERDR_ACTIVE_PANE_CWD") {
            env.push(("HERDR_ACTIVE_PANE_CWD", folder));
        }
        let previewed = herdr.preview(&rocket, &env);
        assert_eq!(previewed.status, Some(1), "{case}");
        assert!(
            previewed.stderr.contains(said),
            "{case}: {}",
            previewed.stderr
        );
        assert!(
            !previewed.stderr.contains('\x1b'),
            "{case}: {:?}",
            previewed.stderr
        );
        assert!(previewed.calls.is_empty(), "{case}: {:?}", previewed.calls);
    }
}

#[test]
fn preview_says_when_herdr_does_not_answer() {
    let Some(herdr) = Herdr::new("preview-no-herdr") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let previewed = herdr.preview(&rocket, &[("HERDR_ACTIVE_TAB_ID", "w1:t3")]);
    assert_eq!(previewed.status, Some(1));
    assert!(
        previewed.stderr.contains("herdr did not answer."),
        "{}",
        previewed.stderr
    );
}

#[test]
fn preview_fails_as_gh_tui_does_and_names_one_without_preview() {
    let Some(herdr) = Herdr::new("preview-gh-tui") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t3", "#877")]));
    let mut env = vec![("HERDR_ACTIVE_TAB_ID", "w1:t3"), ("FAKE_GH_TUI_EXIT", "3")];
    let previewed = herdr.preview(&rocket, &env);
    assert_eq!(previewed.status, Some(3), "gh-tui's own status");
    assert_eq!(previewed.calls.len(), 1);
    env.push(("FAKE_GH_TUI_OLD", "1"));
    let previewed = herdr.preview(&rocket, &env);
    assert_eq!(previewed.status, Some(1));
    assert!(
        previewed
            .stderr
            .contains("This gh-tui has no preview command. Update it: /"),
        "{}",
        previewed.stderr
    );
    assert_eq!(
        previewed.calls.len(),
        1,
        "the old one was not asked to preview"
    );
}

#[test]
fn conversations_follow_the_agent_panes_checkout_and_survive_a_closed_tab() {
    let Some(herdr) = Herdr::new("history") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let other = herdr.checkout("other", "git@github.com:acme/other.git");
    herdr.tabs(json!([tab("w1:t1", "#12 parser"), tab("w1:t2", "#12x")]));
    let mut elsewhere = agent("w1:t1", &rocket, "claude", "elsewhere");
    elsewhere["foreground_cwd"] = json!(other);
    herdr.panes(json!([
        agent("w1:t1", &rocket, "codex", "abc12345"),
        agent("w1:t1", &other, "claude", "wrong"),
        elsewhere,
        agent("w1:t2", &rocket, "claude", "wrong-label"),
        pane("w1:t1", &rocket),
    ]));
    let input = request("show", &[(12, json!({"tab":"w1:t1"}))]);
    let first = herdr.run("show", input.clone());
    assert!(first.data.is_empty(), "keep the existing link");
    let rows = &first.show[&12].rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].text.contains("codex") && rows[0].text.contains("parser"));
    assert!(rows[0].detail.contains("live"));
    herdr.run("show", input.clone());
    herdr.tabs(json!([]));
    herdr.panes(json!([]));
    let after = herdr.run("show", input.clone());
    assert_eq!(after.show[&12].rows.len(), 1);
    assert!(!after.show[&12].rows[0].detail.contains("live"));
    let mut pr = json!({"protocol":1,"repo":"acme/rocket","action":"show","issues":[],
                        "prs":[{"pr":{"number":130,"closes":[12]},"data":null}]});
    assert_eq!(
        herdr.run("show", pr.clone()).show[&130].rows,
        after.show[&12].rows
    );
    pr["repo"] = json!("acme/other");
    assert!(herdr.run("show", pr).show[&130].rows.is_empty());
}

#[test]
fn picking_a_conversation_finds_its_current_pane_and_never_resumes_on_a_failed_lookup() {
    let Some(herdr) = Herdr::new("pick-agent") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let pick = request("conversations", &[(12, Value::Null)]);
    let empty = herdr.run("conversations", pick.clone());
    assert!(empty.pick.is_none());
    assert!(empty.message.unwrap().contains("#12"));
    herdr.tabs(json!([tab("w1:t1", "#12 parser")]));
    let mut live = agent("w1:t1", &rocket, "claude", "abc12345");
    herdr.panes(json!([live]));
    herdr.run("show", request("show", &[(12, Value::Null)]));
    let picker = herdr.run("conversations", pick).pick.unwrap();
    assert_eq!(picker.items.len(), 1);
    assert!(picker.items[0].label.contains("parser"));
    let mut choice = request(&picker.action, &[(12, Value::Null)]);
    choice["picked"] = picker.items[0].value.clone();
    assert_eq!(herdr.run(&picker.action, choice.clone()).tone, Tone::Bad);
    // A missing session ID is inconclusive, even when Herdr itself answered.
    herdr.write(
        "agents.json",
        json!({"result":{"agents":[
            {"agent":"claude", "cwd":rocket, "pane_id":"w1:p2"}
        ]}}),
    );
    assert_eq!(herdr.run(&picker.action, choice.clone()).tone, Tone::Bad);
    live["pane_id"] = json!("w3:p5");
    herdr.write(
        "agents.json",
        json!({"result":{"agents":[
            agent("w1:t1", &rocket, "claude", "another"), live
        ]}}),
    );
    assert_eq!(herdr.run(&picker.action, choice.clone()).tone, Tone::Good);
    choice["issues"][0]["issue"]["number"] = json!(13);
    assert_eq!(herdr.run(&picker.action, choice).tone, Tone::Bad);
    let calls = herdr.calls();
    assert!(calls.contains("agent focus w3:p5"), "{calls}");
    assert!(!calls.contains("tab create"));
    assert!(!calls.contains("pane run"));
}

#[test]
fn resume_uses_only_the_saved_checkout_a_known_command_and_the_new_root_pane() {
    let Some(herdr) = Herdr::new("resume") else {
        return;
    };
    let rocket = herdr.checkout("rocket one", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t1", "#130 parser")]));
    let id = "019b43f0-a31b-7263-85b3-f4badf0b045e";
    let mut show = request("show", &[]);
    show["prs"] = json!([{"pr":{"number":130,"closes":[12]}}]);
    for (name, value) in [
        ("claude", id),
        ("codex", id),
        ("opencode", "ses_123"),
        ("codex", "abc; touch unwanted"),
        ("unfamiliar", "abc"),
    ] {
        herdr.panes(json!([agent("w1:t1", &rocket, name, value)]));
        herdr.run("show", show.clone());
    }
    herdr.tabs(json!([]));
    herdr.panes(json!([]));
    herdr.write("agents.json", json!({"result":{"agents":[]}}));
    let mut input = request("conversations", &[(12, Value::Null)]);
    input["issues"][0]["issue"]["closed_by"] = json!([130]);
    let pick = herdr.run("conversations", input.clone()).pick.unwrap();
    let open = |name: &str, value: &str| {
        let mut choice = input.clone();
        let item = pick
            .items
            .iter()
            .find(|i| i.label.starts_with(name) && i.value["id"] == value)
            .unwrap();
        choice["picked"] = item.value.clone();
        herdr.run(&pick.action, choice)
    };
    assert_eq!(open("codex", "abc; touch unwanted").tone, Tone::Bad);
    assert_eq!(open("unfamiliar", "abc").tone, Tone::Bad);
    assert!(!herdr.calls().contains("tab create"));
    let created = |cwd: &Path| {
        herdr.write(
            "created.json",
            json!({"result":{
                "tab":{"tab_id":"w4:t9"},
                "root_pane":{"pane_id":"w4:p8","tab_id":"w4:t9","cwd":cwd}
            }}),
        )
    };
    created(&herdr.root);
    assert_eq!(open("codex", id).tone, Tone::Bad);
    assert!(!herdr.calls().contains("pane run"));
    created(&rocket);
    for (name, value, command) in [
        ("claude", id, "claude --resume"),
        ("codex", id, "codex resume"),
        ("opencode", "ses_123", "opencode --session"),
    ] {
        assert_eq!(open(name, value).tone, Tone::Good);
        let calls = herdr.calls();
        assert!(
            calls.contains(&format!("--cwd {}", rocket.display())),
            "{calls}"
        );
        assert!(
            calls.contains(&format!("pane run w4:p8 {command} {value}\n")),
            "{calls}"
        );
    }
    herdr.write("run-fails", json!(true));
    let failed = open("codex", id);
    assert_eq!(failed.tone, Tone::Bad);
    assert!(failed.message.unwrap().contains("w4:t9"));
    let calls = herdr.calls().matches("tab create").count();
    std::fs::rename(&rocket, herdr.root.join("moved")).unwrap();
    assert_eq!(open("codex", id).tone, Tone::Bad);
    assert_eq!(herdr.calls().matches("tab create").count(), calls);
}

#[test]
fn saved_conversations_stay_on_the_original_machine_and_recheck_its_checkout() {
    let Some(herdr) = Herdr::new("remote-agent") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    let issue = [(909, Value::Null)];
    saved_machines(&herdr);
    let agent = agent("w1:t1", &rocket, "opencode", "ses_123");
    herdr.write(
        "m1/tabs.json",
        json!({"result":{"tabs":[tab("w1:t1", "#909")]}}),
    );
    herdr.write("m1/panes.json", json!({"result":{"panes":[agent]}}));
    let shown = herdr.run("show", request("show", &issue));
    assert!(shown.show[&909].rows[0].detail.contains("mac"));
    let pick = herdr
        .run("conversations", request("conversations", &issue))
        .pick
        .unwrap();
    let mut choice = request(&pick.action, &issue);
    choice["picked"] = pick.items[0].value.clone();
    herdr.write("m1/agents.json", json!({"result":{"agents":[agent]}}));
    assert_eq!(herdr.run("open", choice.clone()).tone, Tone::Good);
    assert!(herdr.calls().contains("--machine m1 agent focus w1:p2"));
    herdr.write("m1/agents.json", json!({"result":{"agents":[]}}));
    herdr.write(
        "m1/created.json",
        json!({"result":{
            "tab":{"tab_id":"w1:t4"},
            "root_pane":{"tab_id":"w1:t4","pane_id":"w1:p5","cwd":rocket}
        }}),
    );
    assert_eq!(herdr.run("open", choice.clone()).tone, Tone::Good);
    assert!(
        herdr
            .calls()
            .contains("--machine m1 pane run w1:p5 opencode --session ses_123")
    );
    std::fs::rename(&rocket, herdr.root.join("moved")).unwrap();
    assert_eq!(herdr.run("open", choice.clone()).tone, Tone::Bad);
    assert_eq!(herdr.calls().matches("tab create").count(), 1);
    let checks = herdr.calls().matches("agent list").count();
    herdr.write(
        "machines.json",
        json!([{"id":"m1", "target":"another", "enabled":true}]),
    );
    assert_eq!(herdr.run("open", choice).tone, Tone::Bad);
    assert_eq!(herdr.calls().matches("agent list").count(), checks);
}

#[test]
fn a_large_pane_list_does_not_hide_the_sessions_in_a_named_tab() {
    let Some(herdr) = Herdr::new("many-panes") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t1", "#12")]));
    let mut panes = vec![agent("w1:t1", &rocket, "codex", "one")];
    for n in 2..=400 {
        panes.push(json!({"tab_id":format!("w1:t{n}"),"terminal_title":"x".repeat(350)}));
    }
    herdr.panes(json!(panes));
    let reply = herdr.run("show", request("show", &[(12, Value::Null)]));
    assert_eq!(reply.show[&12].rows.len(), 1);
}

#[test]
fn an_issue_finds_distinct_sessions_in_its_pr_tab_before_the_pr_list_arrives() {
    let Some(herdr) = Herdr::new("linked-pr") else {
        return;
    };
    let rocket = herdr.checkout("rocket", "git@github.com:acme/rocket.git");
    herdr.tabs(json!([tab("w1:t1", "#130 review")]));
    let first = agent(
        "w1:t1",
        &rocket,
        "codex",
        "019b43f0-a31b-7263-85b3-f4badf0b045e",
    );
    let mut second = agent(
        "w1:t1",
        &rocket,
        "codex",
        "019b43f0-a31c-7102-9a05-a30eacf248fd",
    );
    second["pane_id"] = json!("w1:p3");
    herdr.panes(json!([first, second]));
    let mut input = request("show", &[(12, Value::Null)]);
    input["issues"][0]["issue"]["closed_by"] = json!([130]);
    let reply = herdr.run("show", input.clone());
    assert!(reply.data.is_empty(), "the PR's tab stays its own");
    let rows = &reply.show[&12].rows;
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].text, rows[1].text);
    input["action"] = json!("conversations");
    let items = herdr
        .run("conversations", input.clone())
        .pick
        .unwrap()
        .items;
    assert_ne!(items[0].label, items[1].label);
    input["issues"][0]["issue"]["closed_by"] = json!([]);
    assert!(herdr.run("conversations", input).pick.is_none());
}
