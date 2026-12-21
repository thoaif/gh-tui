//! A unit of work joins an issue and the pull requests that close it on one line. A
//! todo, an issue or a pull request can also be a unit of its own. [`add_todos`] joins
//! a promoted todo to its issue. GitHub's closing references make the units, with the
//! links set by hand (`gh-tui link`) and, with `join_stacks`, the rest of a stack. A unit
//! holds the numbers of its parts, and [`parts`] looks them up, so that a filter can read
//! the unit as a [`crate::fields::Item::Unit`]. It keeps an issue after the issue closes, for
//! the reasons in `docs/adr/0005-units-keep-closed-issues.md`. Every function here is pure.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;

use jiff::{SignedDuration, Span, SpanRelativeTo, Timestamp};
use serde::{Deserialize, Deserializer};

use crate::model::{Issue, IssueRef, MergedPr, Pr, Snapshot};
use crate::records::Todo;
use crate::rules::{IssueRow, RepoRules, Row};

/// The `[units]` part of the config.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UnitSettings {
    /// Merged work and finished todos stay as Done this long. Zero turns that off.
    #[serde(deserialize_with = "length")]
    pub keep_done: SignedDuration,
    /// A pull request that closes no issue joins the unit of its stack, when only one unit in
    /// the stack has an issue.
    pub join_stacks: bool,
}

impl Default for UnitSettings {
    fn default() -> Self {
        Self {
            keep_done: SignedDuration::from_hours(3 * 24),
            join_stacks: false,
        }
    }
}

impl UnitSettings {
    /// When the oldest merge that still counts as Done was, at `now`: the time
    /// [`crate::github::fetch_merged`] takes. `None` when `keep_done` is zero.
    pub fn done_since(&self, now: Timestamp) -> Option<Timestamp> {
        if self.keep_done.is_zero() {
            return None;
        }
        Some(now.checked_sub(self.keep_done).unwrap_or(Timestamp::MIN))
    }
}

fn length<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SignedDuration, D::Error> {
    let text = String::deserialize(deserializer)?;
    let length = text
        .parse::<Span>()
        .and_then(|span| span.to_duration(SpanRelativeTo::days_are_24_hours()))
        .ok()
        .filter(|length| !length.is_negative());
    length.ok_or_else(|| {
        serde::de::Error::custom(format!(
            "`{text}` is not a length of time such as \"3d\" or \"12h\""
        ))
    })
}

/// Local todo ids and GitHub numbers have separate sequences.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Todo(u64),
    GitHub(u64),
}

impl Key {
    pub fn number(self) -> Option<u64> {
        match self {
            Self::GitHub(number) => Some(number),
            Self::Todo(_) => None,
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Todo(id) => write!(f, "T{id}"),
            Self::GitHub(number) => write!(f, "#{number}"),
        }
    }
}

/// A todo, an issue with its pull requests, or a pull request on its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unit {
    /// Local todo ids, including those that became issues in this unit.
    pub todos: Vec<u64>,
    /// Its open issues, by number.
    pub issues: Vec<u64>,
    /// Its closed issues, by number, with their titles. A unit keeps an issue after it
    /// closes while one of its pull requests is open or merged lately.
    pub closed_issues: Vec<IssueRef>,
    /// Its open pull requests, drafts included, by number.
    pub prs: Vec<u64>,
    /// Its pull requests merged within `keep_done`, by number.
    pub merged: Vec<u64>,
}

impl Unit {
    /// The first issue, open or closed, else the pull request, else the standalone todo.
    pub fn key(&self) -> Key {
        self.github_number()
            .map(Key::GitHub)
            .or_else(|| self.todos.first().copied().map(Key::Todo))
            .expect("a unit has at least one part")
    }

    fn github_number(&self) -> Option<u64> {
        let open = self.issues.first().copied();
        let closed = self.closed_issues.first().map(|issue| issue.number);
        let issue = open.into_iter().chain(closed).min();
        issue
            .or(self.prs.first().copied())
            .or(self.merged.first().copied())
    }

    /// GitHub numbers only.
    pub fn numbers(&self) -> impl Iterator<Item = u64> + '_ {
        let closed = self.closed_issues.iter().map(|issue| issue.number);
        let pulls = self.prs.iter().chain(&self.merged).copied();
        self.issues.iter().copied().chain(closed).chain(pulls)
    }
}

