//! Units of work grouped from the fixtures, and what filters read on them.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;

use gh_tui::config::Config;
use gh_tui::fields::{Context, Item, Registry, Value};
use gh_tui::filter::Query;
use gh_tui::github;
use gh_tui::model::{IssueRef, MergedPr};
use gh_tui::records::{FieldValue, Kind, Records, STATUS, Seen, Todo};
use gh_tui::rules::{self, IssueRow, RepoRules, Row};
use gh_tui::stored;
use gh_tui::units::{self, Key, Parts, Unit};
use gh_tui::views;

fn now() -> Timestamp {
    "2026-12-08T09:00:00Z".parse().unwrap()
}

/// The pull requests of rocket.json, the issues of issues.json and the merged pull
/// requests of merged.json, grouped. The viewer is ann.
struct Fixtures {
    units: Vec<Unit>,
    todos: BTreeMap<u64, Todo>,
    prs: Vec<Row>,
    issues: Vec<IssueRow>,
    merged: Vec<MergedPr>,
    viewer: String,
    registry: Registry,
}

impl Fixtures {
    fn new() -> Self {
        Self::with(&[], &[], &[])
    }

    /// With `links`, pull request to issue, `merged` besides the fixture's, and the issues
    /// `closed` closed.
    fn with(links: &[(u64, u64)], merged: &[MergedPr], closed: &[u64]) -> Self {
        let pages = include_str!("fixtures/rocket.json");
        // The draft #117 closes #97.
        let snapshot = github::parse("acme/rocket", pages, now()).unwrap();
        let pages = include_str!("fixtures/issues.json");
        let mut issues = github::parse_issues("acme/rocket", pages, now()).unwrap();
        issues
            .issues
            .retain(|issue| !closed.contains(&issue.number));
        let pages = include_str!("fixtures/merged.json");
        let mut all_merged = github::parse_merged("acme/rocket", pages, now())
            .unwrap()
            .prs;
        all_merged.extend_from_slice(merged);
        let mut linked: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for &(pr, issue) in links {
            linked.entry(pr).or_default().insert(issue);
        }
        let units = units::units(
            &snapshot.prs,
            &issues.issues,
            &all_merged,
            &linked,
            &[],
            false,
        );
        let stored = stored::fields(&Config::default(), "acme/rocket").unwrap();
        let rules = Config::default().rules("acme/rocket");
        Self {
            units,
            todos: BTreeMap::new(),
            prs: units::rows(&snapshot, &RepoRules::default()),
            issues: rules::issue_rows(&issues, now(), 30),
            merged: all_merged,
            viewer: snapshot.viewer,
            registry: Registry::new([])
                .with_stored(&stored)
                .with_computed(rules.computed.fields()),
        }
    }

    fn parts(&self) -> Vec<Parts<'_>> {
        units::parts(
            &self.units,
            &self.prs,
            &self.issues,
            &self.merged,
            &self.todos,
        )
    }

    fn context<'a>(&'a self, records: &'a Records) -> Context<'a> {
        Context {
            viewer: &self.viewer,
            now: now(),
            records,
            marks: Vec::new(),
        }
    }

    fn passing_with(&self, query: &str, records: &Records) -> Vec<u64> {
        self.keys(query, records)
            .into_iter()
            .map(|key| key.number().unwrap())
            .collect()
    }

    fn keys(&self, query: &str, records: &Records) -> Vec<Key> {
        let query =
            Query::new(query, &self.registry).unwrap_or_else(|e| panic!("{}", e.show(query)));
        let cx = self.context(records);
        self.parts()
            .iter()
            .filter(|unit| query.matches(Item::Unit(unit), &cx))
            .map(|unit| unit.unit.key())
            .collect()
    }

    fn passing(&self, query: &str) -> Vec<u64> {
        self.passing_with(query, &Records::default())
    }

    fn value(&self, unit: u64, key: &str) -> Option<Value> {
        let parts = self.parts();
        let unit = parts
            .iter()
            .find(|parts| parts.unit.key() == Key::GitHub(unit))
            .unwrap();
        let records = Records::default();
        let field = self.registry.get(key).unwrap();
        field.value(Item::Unit(unit), &self.context(&records))
    }

    fn unit(&self, key: u64) -> &Unit {
        self.units
            .iter()
            .find(|unit| unit.key() == Key::GitHub(key))
            .unwrap()
    }
}

fn todo(by: &str) -> Todo {
    Todo {
        title: "Read the launch log".into(),
        note: "Before Friday".into(),
        by: by.into(),
        at: now(),
        done: None,
        issue: None,
    }
}

