//! What this program works out from what GitHub says: which pull requests are listed, the
//! review status of each, and which one each is stacked on; and whose move each open issue
//! waits for. Every function here is pure.

use std::collections::{BTreeMap, HashMap};

use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use crate::model::{Decision, Issue, IssueComment, Issues, Pr, ReviewState, Snapshot};
use crate::stored::FieldConfig;

/// The per-repository settings of the rules.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepoRules {
    /// Pull requests into these branches are left out.
    pub skip_bases: Vec<String>,
    pub include_drafts: bool,
    /// Reviews by these logins do not count, for example a bot that comments on every
    /// pull request.
    pub ignore_reviewers: Vec<String>,
    /// Fields of your own in this repository, keyed by field key. Each takes the place of
    /// the config's field of the same key.
    #[serde(deserialize_with = "crate::stored::tables")]
    pub field: BTreeMap<String, FieldConfig>,
}

/// In the order the tiles and the number keys use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    NotReviewed,
    ReviewRequested,
    ChangesRequested,
    AuthorResponded,
    Reviewed,
}

impl Status {
    pub const ALL: [Self; 5] = [
        Self::NotReviewed,
        Self::ReviewRequested,
        Self::ChangesRequested,
        Self::AuthorResponded,
        Self::Reviewed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NotReviewed => "Not Reviewed",
            Self::ReviewRequested => "Review Requested",
            Self::ChangesRequested => "Changes Requested",
            Self::AuthorResponded => "Author Responded",
            Self::Reviewed => "Reviewed",
        }
    }

    /// The name the records file keeps it by: `changes_requested`.
    pub fn id(self) -> &'static str {
        match self {
            Self::NotReviewed => "not_reviewed",
            Self::ReviewRequested => "review_requested",
            Self::ChangesRequested => "changes_requested",
            Self::AuthorResponded => "author_responded",
            Self::Reviewed => "reviewed",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.id() == id)
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::NotReviewed => "Not reviewed",
            Self::ReviewRequested => "Requested",
            Self::ChangesRequested => "Changes",
            Self::AuthorResponded => "Responded",
            Self::Reviewed => "Reviewed",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::NotReviewed => "Nobody has reviewed it and no review is requested.",
            Self::ReviewRequested => "A review is requested and still open.",
            Self::ChangesRequested => {
                "A reviewer asked for changes. No answer from the author yet."
            }
            Self::AuthorResponded => {
                "The author pushed and replied since the last request for changes. Nothing has \
                 said yet whether that deals with it."
            }
            Self::Reviewed => "Reviewed, with no changes requested and no review open.",
        }
    }
}

/// The last request for changes and what the author has done since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangesAsked {
    pub by: String,
    pub at: Timestamp,
    /// The head commit is newer than the request.
    pub pushed: bool,
    /// The author has commented, or answered in a review thread, since the request.
    pub replied: bool,
}

impl ChangesAsked {
    /// The author has both pushed and replied since the request.
    pub fn responded(&self) -> bool {
        self.pushed && self.replied
    }
}

/// One listed pull request with everything worked out about it.
#[derive(Clone, Debug)]
pub struct Row {
    pub pr: Pr,
    pub status: Status,
    /// Each reviewer's latest review that still stands, leaving out the author's own.
    pub standing: Vec<(String, ReviewState)>,
    pub changes_asked: Option<ChangesAsked>,
    /// The open pull request whose branch this one is based on.
    pub depends_on: Option<u64>,
}

/// The listed pull requests of `snapshot`, ordered by number.
pub fn rows(snapshot: &Snapshot, rules: &RepoRules) -> Vec<Row> {
    // Which open pull request each branch of this repository belongs to. A fork's branch
    // is left out, because it can share a name with a branch here.
    let owner: HashMap<&str, u64> = snapshot
        .prs
        .iter()
        .filter(|pr| !pr.is_fork)
        .map(|pr| (pr.head.as_str(), pr.number))
        .collect();
    snapshot
        .prs
        .iter()
        .filter(|pr| rules.include_drafts || !pr.is_draft)
        .filter(|pr| !rules.skip_bases.contains(&pr.base))
        .map(|pr| row(pr, rules, owner.get(pr.base.as_str()).copied()))
        .collect()
}