/// Groups the open pull requests `prs`, drafts included, the open `issues` and the pull
/// requests `merged` lately into units, ordered by key. A pull request joins the issues its
/// closing references name (`Pr::closes`, `MergedPr::closes` and `Issue::fixes`) and the
/// issues `links` name, and whatever is joined is one unit. An issue that is not in
/// `issues` counts as closed, so read the open issues first.
///
/// A link counts while its pull request is open or merged lately, and its issue is open,
/// named by a closing reference, or in `linked`, which [`links_to_read`] says to read.
pub fn units(
    prs: &[Pr],
    issues: &[Issue],
    merged: &[MergedPr],
    links: &BTreeMap<u64, BTreeSet<u64>>,
    linked: &[IssueRef],
    join_stacks: bool,
) -> Vec<Unit> {
    let prs: Vec<&Pr> = prs.iter().collect();
    let issues: Vec<&Issue> = issues.iter().collect();
    let merged: Vec<&MergedPr> = merged.iter().collect();
    group(&prs, &issues, &merged, links, linked, join_stacks)
}

pub fn group(
    prs: &[&Pr],
    issues: &[&Issue],
    merged: &[&MergedPr],
    links: &BTreeMap<u64, BTreeSet<u64>>,
    linked: &[IssueRef],
    join_stacks: bool,
) -> Vec<Unit> {
    let open: HashSet<u64> = prs.iter().map(|pr| pr.number).collect();
    let open_issues: HashSet<u64> = issues.iter().map(|issue| issue.number).collect();
    // A pull request merged between two reads can be in both. The open one counts until
    // the next read.
    let merged: Vec<&MergedPr> = merged
        .iter()
        .copied()
        .filter(|pr| !open.contains(&pr.number))
        .collect();
    let pr_part = |number: u64| {
        if open.contains(&number) {
            Some(Part::Pr(number))
        } else if merged.iter().any(|pr| pr.number == number) {
            Some(Part::Merged(number))
        } else {
            None
        }
    };
    let mut titles: HashMap<u64, &str> = HashMap::new();
    let named = prs.iter().flat_map(|pr| &pr.closes);
    let named = named.chain(merged.iter().flat_map(|pr| &pr.closes));
    for issue in named.chain(linked) {
        titles.entry(issue.number).or_insert(&issue.title);
    }

    let mut parts: BTreeSet<Part> = BTreeSet::new();
    parts.extend(prs.iter().map(|pr| Part::Pr(pr.number)));
    parts.extend(merged.iter().map(|pr| Part::Merged(pr.number)));
    parts.extend(issues.iter().map(|issue| Part::Issue(issue.number)));
    let mut groups = Groups::default();
    let mut join = |pr: Part, issue: u64| {
        parts.insert(Part::Issue(issue));
        groups.join(pr, Part::Issue(issue));
    };
    for pr in prs {
        for issue in &pr.closes {
            join(Part::Pr(pr.number), issue.number);
        }
    }
    for pr in &merged {
        for issue in &pr.closes {
            join(Part::Merged(pr.number), issue.number);
        }
    }
    for issue in issues {
        for pr in issue.fixes.iter().filter_map(|number| pr_part(*number)) {
            join(pr, issue.number);
        }
    }
    for (pr, linked) in links {
        let Some(pr) = pr_part(*pr) else {
            continue;
        };
        for issue in linked {
            if open_issues.contains(issue) || titles.contains_key(issue) {
                join(pr, *issue);
            }
        }
    }
    if join_stacks {
        let with_issue: HashSet<Part> = parts
            .iter()
            .filter(|part| matches!(part, Part::Issue(_)))
            .map(|part| groups.find(*part))
            .collect();
        join_stacked(&mut groups, &with_issue, prs, &merged);
    }

    // The parts in order: issues, open pull requests and merged ones, each by number.
    let mut units: BTreeMap<Part, Unit> = BTreeMap::new();
    for part in parts {
        let unit = units.entry(groups.find(part)).or_default();
        match part {
            Part::Issue(number) if open_issues.contains(&number) => unit.issues.push(number),
            // Every closed issue came from a closing reference or `linked`, with its title.
            Part::Issue(number) => unit.closed_issues.push(IssueRef {
                number,
                title: titles[&number].to_owned(),
            }),
            Part::Pr(number) => unit.prs.push(number),
            Part::Merged(number) => unit.merged.push(number),
        }
    }
    let mut units: Vec<Unit> = units.into_values().collect();
    units.sort_by_key(Unit::key);
    units
}

