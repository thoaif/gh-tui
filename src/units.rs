//! Units of work: an issue together with the pull requests that close it, so that a view
//! can show them as one line. A unit can also be an issue with no pull request yet, or a
//! pull request that closes no issue. GitHub's closing references make the units, with the
//! links set by hand (`gh-tui link`) and, with `join_stacks`, the rest of a stack. A unit
//! holds the numbers of its parts, which the snapshot, the issues and the merged pull
//! requests give the rest of. Every function here is pure.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use jiff::{SignedDuration, Span, SpanRelativeTo, Timestamp};
use serde::{Deserialize, Deserializer};

use crate::model::{Issue, MergedPr, Pr};

/// The `[units]` part of the config.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UnitSettings {
    /// Merged work stays as Done this long. Zero turns that off.
    #[serde(deserialize_with = "length")]
    pub keep_done: SignedDuration,
    /// A pull request that closes no issue joins the unit of its stack, when the stack has
    /// only one.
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

/// A length of time such as `3d` or `36h`. A day is 24 hours.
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

/// An issue together with the pull requests that close it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// Its issues, by number. The first one titles the unit. An issue that is not open
    /// comes from a merged pull request's closing references, which give its title.
    pub issues: Vec<u64>,
    /// Its open pull requests, drafts included, by number.
    pub prs: Vec<u64>,
    /// Its pull requests merged within `keep_done`, by number.
    pub merged: Vec<u64>,
}

impl Unit {
    /// The number its data is saved under: its first issue's, or its pull request's when it
    /// has no issue. A unit with no issue has one pull request.
    pub fn key(&self) -> u64 {
        let first = self.issues.first().or(self.prs.first());
        *first
            .or(self.merged.first())
            .expect("a unit has at least one part")
    }

    /// The numbers of all its parts.
    pub fn numbers(&self) -> impl Iterator<Item = u64> + '_ {
        self.issues
            .iter()
            .chain(&self.prs)
            .chain(&self.merged)
            .copied()
    }
}