fn row(pr: &Pr, rules: &RepoRules, depends_on: Option<u64>) -> Row {
    let mut standing: Vec<(&str, ReviewState)> = Vec::new();
    let mut reviews: Vec<_> = pr.reviews.iter().collect();
    reviews.sort_by_key(|review| review.at);
    for review in reviews {
        let who = review.author.as_str();
        if who == pr.author || !review.state.stands() || ignored(rules, who) {
            continue;
        }
        let latest = (who, review.state);
        match standing.iter_mut().find(|(login, _)| *login == who) {
            Some(entry) => *entry = latest,
            None => standing.push(latest),
        }
    }
    let changes_asked = changes_asked(pr);

    let status = if pr.decision == Some(Decision::ChangesRequested) {
        match &changes_asked {
            Some(asked) if asked.responded() => Status::AuthorResponded,
            _ => Status::ChangesRequested,
        }
    } else if !pr.requested.is_empty() {
        Status::ReviewRequested
    } else if !standing.is_empty() {
        Status::Reviewed
    } else {
        Status::NotReviewed
    };

    Row {
        pr: pr.clone(),
        status,
        standing: standing
            .into_iter()
            .map(|(who, state)| (who.to_owned(), state))
            .collect(),
        changes_asked,
        depends_on,
    }
}

fn ignored(rules: &RepoRules, login: &str) -> bool {
    rules
        .ignore_reviewers
        .iter()
        .any(|ignored| ignored.eq_ignore_ascii_case(login))
}

fn changes_asked(pr: &Pr) -> Option<ChangesAsked> {
    let (by, at) = pr
        .reviews
        .iter()
        .filter(|review| {
            review.state == ReviewState::ChangesRequested && review.author != pr.author
        })
        .filter_map(|review| Some((&review.author, review.at?)))
        .max_by_key(|(_, at)| *at)?;
    // A reply is a comment on the pull request, or the author's answer in a review thread,
    // which GitHub records as a review by the author.
    let commented = pr
        .comments
        .iter()
        .any(|comment| comment.author == pr.author && comment.at > at);
    let answered = pr
        .reviews
        .iter()
        .any(|review| review.author == pr.author && review.at.is_some_and(|t| t > at));
    Some(ChangesAsked {
        by: by.clone(),
        at,
        pushed: pr.pushed_at.is_some_and(|pushed| pushed > at),
        replied: commented || answered,
    })
}

/// One pull request in a stack, with the ones based on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub number: u64,
    pub children: Vec<Node>,
}

impl Node {
    /// The number of pull requests on the longest path down from this one, counting it.
    pub fn depth(&self) -> usize {
        1 + self.children.iter().map(Node::depth).max().unwrap_or(0)
    }
}

/// The pull requests based on one branch that no listed pull request owns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stack {
    pub base: String,
    /// The pull requests based on `base` that others are stacked on.
    pub trees: Vec<Node>,
    /// The pull requests based on `base` with nothing stacked on them.
    pub singles: Vec<u64>,
}