/// Adds local todos before the GitHub units. A promoted todo follows its issue for
/// as long as that issue is in a unit, including after it closes.
pub fn add_todos(units: &mut Vec<Unit>, todos: &BTreeMap<u64, Todo>, since: Option<Timestamp>) {
    if todos.is_empty() {
        return;
    }
    let mut by_issue = HashMap::new();
    for (index, unit) in units.iter().enumerate() {
        for &number in &unit.issues {
            by_issue.insert(number, index);
        }
        for issue in &unit.closed_issues {
            by_issue.insert(issue.number, index);
        }
    }
    let mut local = Vec::new();
    for (&id, todo) in todos {
        if let Some(number) = todo.issue {
            if let Some(&index) = by_issue.get(&number) {
                units[index].todos.push(id);
            }
        } else if todo
            .done
            .is_none_or(|done| since.is_some_and(|since| done >= since))
        {
            local.push(Unit {
                todos: vec![id],
                ..Unit::default()
            });
        }
    }
    units.splice(..0, local);
}

/// The issues that `links` name and [`units`] has no title for, to read with
/// [`crate::github::fetch_issue_refs`] and pass to it as `linked`. They are neither open
/// nor named by a closing reference: issues that closed after they were linked, or numbers
/// that name no issue. Only the links of pull requests that are open or merged lately
/// count, and a number that names one of those pull requests is left out.
pub fn links_to_read(
    prs: &[Pr],
    issues: &[Issue],
    merged: &[MergedPr],
    links: &BTreeMap<u64, BTreeSet<u64>>,
) -> Vec<u64> {
    let pulls: HashSet<u64> = prs
        .iter()
        .map(|pr| pr.number)
        .chain(merged.iter().map(|pr| pr.number))
        .collect();
    let named = prs.iter().flat_map(|pr| &pr.closes);
    let named = named.chain(merged.iter().flat_map(|pr| &pr.closes));
    let mut known: HashSet<u64> = issues.iter().map(|issue| issue.number).collect();
    known.extend(named.map(|issue| issue.number));
    known.extend(&pulls);
    let wanted: BTreeSet<u64> = links
        .iter()
        .filter(|(pr, _)| pulls.contains(pr))
        .flat_map(|(_, linked)| linked)
        .filter(|issue| !known.contains(issue))
        .copied()
        .collect();
    wanted.into_iter().collect()
}

