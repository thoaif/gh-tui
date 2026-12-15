//! Reads the synthetic GitHub answer in `fixtures/rocket.json` and checks what the rules
//! make of it.

use gh_tui::fields::{Context, Item};
use gh_tui::github;
use gh_tui::records::{Records, basis};
use gh_tui::rules::{RepoRules, rows, stacks};

fn snapshot() -> gh_tui::model::Snapshot {
    let pages = include_str!("fixtures/rocket.json");
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    github::parse("acme/rocket", pages, now).unwrap()
}

#[test]
fn both_pages_are_read() {
    let snapshot = snapshot();
    assert_eq!(snapshot.viewer, "ann");
    assert_eq!(snapshot.rate_remaining, Some(4942));
    let numbers: Vec<u64> = snapshot.prs.iter().map(|pr| pr.number).collect();
    assert_eq!(numbers, (101..=114).collect::<Vec<_>>());
    let cached = &snapshot.prs[3];
    assert_eq!(cached.requested, Vec::<String>::new());
    assert_eq!(snapshot.prs[1].requested, ["ann", "flight-software"]);
    let threads = cached.threads;
    assert_eq!(
        (threads.total, threads.resolved, threads.answered),
        (3, 1, 3)
    );
    assert!(snapshot.prs[12].comments[0].is_bot);
    let retry = &snapshot.prs[1].closes;
    assert_eq!(
        (retry[0].number, retry[0].title.as_str()),
        (95, "Telemetry uploads fail on flaky links")
    );
    assert!(
        snapshot.prs[4].closes.is_empty(),
        "an issue in another repository is left out"
    );
}

/// The status the shipped rules give `item`, with nothing in the records file.
fn status(item: Item) -> String {
    let records = Records::default();
    let cx = Context {
        viewer: "ann",
        now: "2026-12-08T09:00:00Z".parse().unwrap(),
        records: &records,
        marks: Vec::new(),
    };
    let rules = RepoRules::default();
    let status = rules.computed.value("status", item, &cx);
    status.unwrap_or_default().to_owned()
}

#[test]
fn every_status_comes_out_of_the_fixture() {
    let rows = rows(&snapshot(), &RepoRules::default());
    let status: Vec<(u64, String)> = rows
        .iter()
        .map(|row| (row.pr.number, status(Item::Pr(row))))
        .collect();
    let wanted = [
        (101, "not_reviewed"),
        (102, "review_requested"),
        (103, "changes_requested"),
        (104, "author_responded"),
        (105, "changes_requested"),
        (106, "reviewed"),
        (107, "reviewed"),
        (108, "not_reviewed"),
        (109, "review_requested"),
        (110, "not_reviewed"),
        // 111 is a draft.
        (112, "reviewed"),
        (113, "not_reviewed"),
        (114, "author_responded"),
    ];
    let wanted: Vec<(u64, String)> = wanted.map(|(n, id)| (n, id.to_owned())).into();
    assert_eq!(status, wanted);
    assert_eq!(
        basis(&rows[0].pr),
        "aaaaaaa.0",
        "no review and no comment yet"
    );
}

#[test]
fn the_fusion_stack_hangs_off_main() {
    let rows = rows(&snapshot(), &RepoRules::default());
    let stacks = stacks(&rows);
    assert_eq!(stacks[0].base, "main");
    assert_eq!(stacks[0].singles, [101, 102, 103, 104, 105, 106, 113, 114]);
    let fusion = &stacks[0].trees[0];
    assert_eq!((fusion.number, fusion.depth()), (107, 3));
    let on_stage_1: Vec<u64> = fusion.children.iter().map(|node| node.number).collect();
    assert_eq!(on_stage_1, [108, 110]);
    assert_eq!(fusion.children[0].children[0].number, 109);
    assert_eq!(
        (stacks[1].base.as_str(), &stacks[1].singles[..]),
        ("release/1.x", &[112][..])
    );
}

#[test]
fn every_issue_status_comes_out_of_the_issue_fixture() {
    use gh_tui::rules::issue_rows;
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    let issues =
        github::parse_issues("acme/rocket", include_str!("fixtures/issues.json"), now).unwrap();
    assert!(issues.enabled);
    assert_eq!(issues.rate_remaining, Some(4934), "from the last page");
    let rows = issue_rows(&issues, now, 30);
    let status: Vec<(u64, String)> = rows
        .iter()
        .map(|row| (row.issue.number, status(Item::Issue(row))))
        .collect();
    let wanted = [
        (63, "answered"),
        (72, "needs_reply"),
        (78, "new"),
        (81, "assigned"),
        (85, "answered"),
        (88, "fix_open"),
        (90, "new"),
        (93, "fix_open"),
        (95, "fix_open"),
        (97, "needs_reply"),
        (99, "answered"),
        // A bot's comment does not make it answered.
        (100, "new"),
        (111, "fix_open"),
        (115, "new"),
        (116, "assigned"),
    ];
    let wanted: Vec<(u64, String)> = wanted.map(|(n, id)| (n, id.to_owned())).into();
    assert_eq!(status, wanted);
    let quiet: Vec<u64> = rows
        .iter()
        .filter(|row| row.quiet)
        .map(|row| row.issue.number)
        .collect();
    assert_eq!(quiet, [63, 99]);
    let drift = &rows[5].issue;
    assert_eq!(drift.fixes, [108]);
    assert_eq!(drift.milestone.as_deref(), Some("1.4"));
    assert_eq!(
        drift.latest.as_deref(),
        Some("Still drifting on the latest build, about 0.4° after 20 minutes.")
    );
    assert!(drift.comments[0].on_team && !drift.comments[1].on_team);
}