#[test]
fn an_open_todo_is_in_work_and_its_authors_move() {
    let mut fixtures = Fixtures::new();
    fixtures.todos = BTreeMap::from([(1, todo("ANN")), (2, todo("cy"))]);
    units::add_todos(&mut fixtures.units, &fixtures.todos, None);
    let records = Records::default();
    let keys = |query: &str| fixtures.keys(query, &records);
    for query in [
        "is:todo",
        "stage:todo",
        "has:todo",
        "todo.by:ann",
        "todo.title:log",
        "todo.note:Friday",
    ] {
        assert!(
            Query::new(query, &fixtures.registry).unwrap().only_units(),
            "{query} must select units in a view"
        );
    }
    assert_eq!(keys("is:todo"), [Key::Todo(1), Key::Todo(2)]);
    assert_eq!(keys("stage:todo"), keys("is:todo"));
    assert_eq!(
        keys("todo.title:log todo.note:Friday todo.by:@me"),
        [Key::Todo(1)]
    );
    assert_eq!(keys("is:todo role:implementer"), [Key::Todo(1)]);
    assert_eq!(keys("is:todo next:cy"), [Key::Todo(2)]);
    for view in views::views(&Config::default(), "acme/rocket") {
        let rows = keys(&view.filter);
        assert_eq!(
            rows.contains(&Key::Todo(1)),
            matches!(view.name.as_str(), "work" | "my_move"),
            "{}",
            view.name
        );
        assert_eq!(
            rows.contains(&Key::Todo(2)),
            view.name == "work",
            "{}",
            view.name
        );
    }
}

#[test]
fn a_finished_todo_stays_at_done_for_keep_done_only() {
    let mut fixtures = Fixtures::new();
    let since = Config::default().units.done_since(now()).unwrap();
    let finished = |done| Todo {
        done: Some(done),
        ..todo("ann")
    };
    let expired = since
        .checked_sub(jiff::SignedDuration::from_secs(1))
        .unwrap();
    fixtures.todos = BTreeMap::from([(1, finished(since)), (2, finished(expired))]);
    units::add_todos(&mut fixtures.units, &fixtures.todos, Some(since));
    let records = Records::default();
    let keys = |query: &str| fixtures.keys(query, &records);
    assert_eq!(keys("has:todo"), [Key::Todo(1)]);
    assert_eq!(keys("has:todo stage:done no:next"), [Key::Todo(1)]);
    assert!(keys("is:todo").is_empty());
    assert!(keys("stage:todo").is_empty());

    let mut units = Vec::new();
    units::add_todos(&mut units, &fixtures.todos, None);
    assert!(units.is_empty(), "keep_done = 0");
}

#[test]
fn the_todo_stays_with_its_issue_through_a_pull_request_and_merge() {
    let todo = Todo {
        issue: Some(78),
        ..todo("ann")
    };
    let merged = merged(92, "cy", "main", &[78]);
    for (mut fixtures, stage) in [
        (Fixtures::new(), "new"),
        (Fixtures::with(&[(109, 78)], &[], &[]), "pr_open"),
        (Fixtures::with(&[], &[merged], &[78]), "done"),
    ] {
        fixtures.todos.insert(1, todo.clone());
        units::add_todos(&mut fixtures.units, &fixtures.todos, None);
        assert_eq!(fixtures.passing("has:todo"), [78]);
        assert_eq!(
            fixtures.passing("todo.by:@me todo.title:log todo.note:Friday"),
            [78]
        );
        assert_eq!(fixtures.passing(&format!("has:todo stage:{stage}")), [78]);
        assert!(fixtures.passing("is:todo").is_empty());
        assert!(fixtures.passing("has:todo next:@me").is_empty());
        assert!(fixtures.passing("has:todo title:log").is_empty());
    }
    let mut fixtures = Fixtures::with(&[], &[], &[78]);
    fixtures.todos.insert(1, todo);
    units::add_todos(&mut fixtures.units, &fixtures.todos, None);
    assert!(fixtures.keys("has:todo", &Records::default()).is_empty());
}

fn merged(number: u64, author: &str, base: &str, closes: &[u64]) -> MergedPr {
    MergedPr {
        number,
        title: format!("Merged {number}"),
        url: String::new(),
        author: author.into(),
        merged_at: "2026-12-07T09:00:00Z".parse().unwrap(),
        base: base.into(),
        head: format!("branch-{number}"),
        is_fork: false,
        closes: closes
            .iter()
            .map(|&number| IssueRef {
                number,
                title: String::new(),
            })
            .collect(),
    }
}