/// Joins each pull request that is in no unit with an issue to the unit of its stack, when
/// the stack has only one unit with an issue. `with_issue` holds the groups that have one.
/// A stack is the pull requests joined through their base branches, as `rules::rows` works
/// them out: a pull request is stacked on the open one whose head branch is its base. A
/// merged pull request can be stacked on another, but nothing is stacked on it, because its
/// work is in its base branch now.
fn join_stacked(
    groups: &mut Groups,
    with_issue: &HashSet<Part>,
    prs: &[&Pr],
    merged: &[&MergedPr],
) {
    // A fork's branch is left out, because it can share a name with a branch here.
    let owner: HashMap<&str, u64> = prs
        .iter()
        .filter(|pr| !pr.is_fork)
        .map(|pr| (pr.head.as_str(), pr.number))
        .collect();
    let bases = prs
        .iter()
        .map(|pr| (Part::Pr(pr.number), pr.base.as_str()))
        .chain(
            merged
                .iter()
                .map(|pr| (Part::Merged(pr.number), pr.base.as_str())),
        );
    let mut stacks = Groups::default();
    let mut members = Vec::new();
    for (part, base) in bases {
        if let Some(parent) = owner.get(base) {
            stacks.join(part, Part::Pr(*parent));
        }
        members.push((part, groups.find(part)));
    }
    let mut units_in: HashMap<Part, BTreeSet<Part>> = HashMap::new();
    for (part, unit) in &members {
        if with_issue.contains(unit) {
            units_in
                .entry(stacks.find(*part))
                .or_default()
                .insert(*unit);
        }
    }
    for (part, unit) in members {
        if with_issue.contains(&unit) {
            continue;
        }
        let only = units_in
            .get(&stacks.find(part))
            .filter(|units| units.len() == 1)
            .and_then(BTreeSet::first);
        if let Some(only) = only {
            groups.join(part, *only);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Parts<'a> {
    pub unit: &'a Unit,
    pub todos: Vec<(u64, &'a Todo)>,
    pub issues: Vec<&'a IssueRow>,
    pub prs: Vec<&'a Row>,
    pub merged: Vec<&'a MergedPr>,
}

impl<'a> Parts<'a> {
    /// The todo while it is still a unit of its own.
    pub fn todo(&self) -> Option<&'a Todo> {
        self.todos
            .first()
            .map(|(_, todo)| *todo)
            .filter(|todo| todo.issue.is_none())
    }

    pub fn title(&self) -> &'a str {
        let Some(key) = self.unit.github_number() else {
            return self.todo().map_or("", |todo| &todo.title);
        };
        let open = self.issues.iter().find(|row| row.issue.number == key);
        let mut closed = self.unit.closed_issues.iter();
        let closed = closed.find(|issue| issue.number == key);
        let title = open
            .map(|row| &row.issue.title)
            .or(closed.map(|issue| &issue.title))
            .or(self.prs.first().map(|row| &row.pr.title))
            .or(self.merged.first().map(|pr| &pr.title));
        title.map_or("", String::as_str)
    }

    pub fn updated(&self) -> Option<Timestamp> {
        let issues = self.issues.iter().map(|row| row.issue.updated_at);
        let pulls = self.prs.iter().map(|row| row.pr.updated_at);
        let merges = self.merged.iter().map(|pr| pr.merged_at);
        issues
            .chain(pulls)
            .chain(merges)
            .max()
            .or_else(|| self.todo().map(|todo| todo.done.unwrap_or(todo.at)))
    }
}

/// Looks up the parts of `units`: the open pull requests in `prs`, which [`rows`] gives, the
/// open issues in `issues`, merged pull requests in `merged` and local todos in `todos`.
pub fn parts<'a>(
    units: &'a [Unit],
    prs: &'a [Row],
    issues: &'a [IssueRow],
    merged: &'a [MergedPr],
    todos: &'a BTreeMap<u64, Todo>,
) -> Vec<Parts<'a>> {
    let prs: HashMap<u64, &Row> = prs.iter().map(|row| (row.pr.number, row)).collect();
    let issues: HashMap<u64, &IssueRow> =
        issues.iter().map(|row| (row.issue.number, row)).collect();
    let merged: HashMap<u64, &MergedPr> = merged.iter().map(|pr| (pr.number, pr)).collect();
    units
        .iter()
        .map(|unit| Parts {
            unit,
            todos: unit
                .todos
                .iter()
                .filter_map(|&id| Some((id, todos.get(&id)?)))
                .collect(),
            issues: unit
                .issues
                .iter()
                .filter_map(|n| issues.get(n).copied())
                .collect(),
            prs: unit
                .prs
                .iter()
                .filter_map(|n| prs.get(n).copied())
                .collect(),
            merged: unit
                .merged
                .iter()
                .filter_map(|n| merged.get(n).copied())
                .collect(),
        })
        .collect()
}

pub fn rows(snapshot: &Snapshot, rules: &RepoRules) -> Vec<Row> {
    let every = RepoRules {
        include_drafts: true,
        skip_bases: Vec::new(),
        ..rules.clone()
    };
    crate::rules::rows(snapshot, &every)
}

/// A key whose saved data moves to another key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Move {
    pub from: u64,
    pub to: u64,
}

