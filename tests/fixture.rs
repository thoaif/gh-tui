//! Reads the synthetic GitHub answer in `fixtures/rocket.json` and checks what the rules
//! make of it.

use gh_tui::fields::{Context, Item};
use gh_tui::github;
use gh_tui::model::{Found, FoundItem, State};
use gh_tui::records::{Records, basis, issue_basis};
use gh_tui::rules::{RepoRules, rows, stacks};
use serde_json::json;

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
    let mut wanted: Vec<u64> = (101..=114).filter(|&n| n != 111).collect();
    wanted.push(117);
    assert_eq!(numbers, wanted);
    let cached = &snapshot.prs[3];
    assert_eq!(cached.requested, Vec::<String>::new());
    assert_eq!(snapshot.prs[1].requested, ["ann", "flight-software"]);
    let threads = cached.threads;
    assert_eq!(
        (threads.total, threads.resolved, threads.answered),
        (3, 1, 3)
    );
    assert!(snapshot.prs[11].comments[0].is_bot);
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
        (112, "reviewed"),
        (113, "not_reviewed"),
        (114, "author_responded"),
        // 117 is a draft.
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
    assert_eq!(issues.viewer, "ann");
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

/// What `gh api graphql` prints for the item query, about a node of a list fixture with
/// `state` and, for an issue, `stateReason` added.
fn found_answer(node: serde_json::Value, typename: &str, state: serde_json::Value) -> String {
    let mut item = node;
    item["__typename"] = typename.into();
    item.as_object_mut()
        .unwrap()
        .extend(state.as_object().unwrap().clone());
    json!({"data": {"viewer": {"login": "ann"}, "repository": {"item": item}}}).to_string()
}

/// Node `number` of the `list` the pages of a list fixture hold.
fn node(pages: &str, list: &str, number: u64) -> serde_json::Value {
    let pages: serde_json::Value = serde_json::from_str(pages).unwrap();
    let nodes = pages.as_array().unwrap().iter().flat_map(|page| {
        page["data"]["repository"][list]["nodes"]
            .as_array()
            .unwrap()
            .clone()
    });
    nodes
        .into_iter()
        .find(|node| node["number"] == number)
        .unwrap()
}

fn pull_node(number: u64) -> serde_json::Value {
    node(include_str!("fixtures/rocket.json"), "pullRequests", number)
}

fn issue_node(number: u64) -> serde_json::Value {
    node(include_str!("fixtures/issues.json"), "issues", number)
}

fn found(answer: &str) -> anyhow::Result<Option<Found>> {
    github::parse_found(
        "acme/rocket",
        answer,
        "2026-12-08T09:00:00Z".parse().unwrap(),
    )
}

#[test]
fn a_pull_request_read_by_number_is_read_as_the_list_reads_it() {
    let answer = found_answer(pull_node(104), "PullRequest", json!({"state": "OPEN"}));
    let found = found(&answer).unwrap().expect("104 is there");
    assert_eq!((found.viewer.as_str(), found.state), ("ann", State::Open));
    let FoundItem::Pr(pr) = found.item else {
        panic!("104 is a pull request");
    };
    let listed = snapshot()
        .prs
        .into_iter()
        .find(|pr| pr.number == 104)
        .unwrap();
    assert_eq!(basis(&pr), basis(&listed));
    assert_eq!((pr.title, pr.url), (listed.title, listed.url));
}

#[test]
fn an_issue_read_by_number_is_read_as_the_list_reads_it() {
    let answer = found_answer(
        issue_node(88),
        "Issue",
        json!({"state": "OPEN", "stateReason": null}),
    );
    let found = found(&answer).unwrap().expect("88 is there");
    assert_eq!(found.state, State::Open);
    let FoundItem::Issue(issue) = found.item else {
        panic!("88 is an issue");
    };
    let now = "2026-12-08T09:00:00Z".parse().unwrap();
    let issues = github::parse_issues("acme/rocket", include_str!("fixtures/issues.json"), now);
    let listed = issues.unwrap().issues.into_iter().find(|i| i.number == 88);
    let listed = listed.unwrap();
    assert_eq!(issue_basis(&issue), issue_basis(&listed));
    assert_eq!(issue.fixes, listed.fixes);
}

#[test]
fn an_item_that_is_not_open_says_how_it_ended() {
    let state = |answer: String| found(&answer).unwrap().unwrap().state;
    let pull = |state: &str| found_answer(pull_node(104), "PullRequest", json!({"state": state}));
    assert_eq!(state(pull("MERGED")), State::Merged);
    assert_eq!(state(pull("CLOSED")), State::Closed);
    let issue = |reason: &str| {
        let fields = json!({"state": "CLOSED", "stateReason": reason});
        found_answer(issue_node(88), "Issue", fields)
    };
    assert_eq!(state(issue("COMPLETED")), State::Closed);
    assert_eq!(state(issue("NOT_PLANNED")), State::NotPlanned);
    assert_eq!(state(issue("DUPLICATE")), State::Duplicate);
}

/// As GitHub answered for thoaif/gh-tui #99999 on 2026-12-17, with gh exiting 1.
const NOT_FOUND: &str = r#"{"data":{"viewer":{"login":"ann"},"repository":{"item":null}},
  "errors":[{"type":"NOT_FOUND","path":["repository","item"],"locations":[{"line":4,"column":5}],
  "message":"Could not resolve to an issue or pull request with the number of 99999."}]}"#;

#[test]
fn a_number_that_names_nothing_is_none() {
    assert!(found(NOT_FOUND).unwrap().is_none());
}

#[test]
fn a_missing_repository_or_another_error_is_a_failure() {
    let missing = r#"{"data":{"viewer":{"login":"ann"},"repository":null},
      "errors":[{"type":"NOT_FOUND","path":["repository"],"message":"Could not resolve to a Repository with the name 'acme/rocket'."}]}"#;
    let error = found(missing).unwrap_err().to_string();
    assert!(error.contains("no repository `acme/rocket`"), "{error}");
    let forbidden = r#"{"data":null,"errors":[{"type":"FORBIDDEN","message":"Resource not accessible by integration"}]}"#;
    let error = found(forbidden).unwrap_err().to_string();
    assert_eq!(error, "GitHub: Resource not accessible by integration");
}