fn tags(tags: &[&str]) -> Option<Value> {
    Some(Value::Tags(
        tags.iter().map(|&tag| tag.to_owned()).collect(),
    ))
}

#[test]
fn every_open_item_and_each_merge_lately_is_in_a_unit() {
    let fixtures = Fixtures::new();
    let keys = [
        63, 72, 78, 81, 85, 87, 88, 89, 90, 93, 95, 97, 98, 99, 100, 101, 103, 104, 105, 106, 107,
        109, 110, 111, 112, 115, 116,
    ];
    assert_eq!(fixtures.passing(""), keys);
    assert_eq!(fixtures.passing("is:unit kind:unit"), keys);
    assert_eq!(fixtures.passing("is:pr,issue"), [0; 0]);
    let draft = fixtures.unit(97);
    assert_eq!((&draft.issues, &draft.prs), (&vec![97], &vec![117]));
    assert!(
        fixtures.prs.iter().any(|row| row.pr.number == 112),
        "into release/1.x, which skip_bases could leave out"
    );
}

#[test]
fn pr_reaches_the_open_pull_request_after_github_closed_the_issue() {
    // #92 merged into main and GitHub closed #93. #114, still open, also closes #93.
    let fixtures = Fixtures::with(&[], &[merged(92, "ann", "main", &[93])], &[93]);
    let unit = fixtures.unit(93);
    assert_eq!((&unit.prs, &unit.merged), (&vec![114], &vec![92]));
    assert!(unit.issues.is_empty(), "#93 is closed");
    assert_eq!(fixtures.passing("pr.author:bob"), [93, 95, 106]);
    assert_eq!(
        fixtures.passing("pr.author:ann"),
        [101, 104, 112],
        "#92 is merged"
    );
    assert_eq!(fixtures.passing("merged.author:ann"), [93]);
    assert_eq!(
        fixtures.passing("merged.number:92 pr.number:114 no:issue"),
        [93]
    );
    assert_eq!(
        fixtures.passing("pr.decision:changes_requested"),
        [93, 103, 104, 105]
    );
    let title = Value::Text("Gimbal overshoots on cold starts".into());
    assert_eq!(
        fixtures.value(93, "title"),
        Some(title),
        "#93's, though it closed"
    );
    let merge = "2026-12-07T09:00:00Z".parse().unwrap();
    assert_eq!(
        fixtures.value(93, "updated"),
        Some(Value::Time(merge)),
        "#92 merged after #114 last changed"
    );
}

#[test]
fn pr_reaches_the_open_pull_request_beside_one_merged_into_a_stack() {
    // Merged into a stack's branch, so #95 stays open.
    let stage = merged(92, "ann", "fusion/stage-1", &[95]);
    let fixtures = Fixtures::with(&[], &[stage], &[]);
    let unit = fixtures.unit(95);
    assert_eq!(
        (&unit.issues, &unit.prs, &unit.merged),
        (&vec![95], &vec![102], &vec![92])
    );
    assert_eq!(fixtures.passing("has:issue has:pr has:merged"), [95]);
    assert_eq!(fixtures.passing("issue.number:95 pr.author:ann"), [0; 0]);
    assert_eq!(fixtures.passing("merged.author:ann pr.requested:ann"), [95]);
    assert_eq!(fixtures.passing("all:pr.author:bob issue.number:95"), [95]);
}

#[test]
fn merged_reaches_the_few_facts_of_a_merged_pull_request() {
    let fixtures = Fixtures::new();
    assert_eq!(fixtures.passing("merged.author:bob"), [89]);
    assert_eq!(fixtures.passing("merged.base:fusion/stage-1"), [98]);
    assert_eq!(fixtures.passing("merged.updated:<2d"), [89, 98]);
    assert_eq!(fixtures.passing("merged.title:handshake"), [89]);
    assert_eq!(
        fixtures.passing("has:merged.status,merged.labels"),
        [0; 0],
        "GitHub gives neither for a merged one"
    );
}

