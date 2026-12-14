//! Reads the synthetic GitHub answer in `fixtures/rocket.json` and checks what the rules
//! make of it.

use gh_tui::github;
use gh_tui::records::basis;
use gh_tui::rules::{RepoRules, Status, rows, stacks};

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

#[test]
fn every_status_comes_out_of_the_fixture() {
    let rows = rows(&snapshot(), &RepoRules::default());
    let status: Vec<(u64, Status)> = rows.iter().map(|row| (row.pr.number, row.status)).collect();
    assert_eq!(
        status,
        [
            (101, Status::NotReviewed),
            (102, Status::ReviewRequested),
            (103, Status::ChangesRequested),
            (104, Status::AuthorResponded),
            (105, Status::ChangesRequested),
            (106, Status::Reviewed),
            (107, Status::Reviewed),
            (108, Status::NotReviewed),
            (109, Status::ReviewRequested),
            (110, Status::NotReviewed),
            // 111 is a draft.
            (112, Status::Reviewed),
            (113, Status::NotReviewed),
            (114, Status::AuthorResponded),
        ]
    );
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
    use gh_tui::rules::{IssueStatus, issue_rows};
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    let issues =
        github::parse_issues("acme/rocket", include_str!("fixtures/issues.json"), now).unwrap();
    assert!(issues.enabled);
    assert_eq!(issues.rate_remaining, Some(4934), "from the last page");
    let rows = issue_rows(&issues, &RepoRules::default(), now, 30);
    let status: Vec<(u64, IssueStatus)> = rows
        .iter()
        .map(|row| (row.issue.number, row.status))
        .collect();
    assert_eq!(
        status,
        [
            (63, IssueStatus::Answered),
            (72, IssueStatus::NeedsReply),
            (78, IssueStatus::New),
            (81, IssueStatus::Assigned),
            (85, IssueStatus::Answered),
            (88, IssueStatus::FixOpen),
            (90, IssueStatus::New),
            (93, IssueStatus::FixOpen),
            (95, IssueStatus::FixOpen),
            (97, IssueStatus::NeedsReply),
            (99, IssueStatus::Answered),
            // A bot's comment does not make it answered.
            (100, IssueStatus::New),
            (111, IssueStatus::FixOpen),
            (115, IssueStatus::New),
            (116, IssueStatus::Assigned),
        ]
    );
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