/// Groups the open pull requests `prs`, drafts included, the open `issues` and the pull
/// requests `merged` lately into units, ordered by key. An issue is joined to the pull
/// requests its closing references (`Issue::fixes`) and `links` name, and a merged pull
/// request to the issues it closes. Whatever is joined is one unit: an issue with two pull
/// requests, or a pull request with the two issues it closes. A link counts while its pull
/// request is open or merged lately, and its issue is open or named by a merged one.
pub fn units(
    prs: &[Pr],
    issues: &[Issue],
    merged: &[MergedPr],
    links: &BTreeMap<u64, BTreeSet<u64>>,
    join_stacks: bool,
) -> Vec<Unit> {
    let open: HashSet<u64> = prs.iter().map(|pr| pr.number).collect();
    // A pull request merged between two reads can be in both. The open one counts until
    // the next read.
    let merged: Vec<&MergedPr> = merged
        .iter()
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

    let mut parts: BTreeSet<Part> = BTreeSet::new();
    parts.extend(prs.iter().map(|pr| Part::Pr(pr.number)));
    parts.extend(issues.iter().map(|issue| Part::Issue(issue.number)));
    let mut groups = Groups::default();
    for pr in &merged {
        parts.insert(Part::Merged(pr.number));
        for issue in &pr.closes {
            parts.insert(Part::Issue(issue.number));
            groups.join(Part::Merged(pr.number), Part::Issue(issue.number));
        }
    }
    for issue in issues {
        for pr in issue.fixes.iter().filter_map(|number| pr_part(*number)) {
            groups.join(Part::Issue(issue.number), pr);
        }
    }
    for (pr, linked) in links {
        let Some(pr) = pr_part(*pr) else {
            continue;
        };
        for issue in linked {
            if parts.contains(&Part::Issue(*issue)) {
                groups.join(pr, Part::Issue(*issue));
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
        let unit = units.entry(groups.find(part)).or_insert_with(|| Unit {
            issues: Vec::new(),
            prs: Vec::new(),
            merged: Vec::new(),
        });
        match part {
            Part::Issue(number) => unit.issues.push(number),
            Part::Pr(number) => unit.prs.push(number),
            Part::Merged(number) => unit.merged.push(number),
        }
    }
    let mut units: Vec<Unit> = units.into_values().collect();
    units.sort_by_key(Unit::key);
    units
}

/// Joins each pull request that is in no unit with an issue to the unit of its stack, when
/// the stack has only one unit with an issue. `with_issue` holds the groups that have one.
/// A stack is the pull requests joined through their base branches, as `rules::rows` works
/// them out: a pull request is stacked on the open one whose head branch is its base. A
/// merged pull request can be stacked on another, but nothing is stacked on it, because its
/// work is in its base branch now.
fn join_stacked(groups: &mut Groups, with_issue: &HashSet<Part>, prs: &[Pr], merged: &[&MergedPr]) {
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
        .flat_map(|unit| {
            let key = unit.key();
            unit.numbers().map(move |number| (number, key))
        })
        .collect();
    keys.into_iter()
        .filter_map(|from| {
            let to = *key_of.get(&from)?;
            (to != from).then_some(Move { from, to })
        })
        .collect()
}

/// One part of a unit. GitHub numbers issues and pull requests from one sequence, but
/// keeping them apart costs nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Part {
    Issue(u64),
    Pr(u64),
    Merged(u64),
}

/// Parts joined into groups. Each group has one root, which no part maps from.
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
            closes: closes
                .iter()
                .map(|number| IssueRef {
                    number: *number,
                    title: format!("Issue {number}"),
                })
                .collect(),
        }
    }

    fn unit(issues: &[u64], prs: &[u64], merged: &[u64]) -> Unit {
        Unit {
            issues: issues.to_vec(),
            prs: prs.to_vec(),
            merged: merged.to_vec(),
        }
    }

    fn group(prs: &[Pr], issues: &[Issue], join_stacks: bool) -> Vec<Unit> {
        units(prs, issues, &[], &BTreeMap::new(), join_stacks)
    }

    #[test]
    fn an_issue_with_no_pull_request_is_a_unit_and_so_is_a_pull_request_with_no_issue() {
        let units = group(&[pr(110)], &[issue(88, &[])], false);
        assert_eq!(units, [unit(&[88], &[], &[]), unit(&[], &[110], &[])]);
        assert_eq!(units[1].key(), 110);
    }

    #[test]
    fn an_issue_with_two_pull_requests_is_one_unit() {
        let units = group(&[pr(104), pr(105)], &[issue(95, &[105, 104])], false);
        assert_eq!(units, [unit(&[95], &[104, 105], &[])]);
        assert_eq!(units[0].key(), 95);
    }

    #[test]
    fn a_pull_request_that_closes_two_issues_joins_them_under_the_first() {
        let units = group(&[pr(104)], &[issue(96, &[104]), issue(95, &[104])], false);
        assert_eq!(units, [unit(&[95, 96], &[104], &[])]);
        assert_eq!(units[0].key(), 95);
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
            false,
        );
        assert_eq!(
            units,
            [
                unit(&[86], &[], &[90]),
                unit(&[], &[], &[92]),
                unit(&[95], &[104], &[91]),
            ],
            "by key"
        );
    }

    #[test]
    fn join_stacks_pulls_a_stack_into_its_only_unit() {
        // 107 is on main, 108 and 110 on 107, 109 on 108. Only 108 closes an issue. 113 is
        // in a fork, so 114 is on main even though its base has the name of 113's branch.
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
    fn a_merged_pull_request_joins_the_stack_it_merged_into() {
        let timings = MergedPr {
            base: "branch-107".into(),
            ..merged(98, &[])
        };
        let units = units(
            &[pr(107)],
            &[issue(88, &[107])],
            &[timings],
            &BTreeMap::new(),
            true,
        );
        assert_eq!(units, [unit(&[88], &[107], &[98])]);
    }

    #[test]
    fn data_moves_to_the_issue_a_pull_request_gets() {
        let before = group(&[pr(104), pr(110)], &[issue(95, &[104])], false);
        assert_eq!(before[1].key(), 110);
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