#[test]
fn a_pull_request_that_closes_no_issue_is_a_unit_of_its_own() {
    let fixtures = Fixtures::new();
    assert_eq!(
        fixtures.passing("no:issue has:pr"),
        [101, 103, 104, 105, 106, 107, 109, 110, 112]
    );
    assert_eq!(fixtures.passing("pr.author:@me no:issue"), [101, 104, 112]);
    assert_eq!(fixtures.passing("number:101"), [101]);
    let title = Value::Text("Parse launch windows from the schedule file".into());
    assert_eq!(fixtures.value(101, "title"), Some(title));
    let changed = "2026-12-07T16:20:00Z".parse().unwrap();
    assert_eq!(fixtures.value(101, "updated"), Some(Value::Time(changed)));
    for key in ["status", "author", "labels", "assignees", "notes", "was"] {
        assert_eq!(fixtures.value(101, key), None, "{key} is on its parts");
    }
}

#[test]
fn a_unit_with_a_draft() {
    let fixtures = Fixtures::new();
    assert_eq!(fixtures.passing("pr.draft:yes"), [97]);
    assert_eq!(fixtures.passing("is:pr.draft"), [97]);
    assert_eq!(
        fixtures.passing("has:pr pr.draft:no issue.number:97"),
        [0; 0]
    );
    assert_eq!(fixtures.passing("all:pr.draft:yes"), [97]);
    assert_eq!(
        fixtures.passing("all:pr.draft:no"),
        [88, 93, 95, 101, 103, 104, 105, 106, 107, 109, 110, 111, 112],
        "every unit with an open pull request but #97"
    );
    assert_eq!(
        fixtures.passing("-is:draft").len(),
        27,
        "a unit is no draft: its pull requests are"
    );
}

#[test]
fn all_needs_every_part_to_pass_and_one_part_at_least() {
    // #109 works on #88 too, so #88 has two pull requests. Only #109 asks dee.
    let fixtures = Fixtures::with(&[(109, 88)], &[], &[]);
    assert_eq!(fixtures.unit(88).prs, [108, 109]);
    assert_eq!(fixtures.passing("pr.requested:dee"), [88]);
    assert_eq!(fixtures.passing("all:pr.requested:dee"), [0; 0]);
    assert_eq!(fixtures.passing("has:pr.requested"), [88, 95]);
    assert_eq!(fixtures.passing("all:has:pr.requested"), [95]);
    assert_eq!(fixtures.passing("all:pr.author:cy"), [88, 103, 107]);
    assert_eq!(
        fixtures.passing("all:pr.author:cy,ann"),
        [88, 101, 103, 104, 107, 112]
    );
    assert_eq!(
        fixtures.passing("all:merged.author:bob"),
        [89],
        "no unit without a merge passes"
    );
    assert_eq!(fixtures.passing("all:issue.author:dee"), [63, 78]);
    assert!(
        fixtures.passing("-all:issue.author:dee").contains(&101),
        "#101 has no issue, so not every issue of it is dee's"
    );
}

#[test]
fn has_and_no_ask_whether_a_unit_has_such_parts() {
    let fixtures = Fixtures::new();
    assert_eq!(fixtures.passing("has:merged"), [87, 89, 98]);
    assert_eq!(
        fixtures.passing("has:merged no:pr no:issue"),
        [87, 89, 98],
        "nothing left open"
    );
    assert_eq!(
        fixtures.passing("no:pr no:merged"),
        [63, 72, 78, 81, 85, 90, 99, 100, 115, 116]
    );
    assert_eq!(
        fixtures.passing("no:issue"),
        [87, 89, 98, 101, 103, 104, 105, 106, 107, 109, 110, 112],
        "a closed issue does not count"
    );
    assert_eq!(
        fixtures.passing("has:issue.assignees"),
        [81, 88, 93, 95, 116]
    );
    assert_eq!(
        fixtures.passing("has:issue no:issue.assignees"),
        [63, 72, 78, 85, 90, 97, 99, 100, 111, 115]
    );
}

#[test]
fn role_says_what_you_do_in_a_unit() {
    let fixtures = Fixtures::new();
    assert_eq!(
        fixtures.passing("role:implementer"),
        [81, 101, 104, 112],
        "assigned to #81, and the author of the three pull requests"
    );
    assert_eq!(
        fixtures.passing("role:reviewer"),
        [95, 106, 107],
        "asked on #102, and a review that stands on #106 and #107, not on her own #104"
    );
    assert_eq!(fixtures.passing("role:reporter"), [99]);
    assert_eq!(fixtures.value(106, "role"), tags(&["reviewer"]));
    assert_eq!(fixtures.value(63, "role"), None);

    let linked = Fixtures::with(&[(101, 99)], &[], &[]);
    assert_eq!(linked.value(99, "role"), tags(&["implementer", "reporter"]));
    assert_eq!(linked.passing("role:implementer role:reporter"), [99]);
    let merged = Fixtures::with(&[], &[merged(92, "ANN", "main", &[63])], &[]);
    assert_eq!(
        merged.value(63, "role"),
        tags(&["implementer"]),
        "she wrote the merged one"
    );
}

