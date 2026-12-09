//! Reads the synthetic GitHub answer in `fixtures/rocket.json` and checks what the rules
//! make of it.

use gh_tui::github;
use gh_tui::records::{Records, basis};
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
            (104, Status::ReviewAddressed),
            (105, Status::ChangesRequested),
            (106, Status::Reviewed),
            (107, Status::Reviewed),
            (108, Status::NotReviewed),
            (109, Status::ReviewRequested),
            (110, Status::NotReviewed),
            // 111 is a draft.
            (112, Status::Reviewed),
            (113, Status::NotReviewed),
            (114, Status::ReviewAddressed),
        ]
    );
    let needs_reading = rows
        .iter()
        .filter(|row| Records::default().needs_reading(row));
    assert_eq!(
        needs_reading.map(|row| row.pr.number).collect::<Vec<_>>(),
        [104, 106, 112, 114],
        "107 is approved, which is a verdict already"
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