/// Groups `rows` by the branch each chain starts from. A pull request whose parent is not
/// in `rows`, such as a draft, starts a chain of its own on its base branch.
pub fn stacks(rows: &[Row]) -> Vec<Stack> {
    let listed = |number: &u64| rows.iter().any(|row| row.pr.number == *number);
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut roots: Vec<&Row> = Vec::new();
    for row in rows {
        match row.depends_on.filter(listed) {
            Some(parent) => children.entry(parent).or_default().push(row.pr.number),
            None => roots.push(row),
        }
    }
    let mut stacks: Vec<Stack> = Vec::new();
    for root in roots {
        let index = match stacks.iter().position(|stack| stack.base == root.pr.base) {
            Some(index) => index,
            None => {
                stacks.push(Stack {
                    base: root.pr.base.clone(),
                    trees: Vec::new(),
                    singles: Vec::new(),
                });
                stacks.len() - 1
            }
        };
        let node = node(root.pr.number, &children);
        if node.children.is_empty() {
            stacks[index].singles.push(node.number);
        } else {
            stacks[index].trees.push(node);
        }
    }
    // The branch with the most pull requests comes first, which is usually the default one.
    stacks.sort_by_key(|stack| std::cmp::Reverse(stack.singles.len() + stack.trees.len()));
    stacks
}

fn node(number: u64, children: &HashMap<u64, Vec<u64>>) -> Node {
    Node {
        number,
        children: children
            .get(&number)
            .into_iter()
            .flatten()
            .map(|child| node(*child, children))
            .collect(),
    }
}

/// Whose move an open issue waits for. Each borrows the color and number key of the pull
/// request status that means the same move. In the order the tiles and the number keys use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum IssueStatus {
    New,
    Assigned,
    Answered,
    NeedsReply,
    FixOpen,
}

impl IssueStatus {
    pub const ALL: [Self; 5] = [
        Self::New,
        Self::Assigned,
        Self::Answered,
        Self::NeedsReply,
        Self::FixOpen,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Assigned => "Assigned",
            Self::Answered => "Answered",
            Self::NeedsReply => "Needs Reply",
            Self::FixOpen => "Fix Open",
        }
    }

    /// The name the records file keeps it by: `needs_reply`.
    pub fn id(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Assigned => "assigned",
            Self::Answered => "answered",
            Self::NeedsReply => "needs_reply",
            Self::FixOpen => "fix_open",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.id() == id)
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::New => "New",
            Self::Assigned => "Assigned",
            Self::Answered => "Answered",
            Self::NeedsReply => "Reply",
            Self::FixOpen => "Fix open",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::New => "Nobody on the team has commented, and nobody is assigned.",
            Self::Assigned => "Someone is assigned, and no pull request will close it yet.",
            Self::Answered => {
                "Someone on the team commented last, so the next move is the other side's."
            }
            Self::NeedsReply => "Someone outside the team commented after the team did.",
            Self::FixOpen => "An open pull request will close it when it merges.",
        }
    }
}

/// One open issue with its status worked out.
#[derive(Clone, Debug)]
pub struct IssueRow {
    pub issue: Issue,
    pub status: IssueStatus,
    /// No comment or change for the number of days the config calls quiet.
    pub quiet: bool,
}

impl IssueRow {
    /// The comments by people, not bots, oldest first. Bots count for neither side.
    pub fn people(&self) -> impl DoubleEndedIterator<Item = &IssueComment> {
        self.issue.comments.iter().filter(|c| !c.is_bot)
    }

    /// The latest comment by someone on the team.
    pub fn last_from_team(&self) -> Option<&IssueComment> {
        self.people().rfind(|c| c.on_team)
    }

    /// Whether the latest comment by a person came from the team, or `None` when no person
    /// has commented.
    pub fn last_word_on_team(&self) -> Option<bool> {
        self.people().next_back().map(|c| c.on_team)
    }

    /// How many words the latest comment has, when a person wrote it and it has text. A
    /// bot's comment has no count, because bots count for neither side.
    pub fn latest_words(&self) -> Option<usize> {
        if self.issue.comments.last().is_none_or(|c| c.is_bot) {
            return None;
        }
        let text = self.issue.latest.as_deref()?;
        Some(text.split_whitespace().count())
    }
}

/// The open issues, ordered by number. An issue with no change for `quiet_days` days at
/// `now` is quiet.
pub fn issue_rows(issues: &Issues, now: Timestamp, quiet_days: u32) -> Vec<IssueRow> {
    issues
        .issues
        .iter()
        .map(|issue| issue_row(issue, now, quiet_days))
        .collect()
}