#[test]
fn started_is_set_on_the_issue_by_hand() {
    let fixtures = Fixtures::new();
    let started = fixtures.registry.get("started").unwrap();
    assert_eq!(started.only, Some(gh_tui::fields::Kind::Issue));
    let kept = |v: bool| FieldValue {
        v: v.into(),
        by: "me".into(),
        at: now(),
        basis: String::new(),
        until: "never".into(),
        why: None,
        rules_said: None,
        seen: BTreeMap::new(),
    };
    let mut records = Records::default();
    records.set_field(81, "started", Some(kept(true)));
    records.set_field(97, "started", Some(kept(false)));
    records.set_field(101, "started", Some(kept(true)));
    let passing = |query| fixtures.passing_with(query, &records);
    assert_eq!(passing("issue.started:yes"), [81], "#101 is a pull request");
    assert_eq!(passing("is:issue.started"), [81]);
    assert_eq!(passing("issue.started:no"), [97]);
    assert_eq!(passing("has:issue.started"), [81, 97]);
    assert_eq!(
        passing("started:yes"),
        [0; 0],
        "the unit's own, which it has none of"
    );
}

#[test]
fn a_unit_is_unread_when_one_of_its_parts_is() {
    let mut fixtures = Fixtures::new();
    fixtures.todos.insert(102, todo("ann"));
    units::add_todos(&mut fixtures.units, &fixtures.todos, None);
    let mut records = Records::default();
    let open: Vec<u64> = fixtures.prs.iter().map(|row| row.pr.number).collect();
    let status = |id: &str| Seen::from([(STATUS.to_owned(), id.into())]);
    records.observe(Kind::Pr, &open, &[(102, status("not_reviewed"))], now());
    records.observe(Kind::Pr, &open, &[(102, status("review_requested"))], now());
    assert_eq!(
        fixtures.passing_with("is:unread", &records),
        [95],
        "#102 changed"
    );
    assert_eq!(fixtures.keys("is:read", &records).len(), 27);
    assert_eq!(
        fixtures.keys("is:read is:todo no:number no:todo.changed", &records),
        [Key::Todo(102)]
    );
    assert_eq!(fixtures.keys("#102", &records), [Key::GitHub(95)]);
}

#[test]
fn a_word_searches_the_unit_and_its_parts() {
    let fixtures = Fixtures::new();
    assert_eq!(fixtures.passing("#102"), [95], "a pull request of #95");
    assert_eq!(fixtures.passing("#96"), [89], "a merged one");
    assert_eq!(fixtures.passing("backoff"), [95], "#102's title");
    assert_eq!(
        fixtures.passing("eli"),
        [97, 105],
        "the authors of #117 and #105"
    );
}

#[test]
fn a_view_of_units_passes_the_check_of_the_config() {
    let config: Config = toml::from_str(
        r#"
        [view.started]
        filter = "is:unit issue.started:yes all:pr.plugin.ci:✓ role:implementer"
        "#,
    )
    .unwrap();
    views::check(&config).unwrap_or_else(|e| panic!("{e:?}"));
}

