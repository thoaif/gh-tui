//! What this program works out from a snapshot: which pull requests are listed, the review
//! status of each, and which one each is stacked on. Every function here is pure.

use std::collections::HashMap;

use jiff::Timestamp;
use serde::Deserialize;

use crate::model::{Decision, Pr, ReviewState, Snapshot};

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
}

/// In the order the tiles and the number keys use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    NotReviewed,
    ReviewRequested,
    ChangesRequested,
    ReviewAddressed,
    Reviewed,
}

impl Status {
    pub const ALL: [Self; 5] = [
        Self::NotReviewed,
        Self::ReviewRequested,
        Self::ChangesRequested,
        Self::ReviewAddressed,
        Self::Reviewed,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NotReviewed => "Not Reviewed",
            Self::ReviewRequested => "Review Requested",
            Self::ChangesRequested => "Changes Requested",
            Self::ReviewAddressed => "Review Addressed",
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
            Self::ReviewAddressed => {
                "The author answered the requested changes. Not re-reviewed yet."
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

impl Row {
    /// True when the status rests on a rule that stands in for a judgment, so someone
    /// should read the review: whether a reply addresses the request, and what a comment
    /// review, which carries no verdict, asks for. An approval is the reviewer's own
    /// verdict.
    pub fn is_approximate(&self) -> bool {
        match self.status {
            Status::ReviewAddressed => true,
            Status::Reviewed => self
                .standing
                .iter()
                .any(|(_, state)| *state == ReviewState::Commented),
            Status::NotReviewed | Status::ReviewRequested | Status::ChangesRequested => false,
        }
    }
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
            Some(asked) if asked.pushed && asked.replied => Status::ReviewAddressed,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Comment, Review, Threads};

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
    fn changes_requested_turns_addressed_only_after_a_push_and_a_reply() {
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
            Status::ReviewAddressed,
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
        assert!(!row.is_approximate(), "the comment no longer stands");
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
}