/// One issue with its status worked out, as [`issue_rows`] gives it.
pub fn issue_row(issue: &Issue, now: Timestamp, quiet_days: u32) -> IssueRow {
    let quiet_for = SignedDuration::from_hours(24 * i64::from(quiet_days));
    IssueRow {
        status: issue_status(issue),
        quiet: quiet_days > 0 && now.duration_since(issue.updated_at) >= quiet_for,
        issue: issue.clone(),
    }
}

/// The first rule that matches gives the status: Fix Open, Needs Reply, Assigned,
/// Answered, New. Labels do not count as acting, because issue forms add them by
/// themselves.
fn issue_status(issue: &Issue) -> IssueStatus {
    if !issue.fixes.is_empty() {
        return IssueStatus::FixOpen;
    }
    let people: Vec<&IssueComment> = issue.comments.iter().filter(|c| !c.is_bot).collect();
    let last_team = people.iter().rposition(|c| c.on_team);
    if let Some(at) = last_team
        && people[at + 1..].iter().any(|c| !c.on_team)
    {
        return IssueStatus::NeedsReply;
    }
    if !issue.assignees.is_empty() {
        IssueStatus::Assigned
    } else if last_team.is_some() {
        IssueStatus::Answered
    } else {
        IssueStatus::New
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::{Context, Item, Kind, Registry, Value};
    use crate::model::{Comment, Review, Threads};
    use crate::records::Records;

    /// The status rules of issue #7, in order, each a test of field values alone, as the
    /// rules in config will be. Gives the status that the first rule that matches names.
    fn status_by_fields(item: Item) -> &'static str {
        let registry = Registry::new([]);
        let records = Records::default();
        let cx = Context {
            viewer: "me",
            now: at(31),
            records: &records,
            marks: Vec::new(),
        };
        let value = |key: &str| {
            let field = registry
                .get(key)
                .unwrap_or_else(|| panic!("no field {key}"));
            field.value(item, &cx)
        };
        let has = |key: &str| value(key).is_some();
        let is = |key: &str, id: &str| value(key) == Some(Value::Select(id.to_owned()));
        let yes = |key: &str| value(key) == Some(Value::YesNo(true));
        let rules: [(Kind, &dyn Fn() -> bool, &str); 10] = [
            (
                Kind::Pr,
                &|| is("decision", "changes_requested") && yes("responded"),
                "author_responded",
            ),
            (
                Kind::Pr,
                &|| is("decision", "changes_requested"),
                "changes_requested",
            ),
            (Kind::Pr, &|| has("requested"), "review_requested"),
            (Kind::Pr, &|| has("reviewed_by"), "reviewed"),
            (Kind::Pr, &|| true, "not_reviewed"),
            (Kind::Issue, &|| has("fixes"), "fix_open"),
            (
                Kind::Issue,
                &|| is("last_word", "outside") && yes("team_commented"),
                "needs_reply",
            ),
            (Kind::Issue, &|| has("assignees"), "assigned"),
            (Kind::Issue, &|| yes("team_commented"), "answered"),
            (Kind::Issue, &|| true, "new"),
        ];
        let (_, _, then) = rules
            .into_iter()
            .find(|(kind, when, _)| *kind == item.kind() && when())
            .expect("the last rule of each kind matches anything");
        then
    }

    // These stand in for the functions of the same name in the tests below, so that every
    // pull request and issue the tests build also gets its status from the fields.

    fn row(pr: &Pr, rules: &RepoRules, depends_on: Option<u64>) -> Row {
        let row = super::row(pr, rules, depends_on);
        assert_eq!(status_by_fields(Item::Pr(&row)), row.status.id(), "{pr:?}");
        row
    }

    fn rows(snapshot: &Snapshot, rules: &RepoRules) -> Vec<Row> {
        let rows = super::rows(snapshot, rules);
        for row in &rows {
            assert_eq!(status_by_fields(Item::Pr(row)), row.status.id(), "{row:?}");
        }
        rows
    }

    fn issue_status(issue: &Issue) -> IssueStatus {
        let row = issue_row(issue, at(31), 0);
        assert_eq!(
            status_by_fields(Item::Issue(&row)),
            row.status.id(),
            "{issue:?}"
        );
        row.status
    }

    #[test]
    fn the_rules_of_issue_7_over_fields_give_each_fixture_its_status() {
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let pulls = include_str!("../tests/fixtures/rocket.json");
        let snapshot = crate::github::parse("acme/rocket", pulls, now).unwrap();
        let every = RepoRules {
            include_drafts: true,
            ..RepoRules::default()
        };
        let mut statuses: Vec<Status> = rows(&snapshot, &every).iter().map(|r| r.status).collect();
        statuses.sort();
        statuses.dedup();
        assert_eq!(statuses, Status::ALL, "a pull request for every status");

        let issues = include_str!("../tests/fixtures/issues.json");
        let issues = crate::github::parse_issues("acme/rocket", issues, now).unwrap();
        let mut statuses = Vec::new();
        for row in issue_rows(&issues, now, 30) {
            assert_eq!(
                status_by_fields(Item::Issue(&row)),
                row.status.id(),
                "{row:?}"
            );
            statuses.push(row.status);
        }
        statuses.sort();
        statuses.dedup();
        assert_eq!(statuses, IssueStatus::ALL, "an issue for every status");
    }

    fn at(day: i8) -> Timestamp {
        format!("2026-12-{day:02}T12:00:00Z").parse().unwrap()
    }

    fn pr(number: u64) -> Pr {
        Pr {
            number,
            title: format!("Pull request {number}"),
            url: format!("https://example.test/pull/{number}"),
            author: "author".into(),
            base: "main".into(),
            head: format!("branch-{number}"),
            head_oid: format!("{number:040x}"),
            is_draft: false,
            is_fork: false,
            updated_at: at(1),
            decision: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            requested: Vec::new(),
            reviews: Vec::new(),
            pushed_at: Some(at(1)),
            checks: None,
            comments: Vec::new(),
            threads: Threads::default(),
            closes: Vec::new(),
        }
    }

    fn review(author: &str, state: ReviewState, day: i8) -> Review {
        Review {
            author: author.into(),
            state,
            at: Some(at(day)),
        }
    }

    fn status(pr: &Pr) -> Status {
        row(pr, &RepoRules::default(), None).status
    }

    #[test]
    fn a_pull_request_nobody_touched_is_not_reviewed() {
        assert_eq!(status(&pr(1)), Status::NotReviewed);
    }

    #[test]
    fn the_authors_own_review_does_not_count() {
        let mut pr = pr(1);
        pr.reviews = vec![review("author", ReviewState::Commented, 2)];
        assert_eq!(status(&pr), Status::NotReviewed);
    }

    #[test]
    fn an_open_request_outranks_a_comment_review() {
        let mut pr = pr(1);
        pr.reviews = vec![review("ann", ReviewState::Commented, 2)];
        assert_eq!(status(&pr), Status::Reviewed);
        pr.requested = vec!["bob".into()];
        assert_eq!(status(&pr), Status::ReviewRequested);
    }

    #[test]
    fn the_author_has_responded_only_after_a_push_and_a_reply() {
        let mut pr = pr(1);
        pr.decision = Some(Decision::ChangesRequested);
        pr.reviews = vec![review("ann", ReviewState::ChangesRequested, 3)];
        assert_eq!(status(&pr), Status::ChangesRequested);

        pr.pushed_at = Some(at(4));
        assert_eq!(
            status(&pr),
            Status::ChangesRequested,
            "a push with no reply"
        );

        pr.comments = vec![Comment {
            author: "author".into(),
            is_bot: false,
            at: at(2),
        }];
        assert_eq!(
            status(&pr),
            Status::ChangesRequested,
            "the comment is older"
        );

        pr.reviews.push(review("author", ReviewState::Commented, 4));
        assert_eq!(
            status(&pr),
            Status::AuthorResponded,
            "a thread answer is a reply"
        );

        pr.reviews
            .push(review("ann", ReviewState::ChangesRequested, 5));
        assert_eq!(status(&pr), Status::ChangesRequested, "asked again since");
    }

    #[test]
    fn a_later_review_replaces_the_same_reviewers_earlier_one() {
        let mut pr = pr(1);
        pr.reviews = vec![
            review("ann", ReviewState::Approved, 3),
            review("ann", ReviewState::Commented, 2),
        ];
        let row = row(&pr, &RepoRules::default(), None);
        assert_eq!(row.standing, [("ann".to_owned(), ReviewState::Approved)]);
    }

    #[test]
    fn an_ignored_reviewer_does_not_make_it_reviewed() {
        let mut pr = pr(1);
        pr.reviews = vec![review("Review-Bot", ReviewState::Commented, 2)];
        let rules = RepoRules {
            ignore_reviewers: vec!["review-bot".into()],
            ..RepoRules::default()
        };
        assert_eq!(row(&pr, &rules, None).status, Status::NotReviewed);
    }

    fn snapshot(prs: Vec<Pr>) -> Snapshot {
        Snapshot {
            repo: "owner/name".into(),
            viewer: "me".into(),
            fetched_at: at(8),
            rate_remaining: None,
            prs,
        }
    }

    #[test]
    fn drafts_and_skipped_bases_are_left_out() {
        let mut draft = pr(1);
        draft.is_draft = true;
        let mut skipped = pr(2);
        skipped.base = "release".into();
        let snapshot = snapshot(vec![draft, skipped, pr(3)]);
        let rules = RepoRules {
            skip_bases: vec!["release".into()],
            ..RepoRules::default()
        };
        let numbers = |rules: &RepoRules| -> Vec<u64> {
            rows(&snapshot, rules)
                .iter()
                .map(|row| row.pr.number)
                .collect()
        };
        assert_eq!(numbers(&rules), [3]);
        let rules = RepoRules {
            include_drafts: true,
            ..RepoRules::default()
        };
        assert_eq!(numbers(&rules), [1, 2, 3]);
    }

    #[test]
    fn stacks_follow_base_branches_but_not_into_forks() {
        let mut second = pr(2);
        second.base = "branch-1".into();
        let mut third = pr(3);
        third.base = "branch-2".into();
        let mut side = pr(4);
        side.base = "branch-1".into();
        // A fork's branch has the name pull request 6 is based on.
        let mut fork = pr(5);
        fork.is_fork = true;
        fork.head = "feature".into();
        let mut on_feature = pr(6);
        on_feature.base = "feature".into();
        let rows = rows(
            &snapshot(vec![pr(1), second, third, side, fork, on_feature, pr(7)]),
            &RepoRules::default(),
        );
        assert_eq!(rows[1].depends_on, Some(1));
        assert_eq!(rows[5].depends_on, None);

        let stacks = stacks(&rows);
        assert_eq!(stacks.len(), 2);
        assert_eq!(stacks[0].base, "main");
        assert_eq!(stacks[0].singles, [5, 7]);
        assert_eq!(stacks[0].trees.len(), 1);
        let tree = &stacks[0].trees[0];
        assert_eq!((tree.number, tree.depth()), (1, 3));
        assert_eq!(
            tree.children.iter().map(|n| n.number).collect::<Vec<_>>(),
            [2, 4]
        );
        assert_eq!(
            (stacks[1].base.as_str(), &stacks[1].singles[..]),
            ("feature", &[6][..])
        );
    }

    fn issue(number: u64) -> Issue {
        Issue {
            number,
            title: format!("Issue {number}"),
            url: format!("https://example.test/issues/{number}"),
            author: "reporter".into(),
            author_on_team: false,
            created_at: at(1),
            updated_at: at(1),
            milestone: None,
            labels: Vec::new(),
            assignees: Vec::new(),
            thumbs_up: 0,
            comment_count: 0,
            comments: Vec::new(),
            latest: None,
            fixes: Vec::new(),
        }
    }

    fn said(author: &str, on_team: bool, day: i8) -> IssueComment {
        IssueComment {
            author: author.into(),
            on_team,
            is_bot: false,
            at: at(day),
        }
    }

    #[test]
    fn an_issue_waits_on_whoever_did_not_speak_last() {
        let mut issue = issue(1);
        assert_eq!(issue_status(&issue), IssueStatus::New);
        issue.comments = vec![said("visitor", false, 2)];
        assert_eq!(
            issue_status(&issue),
            IssueStatus::New,
            "nobody on the team yet"
        );
        issue.comments.push(said("ann", true, 3));
        assert_eq!(issue_status(&issue), IssueStatus::Answered);
        issue.comments.push(said("reporter", false, 4));
        assert_eq!(issue_status(&issue), IssueStatus::NeedsReply);
        issue.assignees = vec!["ann".into()];
        assert_eq!(
            issue_status(&issue),
            IssueStatus::NeedsReply,
            "a reply shows on an assigned issue"
        );
        issue.comments.push(said("ann", true, 5));
        assert_eq!(issue_status(&issue), IssueStatus::Assigned);
        issue.fixes = vec![108];
        assert_eq!(issue_status(&issue), IssueStatus::FixOpen);
    }

    #[test]
    fn bots_count_for_neither_side() {
        let mut issue = issue(1);
        issue.comments = vec![said("ann", true, 2), said("ci", false, 3)];
        issue.comments[1].is_bot = true;
        assert_eq!(issue_status(&issue), IssueStatus::Answered);
        issue.comments[1].on_team = true;
        issue.comments.push(said("dependabot", false, 4));
        issue.comments[2].is_bot = true;
        assert_eq!(issue_status(&issue), IssueStatus::Answered);
    }

    #[test]
    fn an_issue_is_quiet_after_the_days_the_config_gives() {
        let mut quiet = issue(1);
        quiet.updated_at = at(1);
        let mut busy = issue(2);
        busy.updated_at = at(20);
        let issues = Issues {
            fetched_at: at(31),
            rate_remaining: None,
            enabled: true,
            issues: vec![quiet, busy],
        };
        let flags = |days| -> Vec<bool> {
            issue_rows(&issues, at(31), days)
                .iter()
                .map(|row| row.quiet)
                .collect()
        };
        assert_eq!(flags(30), [true, false]);
        assert_eq!(flags(10), [true, true]);
        assert_eq!(flags(0), [false, false], "0 turns it off");
    }

    #[test]
    fn a_pull_request_on_a_draft_starts_its_own_chain() {
        let mut draft = pr(1);
        draft.is_draft = true;
        let mut child = pr(2);
        child.base = "branch-1".into();
        let rows = rows(&snapshot(vec![draft, child]), &RepoRules::default());
        assert_eq!(rows[0].depends_on, Some(1), "the fact is kept");
        let stacks = stacks(&rows);
        assert_eq!(
            (stacks[0].base.as_str(), &stacks[0].singles[..]),
            ("branch-1", &[2][..])
        );
    }

    #[test]
    fn every_status_comes_back_from_its_id() {
        for status in Status::ALL {
            assert_eq!(Status::from_id(status.id()), Some(status));
        }
        for status in IssueStatus::ALL {
            assert_eq!(IssueStatus::from_id(status.id()), Some(status));
        }
        assert_eq!(
            Status::from_id("Changes Requested"),
            None,
            "a name is not an id"
        );
    }
}