#[test]
fn stage_and_next_follow_a_unit_through_the_workflow() {
    // #92 merged into main and closes #63, which stays open. Work on #72 started.
    let fixtures = Fixtures::with(&[], &[merged(92, "ann", "main", &[63])], &[]);
    let mut records = Records::default();
    let started = FieldValue {
        v: true.into(),
        by: "me".into(),
        at: now(),
        basis: String::new(),
        until: "never".into(),
        why: None,
        rules_said: None,
        seen: BTreeMap::new(),
    };
    records.set_field(72, "started", Some(started));
    let row = fixtures
        .prs
        .iter()
        .find(|row| row.pr.number == 114)
        .unwrap();
    let addressed = FieldValue {
        v: "yes".into(),
        by: "me".into(),
        at: now(),
        basis: gh_tui::records::basis(&row.pr),
        until: "change".into(),
        why: Some("Every point is answered in the thread".into()),
        rules_said: None,
        seen: BTreeMap::new(),
    };
    records.set_field(114, "addressed", Some(addressed));
    let passing = |query| fixtures.passing_with(query, &records);
    assert_eq!(passing("stage:new"), [78, 85, 90, 99, 100, 115]);
    assert_eq!(passing("stage:assigned"), [81, 116]);
    assert_eq!(
        passing("stage:started"),
        [63, 72, 97],
        "a merge with the issue open, started by hand, and a draft"
    );
    assert_eq!(passing("stage:pr_open"), [88, 95, 101, 109, 110, 111]);
    assert_eq!(passing("stage:reviewed"), [103, 104, 105, 106, 112]);
    assert_eq!(
        passing("stage:addressed"),
        [93],
        "addressed says yes on #114, so it is Review Addressed"
    );
    assert_eq!(passing("stage:approved"), [107]);
    assert_eq!(passing("stage:done"), [87, 89, 98]);
    assert_eq!(passing("has:stage").len(), 27, "every unit has one");

    let parts = fixtures.parts();
    let cx = fixtures.context(&records);
    let next = fixtures.registry.get("next").unwrap();
    let next = |key: u64| {
        let unit = parts
            .iter()
            .find(|parts| parts.unit.key() == Key::GitHub(key))
            .unwrap();
        match next.value(Item::Unit(unit), &cx) {
            Some(Value::People(logins)) => logins,
            None => Vec::new(),
            other => panic!("{other:?}"),
        }
    };
    let cases: [(u64, &[&str], &str); 11] = [
        (81, &["ann"], "assigned: the issue's assignees"),
        (72, &[], "started, and nobody is assigned"),
        (
            95,
            &["ann", "flight-software"],
            "PR open: those asked to review #102",
        ),
        (88, &["cy"], "PR open, nobody asked: #108's author"),
        (
            93,
            &["cy"],
            "#114's review is addressed: whoever asked for changes",
        ),
        (
            104,
            &["bob"],
            "the author of #104 responded: whoever asked for changes",
        ),
        (105, &["eli"], "changes asked: #105's author"),
        (106, &["bob"], "reviewed: #106's author"),
        (107, &["cy"], "approved: #107's author"),
        (87, &[], "done"),
        (78, &[], "new"),
    ];
    for (key, people, why) in cases {
        assert_eq!(next(key), people, "#{key}: {why}");
    }
    assert_eq!(passing("next:@me"), [81, 95, 101, 112], "ann's move");
}

#[test]
fn stage_reads_started_from_the_records_file() {
    let fixtures = Fixtures::new();
    let started = |until: &str| FieldValue {
        v: true.into(),
        by: "me".into(),
        at: now(),
        basis: "issue.0".into(),
        until: until.into(),
        why: None,
        rules_said: None,
        seen: BTreeMap::new(),
    };
    let mut records = Records::default();
    records.set_field(72, "started", Some(started("change")));
    assert_eq!(
        fixtures.passing_with("stage:new number:72", &records),
        [72],
        "#72 has comments since, so a value until change has ended"
    );
    records.set_field(72, "started", Some(started("never")));
    let parts = fixtures.parts();
    let unit = parts
        .iter()
        .find(|parts| parts.unit.key() == Key::GitHub(72))
        .unwrap();
    let rules = Config::default().rules("acme/rocket");
    let explained = rules
        .computed
        .explain("stage", Item::Unit(unit), &fixtures.context(&records))
        .unwrap();
    assert!(
        explained.contains("stage is Started, from rule 8.\n"),
        "{explained}"
    );
    assert!(
        explained.contains("\n 8  yes  issue.started:yes → started\n"),
        "{explained}"
    );
}

#[test]
fn stage_reads_a_status_set_by_hand_on_a_pull_request() {
    let fixtures = Fixtures::new();
    let row = fixtures
        .prs
        .iter()
        .find(|row| row.pr.number == 102)
        .unwrap();
    let mut records = Records::default();
    assert_eq!(
        fixtures.passing_with("stage:pr_open number:95", &records),
        [95]
    );
    let value = FieldValue {
        v: "changes_requested".into(),
        by: "me".into(),
        at: now(),
        basis: gh_tui::records::basis(&row.pr),
        until: "change".into(),
        why: None,
        rules_said: Some("review_requested".into()),
        seen: BTreeMap::new(),
    };
    records.set_field(102, "status", Some(value));
    let passing = |query| fixtures.passing_with(query, &records);
    assert_eq!(passing("pr.status:changes_requested number:95"), [95]);
    assert_eq!(
        passing("stage:reviewed number:95"),
        [95],
        "#102 is reviewed"
    );
    assert_eq!(passing("next:bob number:95"), [95], "the author's move");
}