/// Where the data saved under `keys` moves now that the units are `units`. A key numbers a
/// part of its unit, and the data follows that part: when a pull request with no issue gets
/// one, its data moves to the issue's number. A key whose part is in no unit stays where it
/// is. Several keys can move to one, which can have data of its own already. Which to keep
/// is up to the caller.
pub fn moves(keys: impl IntoIterator<Item = u64>, units: &[Unit]) -> Vec<Move> {
    let key_of: HashMap<u64, u64> = units
        .iter()
        .filter_map(|unit| Some((unit, unit.github_number()?)))
        .flat_map(|(unit, key)| unit.numbers().map(move |number| (number, key)))
        .collect();
    keys.into_iter()
        .filter_map(|from| {
            let to = *key_of.get(&from)?;
            (to != from).then_some(Move { from, to })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Part {
    Issue(u64),
    Pr(u64),
    Merged(u64),
}

#[derive(Default)]
struct Groups {
    parent: HashMap<Part, Part>,
}

impl Groups {
    fn find(&self, mut part: Part) -> Part {
        while let Some(parent) = self.parent.get(&part) {
            part = *parent;
        }
        part
    }

    fn join(&mut self, a: Part, b: Part) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent.insert(a, b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{IssueRef, Threads};

    fn at() -> Timestamp {
        "2026-12-08T09:00:00Z".parse().unwrap()
    }

    fn pr(number: u64) -> Pr {
        Pr {
            number,
            title: format!("Pull request {number}"),
            url: String::new(),
            author: "author".into(),
            base: "main".into(),
            head: format!("branch-{number}"),
            base_oid: String::new(),
            head_oid: String::new(),
            is_draft: false,
            is_fork: false,
            updated_at: at(),
            decision: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            requested: Vec::new(),
            reviews: Vec::new(),
            pushed_at: None,
            checks: None,
            comments: Vec::new(),
            threads: Threads::default(),
            closes: Vec::new(),
        }
    }

    fn closing(number: u64, closes: &[u64]) -> Pr {
        Pr {
            closes: refs(closes),
            ..pr(number)
        }
    }

    fn stacked(number: u64, on: u64) -> Pr {
        Pr {
            base: format!("branch-{on}"),
            ..pr(number)
        }
    }

    fn issue(number: u64, fixes: &[u64]) -> Issue {
        Issue {
            number,
            title: format!("Issue {number}"),
            url: String::new(),
            author: "reporter".into(),
            author_on_team: false,
            created_at: at(),
            updated_at: at(),
            milestone: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            thumbs_up: 0,
            comment_count: 0,
            comments: Vec::new(),
            latest: None,
            fixes: fixes.to_vec(),
        }
    }

    fn merged(number: u64, closes: &[u64]) -> MergedPr {
        MergedPr {
            number,
            title: format!("Pull request {number}"),
            url: String::new(),
            author: "author".into(),
            merged_at: at(),
            base: "main".into(),
            head: format!("branch-{number}"),
            is_fork: false,
            closes: refs(closes),
        }
    }

    fn refs(numbers: &[u64]) -> Vec<IssueRef> {
        numbers
            .iter()
            .map(|number| IssueRef {
                number: *number,
                title: format!("Issue {number}"),
            })
            .collect()
    }

    fn unit(issues: &[u64], prs: &[u64], merged: &[u64]) -> Unit {
        Unit {
            todos: Vec::new(),
            issues: issues.to_vec(),
            closed_issues: Vec::new(),
            prs: prs.to_vec(),
            merged: merged.to_vec(),
        }
    }

    fn done(closed: &[u64], prs: &[u64], merged: &[u64]) -> Unit {
        Unit {
            closed_issues: refs(closed),
            ..unit(&[], prs, merged)
        }
    }

    fn group(prs: &[Pr], issues: &[Issue], join_stacks: bool) -> Vec<Unit> {
        units(prs, issues, &[], &BTreeMap::new(), &[], join_stacks)
    }

    fn todo() -> Todo {
        Todo {
            title: "Read the log".into(),
            note: "Before the launch".into(),
            by: "ann".into(),
            at: at(),
            done: None,
            issue: None,
        }
    }

    #[test]
    fn a_todo_and_an_issue_of_the_same_number_are_separate_units() {
        let mut units = group(&[pr(104)], &[issue(95, &[104])], false);
        let todos = BTreeMap::from([(95, todo())]);
        add_todos(&mut units, &todos, None);
        let keys: Vec<String> = units.iter().map(|u| u.key().to_string()).collect();
        assert_eq!(keys, ["T95", "#95"]);
        assert_eq!(units[0].key().number(), None);
        assert!(units[0].numbers().next().is_none());
        assert_eq!(moves([95, 104], &units), [Move { from: 104, to: 95 }]);
    }

    #[test]
    fn an_issue_with_no_pull_request_is_a_unit_and_so_is_a_pull_request_with_no_issue() {
        let units = group(&[pr(110)], &[issue(88, &[])], false);
        assert_eq!(units, [unit(&[88], &[], &[]), unit(&[], &[110], &[])]);
        assert_eq!(units[1].key(), Key::GitHub(110));
    }

    #[test]
    fn an_issue_with_two_pull_requests_is_one_unit() {
        let units = group(&[pr(104), pr(105)], &[issue(95, &[105, 104])], false);
        assert_eq!(units, [unit(&[95], &[104, 105], &[])]);
        assert_eq!(units[0].key(), Key::GitHub(95));
    }

    #[test]
    fn a_pull_request_that_closes_two_issues_joins_them_under_the_first() {
        let units = group(&[pr(104)], &[issue(96, &[104]), issue(95, &[104])], false);
        assert_eq!(units, [unit(&[95, 96], &[104], &[])]);
        assert_eq!(units[0].key(), Key::GitHub(95));
    }

    #[test]
    fn drafts_and_pull_requests_into_any_base_are_in_units() {
        let draft = Pr {
            is_draft: true,
            ..pr(104)
        };
        let release = Pr {
            base: "release/1.x".into(),
            ..pr(105)
        };
        let units = group(&[draft, release], &[issue(95, &[104])], false);
        assert_eq!(units, [unit(&[95], &[104], &[]), unit(&[], &[105], &[])]);
    }

    #[test]
    fn a_link_by_hand_joins_like_a_closing_reference() {
        let links = BTreeMap::from([(104, BTreeSet::from([95])), (110, BTreeSet::from([88]))]);
        let units = units(
            &[pr(104), pr(110)],
            &[issue(95, &[]), issue(96, &[])],
            &[],
            &links,
            &[],
            false,
        );
        assert_eq!(
            units,
            [
                unit(&[95], &[104], &[]),
                unit(&[96], &[], &[]),
                unit(&[], &[110], &[])
            ],
            "#88 is not open, so the link to it does nothing"
        );
    }

    #[test]
    fn a_merged_pull_request_brings_the_issue_it_closed() {
        let units = units(
            &[pr(104)],
            &[issue(95, &[104])],
            &[merged(90, &[86]), merged(91, &[95]), merged(92, &[])],
            &BTreeMap::new(),
            &[],
            false,
        );
        assert_eq!(
            units,
            [
                done(&[86], &[], &[90]),
                unit(&[], &[], &[92]),
                unit(&[95], &[104], &[91]),
            ],
            "by key, with #95 still open"
        );
        assert_eq!(units[0].closed_issues[0].title, "Issue 86");
    }

    #[test]
    fn an_open_pull_request_keeps_the_issue_another_one_closed() {
        let before = group(
            &[closing(104, &[95]), closing(105, &[95])],
            &[issue(95, &[104, 105])],
            false,
        );
        assert_eq!(before, [unit(&[95], &[104, 105], &[])]);
        // #104 merged, and GitHub closed #95.
        let after = units(
            &[closing(105, &[95])],
            &[],
            &[merged(104, &[95])],
            &BTreeMap::new(),
            &[],
            false,
        );
        assert_eq!(after, [done(&[95], &[105], &[104])]);
        assert_eq!(after[0].key(), Key::GitHub(95));
        assert_eq!(moves([95], &after), [], "the key stays");
    }

    #[test]
    fn join_stacks_pulls_a_stack_into_its_only_unit() {
        // 113 is in a fork, so 114 is on main though its base has the name of 113's branch.
        let fork = Pr {
            is_fork: true,
            ..pr(113)
        };
        let prs = [
            pr(107),
            stacked(108, 107),
            stacked(109, 108),
            stacked(110, 107),
            fork,
            stacked(114, 113),
        ];
        let issues = [issue(88, &[108])];
        assert_eq!(
            group(&prs, &issues, false),
            [
                unit(&[88], &[108], &[]),
                unit(&[], &[107], &[]),
                unit(&[], &[109], &[]),
                unit(&[], &[110], &[]),
                unit(&[], &[113], &[]),
                unit(&[], &[114], &[]),
            ]
        );
        assert_eq!(
            group(&prs, &issues, true),
            [
                unit(&[88], &[107, 108, 109, 110], &[]),
                unit(&[], &[113], &[]),
                unit(&[], &[114], &[]),
            ]
        );
    }

    #[test]
    fn a_stack_with_two_units_leaves_the_rest_alone() {
        let prs = [pr(107), stacked(108, 107), stacked(109, 108)];
        let issues = [issue(88, &[107]), issue(89, &[109])];
        assert_eq!(
            group(&prs, &issues, true),
            [
                unit(&[88], &[107], &[]),
                unit(&[89], &[109], &[]),
                unit(&[], &[108], &[]),
            ]
        );
    }

    #[test]
    fn a_merge_into_a_stack_leaves_the_issue_open_and_joins_the_stack() {
        // #108 said "Closes #88" and merged into #107's branch, not the default one, so
        // #88 is still open. A merged pull request is not among an issue's `fixes`.
        let stage_2 = MergedPr {
            base: "branch-107".into(),
            ..merged(108, &[88])
        };
        let group = |join_stacks| {
            let merged = [stage_2.clone()];
            units(
                &[pr(107)],
                &[issue(88, &[])],
                &merged,
                &BTreeMap::new(),
                &[],
                join_stacks,
            )
        };
        assert_eq!(
            group(false),
            [unit(&[88], &[], &[108]), unit(&[], &[107], &[])]
        );
        assert_eq!(group(true), [unit(&[88], &[107], &[108])]);
    }

    #[test]
    fn a_link_keeps_an_issue_that_closed() {
        // #95 closed after it was linked. #120 names nothing, and #104 is a pull request.
        let links = BTreeMap::from([
            (110, BTreeSet::from([95, 104, 120])),
            (130, BTreeSet::from([96])),
        ]);
        let prs = [pr(104), pr(110)];
        assert_eq!(
            links_to_read(&prs, &[], &[], &links),
            [95, 120],
            "#130 is not open"
        );
        let units = |linked: &[IssueRef]| super::units(&prs, &[], &[], &links, linked, false);
        assert_eq!(
            units(&[]),
            [unit(&[], &[104], &[]), unit(&[], &[110], &[])],
            "nothing is known of #95 yet"
        );
        // What `fetch_issue_refs` gives for 95 and 120.
        assert_eq!(
            units(&refs(&[95])),
            [done(&[95], &[110], &[]), unit(&[], &[104], &[])]
        );
    }

    #[test]
    fn data_moves_to_the_issue_a_pull_request_gets() {
        let before = group(&[pr(104), pr(110)], &[issue(95, &[104])], false);
        assert_eq!(before[1].key(), Key::GitHub(110));
        let after = group(&[pr(104), pr(110)], &[issue(95, &[104, 110])], false);
        assert_eq!(
            moves([95, 110, 120], &after),
            [Move { from: 110, to: 95 }],
            "95 keeps its key, and 120 is in no unit"
        );
        assert_eq!(moves([95, 110], &before), []);
    }

    #[test]
    fn keep_done_takes_days_or_hours() {
        let units = |toml: &str| toml::from_str::<crate::config::Config>(toml).map(|c| c.units);
        let defaults = units("").unwrap();
        assert_eq!(defaults.keep_done, SignedDuration::from_hours(72));
        assert_eq!(
            defaults.done_since(at()),
            Some("2026-12-05T09:00:00Z".parse().unwrap())
        );
        assert!(!defaults.join_stacks);
        let set = units("[units]\nkeep_done = \"7d\"\njoin_stacks = true").unwrap();
        assert_eq!(set.keep_done, SignedDuration::from_hours(7 * 24));
        assert!(set.join_stacks);
        let off = units("[units]\nkeep_done = \"0d\"").unwrap();
        assert_eq!(off.done_since(at()), None);
        let hours = units("[units]\nkeep_done = \"36h\"").unwrap();
        assert_eq!(hours.keep_done, SignedDuration::from_hours(36));
        for bad in ["3", "-1d", "1 month", "soon"] {
            let error = units(&format!("[units]\nkeep_done = \"{bad}\"")).unwrap_err();
            assert!(
                error.to_string().contains("is not a length of time"),
                "{bad}: {error}"
            );
        }
        assert!(units("[units]\nkeep = \"1d\"").is_err(), "a misspelt key");
    }
}
