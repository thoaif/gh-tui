//! Reads a repository's pull requests and issues, assigns the viewer and opens issues
//! through the `gh` CLI so that this program holds no token.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{ErrorKind, Write as _};
use std::process::{Command, Output, Stdio};

use anyhow::{Context as _, Result, bail};
use jiff::Timestamp;
use serde::Deserialize;

pub(crate) mod diff;
pub(crate) mod search;

use crate::cache::Account;
use crate::model::{
    Checks, Comment, Commit, Conversation, Decision, Found, FoundItem, Issue, IssueComment,
    IssueRef, Issues, Merged, MergedPr, Pr, Review, ReviewPost, ReviewState, ReviewThread,
    Snapshot, State, Text, Thread, Threads, TimelineItem,
};

/// What the list reads of an issue, and what [`ITEM_QUERY`] reads of one.
macro_rules! issue_fields {
    () => {
        "number title url createdAt updatedAt
        author { __typename login } authorAssociation
        milestone { title }
        labels(first: 20) { nodes { name } }
        assignees(first: 10) { nodes { login } }
        reactions(content: THUMBS_UP) { totalCount }
        comments(last: 30) { totalCount nodes {
          author { __typename login } authorAssociation createdAt
        } }
        latest: comments(last: 1) { nodes { bodyText } }
        closedByPullRequestsReferences(first: 5) {
          nodes { number repository { nameWithOwner } }
        }"
    };
}

/// What the list reads of a pull request, and what [`ITEM_QUERY`] reads of one.
macro_rules! pr_fields {
    () => {
        "number title url isDraft isCrossRepository updatedAt
        author { login }
        baseRefName headRefName baseRefOid headRefOid
        closingIssuesReferences(first: 5) {
          nodes { number title repository { nameWithOwner } }
        }
        reviewDecision
        labels(first: 20) { nodes { name } }
        assignees(first: 10) { nodes { login } }
        reviewRequests(first: 10) { nodes { requestedReviewer {
          ... on User { login } ... on Bot { login } ... on Mannequin { login } ... on Team { slug }
        } } }
        reviews(last: 50) { nodes { author { login } state submittedAt } }
        commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state } } } }
        comments(last: 30) { nodes { author { __typename login } createdAt } }
        reviewThreads(first: 50) { totalCount nodes {
          isResolved comments(last: 1) { nodes { author { login } } }
        } }"
    };
}

/// One page of 50 issues costs about 3 of the 5,000 API points an hour. Issues need a
/// query of their own because `gh --paginate` follows one cursor. Closed pull requests
/// are left out of the closing references by default.
const ISSUE_QUERY: &str = concat!(
    "query($owner: String!, $name: String!, $endCursor: String) {
  viewer { login }
  rateLimit { remaining }
  repository(owner: $owner, name: $name) {
    hasIssuesEnabled
    issues(states: OPEN, first: 50, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        ",
    issue_fields!(),
    "
      }
    }
  }
}"
);

/// One pull request or issue by its number, open or not, with the fields the list reads of
/// it, its state and the viewer. About 1 API point. A number that names nothing is an
/// error beside `item: null`.
const ITEM_QUERY: &str = concat!(
    "query($owner: String!, $name: String!, $number: Int!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    item: issueOrPullRequest(number: $number) {
      __typename
      ... on PullRequest {
        state
        ",
    pr_fields!(),
    "
      }
      ... on Issue {
        state stateReason
        ",
    issue_fields!(),
    "
      }
    }
  }
}"
);

/// `pullRequests` cannot filter on the time of the merge, so this is a search. One page of
/// 50 costs about 1 API point, and a few days of merges usually fit in one.
const MERGED_QUERY: &str = "query($q: String!, $endCursor: String) {
  rateLimit { remaining }
  search(query: $q, type: ISSUE, first: 50, after: $endCursor) {
    pageInfo { hasNextPage endCursor }
    nodes {
      __typename
      ... on PullRequest {
        number title url mergedAt isCrossRepository
        author { login }
        baseRefName headRefName
        closingIssuesReferences(first: 5) {
          nodes { number title repository { nameWithOwner } }
        }
      }
    }
  }
}";

/// One issue's text and up to 100 comments, with the HTML GitHub makes of each. About one
/// API point.
const THREAD_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    issue(number: $number) {
      body bodyHTML
      comments(first: 100) { nodes {
        author { __typename login } authorAssociation createdAt body bodyHTML
      } }
    }
  }
}";

/// One pull request's description, the latest 100 comments, reviews and commits of its
/// timeline, and its review threads, with the HTML GitHub makes of each text. About one API
/// point. The first comment of a thread names the review that started it. The timeline's
/// `totalCount` counts every kind of event; `filteredCount` counts the kinds asked for.
const CONVERSATION_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      body bodyHTML createdAt additions deletions changedFiles
      timelineItems(last: 100, itemTypes: [ISSUE_COMMENT, PULL_REQUEST_REVIEW, PULL_REQUEST_COMMIT]) {
        filteredCount
        nodes {
          __typename
          ... on IssueComment { author { __typename login } authorAssociation createdAt body bodyHTML }
          ... on PullRequestReview { id author { __typename login } authorAssociation state submittedAt body bodyHTML }
          ... on PullRequestCommit { commit { oid committedDate messageHeadline author { name user { login } } } }
        }
      }
      reviewThreads(first: 50) { nodes {
        isResolved isOutdated path line originalLine startLine originalStartLine diffSide startDiffSide
        comments(first: 20) { nodes {
          author { __typename login } authorAssociation createdAt body bodyHTML diffHunk
          pullRequestReview { id }
        } }
      } }
    }
  }
}";

/// One page costs about 29 of the 5,000 API points an hour. `gh --paginate` needs the
/// cursor variable to be called `endCursor`.
const QUERY: &str = concat!(
    "query($owner: String!, $name: String!, $endCursor: String) {
  viewer { login }
  rateLimit { remaining }
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 50, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        ",
    pr_fields!(),
    "
      }
    }
  }
}"
);

/// Fetches every open pull request of `repo` (`OWNER/NAME`).
pub fn fetch(repo: &str) -> Result<Snapshot> {
    let (owner, name) = split(repo)?;
    let pages = gh(&[
        "api",
        "graphql",
        "--paginate",
        "--slurp",
        "-f",
        &format!("query={QUERY}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
    ])?;
    parse(repo, &pages, Timestamp::now())
}

/// Fetches every open issue of `repo` (`OWNER/NAME`).
pub fn fetch_issues(repo: &str) -> Result<Issues> {
    let (owner, name) = split(repo)?;
    let pages = gh(&[
        "api",
        "graphql",
        "--paginate",
        "--slurp",
        "-f",
        &format!("query={ISSUE_QUERY}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
    ])?;
    parse_issues(repo, &pages, Timestamp::now())
}

/// Fetches the pull requests of `repo` (`OWNER/NAME`) merged at `since` or later.
pub fn fetch_merged(repo: &str, since: Timestamp) -> Result<Merged> {
    // To the second, since the search takes no fraction of one.
    let since = since.strftime("%Y-%m-%dT%H:%M:%SZ");
    let pages = gh(&[
        "api",
        "graphql",
        "--paginate",
        "--slurp",
        "-f",
        &format!("query={MERGED_QUERY}"),
        "-f",
        &format!("q=repo:{repo} is:pr is:merged merged:>={since}"),
    ])?;
    parse_merged(repo, &pages, Timestamp::now())
}

/// Fetches the issues of `repo` numbered `numbers`, open or closed, with their titles. A
/// number that names a pull request or nothing is left out. About 1 API point.
pub fn fetch_issue_refs(repo: &str, numbers: &[u64]) -> Result<Vec<IssueRef>> {
    if numbers.is_empty() {
        return Ok(Vec::new());
    }
    let (owner, name) = split(repo)?;
    let output = run(&[
        "api",
        "graphql",
        "-f",
        &format!("query={}", issue_refs_query(numbers)),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
    ])?;
    // GitHub answers a number that names nothing with an error beside the data, and gh
    // fails then. The data is still printed.
    match parse_issue_refs(repo, &String::from_utf8_lossy(&output.stdout)) {
        Ok(issues) => Ok(issues),
        Err(_) if !output.status.success() => {
            bail!("{}", String::from_utf8_lossy(&output.stderr).trim())
        }
        Err(e) => Err(e),
    }
}

/// A query with one field per number. `issueOrPullRequest` answers a pull request's
/// number with its type, where `issue` would answer with an error.
fn issue_refs_query(numbers: &[u64]) -> String {
    let numbers: BTreeSet<u64> = numbers.iter().copied().collect();
    let fields: String = numbers
        .iter()
        .map(|n| {
            format!("i{n}: issueOrPullRequest(number: {n}) {{ __typename ... on Issue {{ number title }} }}\n")
        })
        .collect();
    format!(
        "query($owner: String!, $name: String!) {{\nrepository(owner: $owner, name: $name) {{\n{fields}}}\n}}"
    )
}

/// Fetches pull request or issue `number` of `repo`, open or not. `None` when the number
/// names neither.
pub fn fetch_found(repo: &str, number: u64) -> Result<Option<Found>> {
    let (owner, name) = split(repo)?;
    let output = run(&[
        "api",
        "graphql",
        "-f",
        &format!("query={ITEM_QUERY}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        "-F",
        &format!("number={number}"),
    ])?;
    // gh fails when GitHub answers with an error, as it does for a number that names
    // nothing, and prints the answer all the same.
    match parse_found(
        repo,
        &String::from_utf8_lossy(&output.stdout),
        Timestamp::now(),
    ) {
        Ok(found) => Ok(found),
        Err(_) if !output.status.success() => {
            bail!("{}", String::from_utf8_lossy(&output.stderr).trim())
        }
        Err(e) => Err(e),
    }
}

/// Turns what `gh api graphql` printed for [`ITEM_QUERY`] into the item. `None` when GitHub
/// says the number names nothing; any other error is a failure.
pub fn parse_found(repo: &str, answer: &str, fetched_at: Timestamp) -> Result<Option<Found>> {
    let answer: FoundAnswer =
        serde_json::from_str(answer).context("unexpected answer from GitHub")?;
    if let Some(error) = answer.errors.iter().find(|e| e.kind != "NOT_FOUND") {
        bail!("GitHub: {}", error.message);
    }
    let data = answer.data.context("unexpected answer from GitHub")?;
    let repository = data
        .repository
        .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?;
    let Some(item) = repository.item else {
        return Ok(None);
    };
    let (state, item) = match item {
        RawFound::PullRequest(raw) => {
            let state = item_state(&raw.state, None);
            (state, FoundItem::Pr(pr(repo, raw.pr)))
        }
        RawFound::Issue(raw) => {
            let state = item_state(&raw.state, raw.state_reason.as_deref());
            (state, FoundItem::Issue(issue(repo, raw.issue)))
        }
    };
    Ok(Some(Found {
        viewer: data.viewer.login,
        fetched_at,
        state,
        item,
    }))
}

fn item_state(state: &str, reason: Option<&str>) -> State {
    match (state, reason) {
        ("OPEN", _) => State::Open,
        ("MERGED", _) => State::Merged,
        (_, Some("NOT_PLANNED")) => State::NotPlanned,
        (_, Some("DUPLICATE")) => State::Duplicate,
        _ => State::Closed,
    }
}

/// Fetches issue `number` of `repo` with its comments.
pub fn fetch_thread(repo: &str, number: u64) -> Result<Thread> {
    let (owner, name) = split(repo)?;
    let answer = gh(&[
        "api",
        "graphql",
        "-f",
        &format!("query={THREAD_QUERY}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        "-F",
        &format!("number={number}"),
    ])?;
    parse_thread(repo, number, &answer)
}

/// Fetches pull request `number` of `repo` with its conversation.
pub fn fetch_conversation(repo: &str, number: u64) -> Result<Conversation> {
    let (owner, name) = split(repo)?;
    let answer = gh(&[
        "api",
        "graphql",
        "-f",
        &format!("query={CONVERSATION_QUERY}"),
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        "-F",
        &format!("number={number}"),
    ])?;
    parse_conversation(repo, number, &answer)
}

/// A picture in the HTML GitHub made of someone's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureLink {
    /// The links the Markdown may have written for it: the original of a proxied picture,
    /// the link around it, and its own.
    pub written: Vec<String>,
    /// Where to fetch it.
    pub src: String,
}

/// The pictures in `html`, in order. GitHub sends a picture from another site through its
/// image proxy, so fetching that does not tell the site the viewer's address; and it gives
/// a picture attached in a private repository a short-lived signed link, which works
/// without a browser session. Emoji are left out.
pub fn picture_links(html: &str) -> Vec<PictureLink> {
    let mut links = Vec::new();
    // The link of the `<a>` the scan is inside.
    let mut around: Option<String> = None;
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        rest = &rest[end.min(rest.len())..];
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
            .collect::<String>()
            .to_ascii_lowercase();
        match name.as_str() {
            "a" => around = attribute(tag, "href"),
            "/a" => around = None,
            "img" => {
                let Some(src) = attribute(tag, "src") else {
                    continue;
                };
                if attribute(tag, "class").is_some_and(|class| class.contains("emoji")) {
                    continue;
                }
                let written = [attribute(tag, "data-canonical-src"), around.clone()]
                    .into_iter()
                    .flatten()
                    .chain([src.clone()])
                    .collect();
                links.push(PictureLink { written, src });
            }
            _ => {}
        }
    }
    links
}

/// The value of attribute `name` in the inside of a tag, with entities decoded.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().next_back();
        let after = &rest[at + name.len()..];
        rest = after;
        if !before.is_some_and(char::is_whitespace) {
            continue;
        }
        let Some(value) = after.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next()?;
        let (value, close) = if quote == '"' || quote == '\'' {
            (&value[1..], quote)
        } else {
            (value, ' ')
        };
        let end = value.find(close).unwrap_or(value.len());
        return Some(decode_entities(&value[..end]));
    }
    None
}

fn decode_entities(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Adds `login` to the assignees of pull request or issue `number` of `repo`, and returns
/// the assignees GitHub has after that.
pub fn assign(repo: &str, number: u64, login: &str) -> Result<Vec<String>> {
    let (owner, name) = split(repo)?;
    // REST, because GraphQL's mutation takes node IDs, which the snapshot does not keep.
    // To this endpoint a pull request is an issue.
    let issue = gh(&[
        "api",
        "--method",
        "POST",
        &format!("repos/{owner}/{name}/issues/{number}/assignees"),
        "-f",
        &format!("assignees[]={login}"),
    ])?;
    assignees_after(repo, &issue, login)
}

/// The assignees in GitHub's answer to adding `login`. GitHub answers with success even
/// when it leaves someone out, which it does when they may not be assigned.
fn assignees_after(repo: &str, issue: &str, login: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Issue {
        assignees: Vec<Author>,
    }
    let issue: Issue = serde_json::from_str(issue).context("unexpected answer from GitHub")?;
    let assignees: Vec<String> = issue.assignees.into_iter().map(|a| a.login).collect();
    if !assignees.iter().any(|a| a.eq_ignore_ascii_case(login)) {
        bail!("GitHub did not add you: that takes write access to {repo}");
    }
    Ok(assignees)
}

/// Send the draft on stdin to keep its text out of the process list.
pub fn create_issue(repo: &str, title: &str, body: &str) -> Result<Issue> {
    let (owner, name) = split(repo)?;
    let endpoint = format!("repos/{owner}/{name}/issues");
    let input = serde_json::to_vec(&serde_json::json!({ "title": title, "body": body }))?;
    let mut child = Command::new("gh")
        .args(["api", "--method", "POST", &endpoint, "--input", "-"])
        .env_remove("GH_DEBUG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run the GitHub CLI `gh`")?;
    let sent = child.stdin.take().expect("piped input").write_all(&input);
    let output = child.wait_with_output().context("could not read from gh")?;
    if !output.status.success() {
        let error: String = String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(500)
            .collect();
        if error.is_empty() {
            bail!("gh could not open the issue ({})", output.status);
        }
        bail!("{error}");
    }
    sent.context("could not send the issue to gh")?;

    #[derive(Deserialize)]
    struct Created {
        number: u64,
        title: String,
        html_url: String,
        user: Author,
        author_association: String,
        created_at: Timestamp,
        updated_at: Timestamp,
    }
    let created: Created = serde_json::from_slice(&output.stdout)
        .ok()
        .filter(|issue: &Created| issue.number > 0)
        .context("unexpected answer from GitHub. Check the issues before trying again.")?;
    Ok(Issue {
        number: created.number,
        title: created.title,
        url: created.html_url,
        author: created.user.login,
        author_on_team: on_team(&created.author_association),
        created_at: created.created_at,
        updated_at: created.updated_at,
        milestone: None,
        labels: Vec::new(),
        assignees: Vec::new(),
        thumbs_up: 0,
        comment_count: 0,
        comments: Vec::new(),
        latest: None,
        fixes: Vec::new(),
    })
}

/// The variables that give `gh` a token in place of the accounts it is signed in to.
const TOKEN_VARIABLES: [&str; 4] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

/// The account `gh` reads GitHub as, found without the network: the host it reads and the
/// login it is signed in to there. `None` when a token in the environment decides, or when
/// `gh` is signed in to no account on the host.
pub fn account() -> Option<Account> {
    account_with(
        |name| std::env::var(name).ok(),
        |host| {
            let output = run(&["config", "get", "-h", host, "user"]).ok()?;
            output.status.success().then_some(())?;
            String::from_utf8(output.stdout).ok()
        },
    )
}

/// [`account`], with `env` reading a variable and `user` asking `gh` for the login it is
/// signed in to on a host.
fn account_with(
    env: impl Fn(&str) -> Option<String>,
    user: impl FnOnce(&str) -> Option<String>,
) -> Option<Account> {
    let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
    if TOKEN_VARIABLES.into_iter().any(set) {
        return None;
    }
    // The host `gh` reads when the command names none.
    let host = env("GH_HOST")
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "github.com".to_owned());
    let login = user(&host)?;
    let login = login.trim();
    (!login.is_empty()).then(|| Account::new(&host, login))
}

fn split(repo: &str) -> Result<(&str, &str)> {
    repo.split_once('/')
        .with_context(|| format!("`{repo}` is not OWNER/NAME"))
}

/// Runs `gh` with `args` and returns what it printed.
fn gh(args: &[&str]) -> Result<String> {
    let output = run(args)?;
    if !output.status.success() {
        // gh starts its own messages with `gh:`.
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    String::from_utf8(output.stdout).context("gh printed text that is not UTF-8")
}

/// Runs `gh` with `args`, whether it fails or not.
fn run(args: &[&str]) -> Result<Output> {
    match Command::new("gh").args(args).stdin(Stdio::null()).output() {
        Ok(output) => Ok(output),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            bail!("the GitHub CLI `gh` is not installed or not on PATH")
        }
        Err(e) => Err(e).context("could not run `gh`"),
    }
}

/// Turns the pages `gh api graphql --paginate --slurp` printed into a snapshot.
pub fn parse(repo: &str, pages: &str, fetched_at: Timestamp) -> Result<Snapshot> {
    let pages: Vec<Page> = serde_json::from_str(pages).context("unexpected answer from GitHub")?;
    let mut viewer = String::new();
    let mut rate_remaining = None;
    let mut prs = Vec::new();
    for page in pages {
        viewer = page.data.viewer.login;
        rate_remaining = page.data.rate_limit.map(|r| r.remaining);
        let repository = page
            .data
            .repository
            .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?;
        prs.extend(
            repository
                .pull_requests
                .into_iter()
                .map(|raw| pr(repo, raw)),
        );
    }
    prs.sort_by_key(|pr| pr.number);
    Ok(Snapshot {
        repo: repo.to_owned(),
        viewer,
        fetched_at,
        rate_remaining,
        prs,
    })
}

fn pr(repo: &str, raw: RawPr) -> Pr {
    let author = login(raw.author);
    let threads: Vec<RawThread> = raw.review_threads.nodes.into_iter().flatten().collect();
    let answered = threads.iter().filter(|thread| {
        let last = thread.comments.nodes.iter().flatten().next_back();
        last.is_some_and(|c| c.author.as_ref().is_some_and(|a| a.login == author))
    });
    let threads = Threads {
        total: raw.review_threads.total_count,
        seen: threads.len() as u32,
        resolved: threads.iter().filter(|t| t.is_resolved).count() as u32,
        answered: answered.count() as u32,
    };
    let head_commit = raw.commits.into_iter().next().map(|node| node.commit);
    Pr {
        number: raw.number,
        title: raw.title,
        url: raw.url,
        base: raw.base_ref_name,
        head: raw.head_ref_name,
        base_oid: raw.base_ref_oid,
        head_oid: raw.head_ref_oid,
        is_draft: raw.is_draft,
        is_fork: raw.is_cross_repository,
        updated_at: raw.updated_at,
        decision: match raw.review_decision.as_deref() {
            Some("APPROVED") => Some(Decision::Approved),
            Some("CHANGES_REQUESTED") => Some(Decision::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(Decision::ReviewRequired),
            _ => None,
        },
        labels: raw.labels.into_iter().map(|label| label.name).collect(),
        assignees: raw.assignees.into_iter().map(|a| a.login).collect(),
        requested: raw
            .review_requests
            .into_iter()
            .filter_map(|request| request.requested_reviewer)
            .filter_map(|reviewer| reviewer.login.or(reviewer.slug))
            .collect(),
        reviews: raw
            .reviews
            .into_iter()
            .map(|review| Review {
                author: login(review.author),
                state: review_state(&review.state),
                at: review.submitted_at,
            })
            .collect(),
        pushed_at: head_commit.as_ref().map(|commit| commit.committed_date),
        checks: head_commit
            .and_then(|commit| commit.status_check_rollup)
            .map(|rollup| match rollup.state.as_str() {
                "SUCCESS" => Checks::Success,
                "FAILURE" | "ERROR" => Checks::Failure,
                _ => Checks::Pending,
            }),
        comments: raw
            .comments
            .into_iter()
            .map(|comment| Comment {
                is_bot: is_bot(comment.author.as_ref()),
                author: login(comment.author),
                at: comment.created_at,
            })
            .collect(),
        threads,
        closes: closes(repo, raw.closing_issues_references),
        author,
    }
}

/// The issues of `repo` that closing references name. As with `fixes`, an issue in
/// another repository is not one this program lists.
fn closes(repo: &str, references: Nodes<RawClosingIssue>) -> Vec<IssueRef> {
    references
        .into_iter()
        .filter(|issue| issue.repository.name_with_owner.eq_ignore_ascii_case(repo))
        .map(|issue| IssueRef {
            number: issue.number,
            title: issue.title,
        })
        .collect()
}

fn review_state(state: &str) -> ReviewState {
    match state {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
        "COMMENTED" => ReviewState::Commented,
        "DISMISSED" => ReviewState::Dismissed,
        _ => ReviewState::Pending,
    }
}

/// GitHub gives no author for a deleted account and shows it as `ghost`.
fn login(author: Option<Author>) -> String {
    author.map_or_else(|| "ghost".to_owned(), |a| a.login)
}

fn is_bot(author: Option<&Author>) -> bool {
    author.is_some_and(|a| a.typename.as_deref() == Some("Bot"))
}

/// True for the associations of the people who look after the repository. A contributor
/// whose pull request was merged once is not one of them.
fn on_team(association: &str) -> bool {
    matches!(association, "OWNER" | "MEMBER" | "COLLABORATOR")
}

/// Turns the pages `gh api graphql --paginate --slurp` printed for [`ISSUE_QUERY`] into
/// the open issues.
pub fn parse_issues(repo: &str, pages: &str, fetched_at: Timestamp) -> Result<Issues> {
    let pages: Vec<IssuePage> =
        serde_json::from_str(pages).context("unexpected answer from GitHub")?;
    let mut viewer = String::new();
    let mut rate_remaining = None;
    let mut enabled = true;
    let mut issues = Vec::new();
    for page in pages {
        viewer = page.data.viewer.login;
        rate_remaining = page.data.rate_limit.map(|r| r.remaining);
        let repository = page
            .data
            .repository
            .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?;
        enabled = repository.has_issues_enabled;
        issues.extend(repository.issues.into_iter().map(|raw| issue(repo, raw)));
    }
    issues.sort_by_key(|issue| issue.number);
    Ok(Issues {
        viewer,
        fetched_at,
        rate_remaining,
        enabled,
        issues,
    })
}

fn issue(repo: &str, raw: RawIssue) -> Issue {
    let comment_count = raw.comments.total_count;
    Issue {
        number: raw.number,
        title: raw.title,
        url: raw.url,
        author_on_team: on_team(&raw.author_association),
        author: login(raw.author),
        created_at: raw.created_at,
        updated_at: raw.updated_at,
        milestone: raw.milestone.map(|m| m.title),
        labels: raw.labels.into_iter().map(|label| label.name).collect(),
        assignees: raw.assignees.into_iter().map(|a| a.login).collect(),
        thumbs_up: raw.reactions.total_count,
        comment_count,
        comments: raw
            .comments
            .nodes
            .into_iter()
            .flatten()
            .map(|c| IssueComment {
                is_bot: is_bot(c.author.as_ref()),
                on_team: on_team(&c.author_association),
                author: login(c.author),
                at: c.created_at,
            })
            .collect(),
        latest: raw
            .latest
            .into_iter()
            .next()
            .map(|c| c.body_text)
            .filter(|text| !text.trim().is_empty()),
        // A pull request in another repository can close an issue here too, but it is
        // not one this program lists.
        fixes: raw
            .closed_by_pull_requests_references
            .into_iter()
            .filter(|pr| pr.repository.name_with_owner.eq_ignore_ascii_case(repo))
            .map(|pr| pr.number)
            .collect(),
    }
}

/// Turns the pages `gh api graphql --paginate --slurp` printed for [`MERGED_QUERY`] into
/// the merged pull requests.
pub fn parse_merged(repo: &str, pages: &str, fetched_at: Timestamp) -> Result<Merged> {
    let pages: Vec<MergedPage> =
        serde_json::from_str(pages).context("unexpected answer from GitHub")?;
    let mut rate_remaining = None;
    let mut prs = Vec::new();
    for page in pages {
        rate_remaining = page.data.rate_limit.map(|r| r.remaining);
        for node in page.data.search {
            let RawSearchNode::PullRequest(raw) = node else {
                continue;
            };
            prs.push(MergedPr {
                number: raw.number,
                title: raw.title,
                url: raw.url,
                author: login(raw.author),
                merged_at: raw.merged_at,
                base: raw.base_ref_name,
                head: raw.head_ref_name,
                is_fork: raw.is_cross_repository,
                closes: closes(repo, raw.closing_issues_references),
            });
        }
    }
    prs.sort_by_key(|pr| pr.number);
    Ok(Merged {
        fetched_at,
        rate_remaining,
        prs,
    })
}

/// Turns what `gh api graphql` printed for a query from [`issue_refs_query`] into the
/// issues, by number.
pub fn parse_issue_refs(repo: &str, answer: &str) -> Result<Vec<IssueRef>> {
    let answer: IssueRefsAnswer =
        serde_json::from_str(answer).context("unexpected answer from GitHub")?;
    let fields = answer
        .data
        .and_then(|data| data.repository)
        .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?;
    let mut issues: Vec<IssueRef> = fields
        .into_values()
        .flatten()
        .filter_map(|field| match field {
            RawIssueOrPr::Issue(issue) => Some(IssueRef {
                number: issue.number,
                title: issue.title,
            }),
            RawIssueOrPr::Other => None,
        })
        .collect();
    issues.sort_by_key(|issue| issue.number);
    Ok(issues)
}

/// Turns what `gh api graphql` printed for [`THREAD_QUERY`] into the issue's thread.
pub fn parse_thread(repo: &str, number: u64, answer: &str) -> Result<Thread> {
    let answer: ThreadAnswer =
        serde_json::from_str(answer).context("unexpected answer from GitHub")?;
    let issue = answer
        .data
        .repository
        .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?
        .issue
        .with_context(|| format!("{repo} has no issue #{number}"))?;
    Ok(Thread {
        body: Text {
            markdown: issue.body,
            html: issue.body_html,
        },
        comments: issue
            .comments
            .into_iter()
            .map(|c| {
                let comment = IssueComment {
                    is_bot: is_bot(c.author.as_ref()),
                    on_team: on_team(&c.author_association),
                    author: login(c.author),
                    at: c.created_at,
                };
                let text = Text {
                    markdown: c.body,
                    html: c.body_html,
                };
                (comment, text)
            })
            .collect(),
    })
}

/// Turns what `gh api graphql` printed for [`CONVERSATION_QUERY`] into the pull request's
/// conversation. Each thread goes under the review that started it. A review is left out
/// when it is pending, or when it has no text and starts no thread: that is how GitHub
/// records a reply in a thread, which shows in its thread.
pub fn parse_conversation(repo: &str, number: u64, answer: &str) -> Result<Conversation> {
    let answer: ConversationAnswer =
        serde_json::from_str(answer).context("unexpected answer from GitHub")?;
    let pr = answer
        .data
        .repository
        .with_context(|| format!("GitHub has no repository `{repo}` that you can read"))?
        .pull_request
        .with_context(|| format!("{repo} has no pull request #{number}"))?;
    let shown: HashSet<String> = pr
        .timeline_items
        .nodes
        .iter()
        .flatten()
        .filter_map(|item| match item {
            RawTimelineItem::PullRequestReview(review) if review.state != "PENDING" => {
                Some(review.id.clone())
            }
            _ => None,
        })
        .collect();
    // Each thread, with the review that started it when that review is shown.
    let mut threads: Vec<(Option<String>, ReviewThread)> = pr
        .review_threads
        .into_iter()
        .map(|raw| {
            let review = raw
                .comments
                .nodes
                .iter()
                .flatten()
                .next()
                .and_then(|first| first.pull_request_review.as_ref())
                .map(|review| review.id.clone())
                .filter(|id| shown.contains(id));
            (review, review_thread(raw))
        })
        .collect();
    let earlier = (pr.timeline_items.filtered_count as usize)
        .saturating_sub(pr.timeline_items.nodes.len()) as u32;
    let mut timeline: Vec<TimelineItem> = Vec::new();
    for item in pr.timeline_items.nodes.into_iter().flatten() {
        match item {
            RawTimelineItem::IssueComment(c) => {
                let (by, text) = post(
                    c.author,
                    &c.author_association,
                    c.created_at,
                    c.body,
                    c.body_html,
                );
                timeline.push(TimelineItem::Comment(by, text));
            }
            RawTimelineItem::PullRequestReview(review) => {
                let Some(at) = review.submitted_at.filter(|_| review.state != "PENDING") else {
                    continue;
                };
                let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut threads)
                    .into_iter()
                    .partition(|(id, _)| id.as_deref() == Some(review.id.as_str()));
                threads = rest;
                let mine: Vec<ReviewThread> = mine.into_iter().map(|(_, thread)| thread).collect();
                let state = review_state(&review.state);
                if state == ReviewState::Commented
                    && review.body.trim().is_empty()
                    && mine.is_empty()
                {
                    continue;
                }
                let (by, text) = post(
                    review.author,
                    &review.author_association,
                    at,
                    review.body,
                    review.body_html,
                );
                timeline.push(TimelineItem::Review(ReviewPost {
                    by,
                    state,
                    text,
                    threads: mine,
                }));
            }
            RawTimelineItem::PullRequestCommit(node) => {
                let commit = Commit::from(node);
                match timeline.last_mut() {
                    Some(TimelineItem::Commits(run)) => run.push(commit),
                    _ => timeline.push(TimelineItem::Commits(vec![commit])),
                }
            }
            RawTimelineItem::Other => {}
        }
    }
    Ok(Conversation {
        body: Text {
            markdown: pr.body,
            html: pr.body_html,
        },
        created_at: pr.created_at,
        additions: pr.additions,
        deletions: pr.deletions,
        changed_files: pr.changed_files,
        timeline,
        earlier,
        loose_threads: threads.into_iter().map(|(_, thread)| thread).collect(),
    })
}

/// Who wrote a text, on which side and when, and the text.
fn post(
    author: Option<Author>,
    association: &str,
    at: Timestamp,
    markdown: String,
    html: String,
) -> (IssueComment, Text) {
    let by = IssueComment {
        is_bot: is_bot(author.as_ref()),
        on_team: on_team(association),
        author: login(author),
        at,
    };
    (by, Text { markdown, html })
}

fn review_thread(raw: RawReviewThread) -> ReviewThread {
    let comments: Vec<RawThreadPost> = raw.comments.into_iter().collect();
    let line = raw.line.or(raw.original_line);
    let start = raw
        .start_line
        .or(raw.original_start_line)
        .filter(|_| raw.start_diff_side.is_none() || raw.start_diff_side == raw.diff_side);
    ReviewThread {
        path: raw.path,
        left: raw.diff_side.as_deref() == Some("LEFT"),
        line,
        lines: match (start, line) {
            (Some(start), Some(line)) if start > 0 && start <= line => line - start + 1,
            _ => 1,
        },
        resolved: raw.is_resolved,
        outdated: raw.is_outdated,
        hunk: comments
            .first()
            .map(|first| first.diff_hunk.clone())
            .unwrap_or_default(),
        comments: comments
            .into_iter()
            .map(|c| {
                post(
                    c.author,
                    &c.author_association,
                    c.created_at,
                    c.body,
                    c.body_html,
                )
            })
            .collect(),
    }
}

#[derive(Deserialize)]
struct Page {
    data: Data,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Data {
    viewer: Author,
    rate_limit: Option<RateLimit>,
    repository: Option<Repository>,
}

#[derive(Deserialize)]
struct RateLimit {
    remaining: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    pull_requests: Nodes<RawPr>,
}

/// A GraphQL connection. GitHub may put `null` in place of a node it will not show.
#[derive(Deserialize)]
struct Nodes<T> {
    nodes: Vec<Option<T>>,
}

impl<T> IntoIterator for Nodes<T> {
    type Item = T;
    type IntoIter = std::iter::Flatten<std::vec::IntoIter<Option<T>>>;

    fn into_iter(self) -> Self::IntoIter {
        self.nodes.into_iter().flatten()
    }
}

#[derive(Deserialize)]
struct Author {
    #[serde(rename = "__typename")]
    typename: Option<String>,
    login: String,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPr {
    number: u64,
    title: String,
    url: String,
    is_draft: bool,
    is_cross_repository: bool,
    updated_at: Timestamp,
    author: Option<Author>,
    base_ref_name: String,
    head_ref_name: String,
    #[serde(default)]
    base_ref_oid: String,
    head_ref_oid: String,
    closing_issues_references: Nodes<RawClosingIssue>,
    review_decision: Option<String>,
    labels: Nodes<Label>,
    assignees: Nodes<Author>,
    review_requests: Nodes<RawRequest>,
    reviews: Nodes<RawReview>,
    commits: Nodes<RawCommitNode>,
    comments: Nodes<RawComment>,
    review_threads: RawThreads,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRequest {
    requested_reviewer: Option<RawReviewer>,
}

/// A user, bot or mannequin has a login. A team has a slug.
#[derive(Deserialize)]
struct RawReviewer {
    login: Option<String>,
    slug: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReview {
    author: Option<Author>,
    state: String,
    submitted_at: Option<Timestamp>,
}

#[derive(Deserialize)]
struct RawCommitNode {
    commit: RawCommit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawCommit {
    committed_date: Timestamp,
    status_check_rollup: Option<RawRollup>,
}

#[derive(Deserialize)]
struct RawRollup {
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawComment {
    author: Option<Author>,
    created_at: Timestamp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThreads {
    total_count: u32,
    nodes: Vec<Option<RawThread>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThread {
    is_resolved: bool,
    comments: Nodes<RawThreadComment>,
}

#[derive(Deserialize)]
struct RawThreadComment {
    author: Option<Author>,
}

#[derive(Deserialize)]
struct IssuePage {
    data: IssueData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IssueData {
    viewer: Author,
    rate_limit: Option<RateLimit>,
    repository: Option<IssueRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IssueRepository {
    has_issues_enabled: bool,
    issues: Nodes<RawIssue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIssue {
    number: u64,
    title: String,
    url: String,
    created_at: Timestamp,
    updated_at: Timestamp,
    author: Option<Author>,
    author_association: String,
    milestone: Option<RawMilestone>,
    labels: Nodes<Label>,
    assignees: Nodes<Author>,
    reactions: Count,
    comments: RawIssueComments,
    latest: Nodes<RawLatest>,
    closed_by_pull_requests_references: Nodes<RawClosingPr>,
}

#[derive(Deserialize)]
struct RawMilestone {
    title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Count {
    total_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIssueComments {
    total_count: u32,
    nodes: Vec<Option<RawIssueComment>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawIssueComment {
    author: Option<Author>,
    author_association: String,
    created_at: Timestamp,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLatest {
    body_text: String,
}

#[derive(Deserialize)]
struct RawClosingPr {
    number: u64,
    repository: RawRepositoryName,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRepositoryName {
    name_with_owner: String,
}

#[derive(Deserialize)]
struct MergedPage {
    data: MergedData,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergedData {
    rate_limit: Option<RateLimit>,
    search: Nodes<RawSearchNode>,
}

/// A search for issues gives issues and pull requests. The query asks for pull requests
/// only.
#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum RawSearchNode {
    PullRequest(RawMergedPr),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMergedPr {
    number: u64,
    title: String,
    url: String,
    merged_at: Timestamp,
    is_cross_repository: bool,
    author: Option<Author>,
    base_ref_name: String,
    head_ref_name: String,
    closing_issues_references: Nodes<RawClosingIssue>,
}

#[derive(Deserialize)]
struct RawClosingIssue {
    number: u64,
    title: String,
    repository: RawRepositoryName,
}

#[derive(Deserialize)]
struct IssueRefsAnswer {
    data: Option<IssueRefsData>,
}

#[derive(Deserialize)]
struct IssueRefsData {
    /// One field per number: `null` for a number that names nothing.
    repository: Option<BTreeMap<String, Option<RawIssueOrPr>>>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum RawIssueOrPr {
    Issue(RawIssueRef),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct RawIssueRef {
    number: u64,
    title: String,
}

#[derive(Deserialize)]
struct FoundAnswer {
    data: Option<FoundData>,
    #[serde(default)]
    errors: Vec<GraphqlError>,
}

#[derive(Deserialize)]
struct GraphqlError {
    /// GitHub's kind of error, such as `NOT_FOUND`.
    #[serde(rename = "type", default)]
    kind: String,
    message: String,
}

#[derive(Deserialize)]
struct FoundData {
    viewer: Author,
    repository: Option<FoundRepository>,
}

#[derive(Deserialize)]
struct FoundRepository {
    item: Option<RawFound>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum RawFound {
    PullRequest(RawFoundPr),
    Issue(RawFoundIssue),
}

#[derive(Deserialize)]
struct RawFoundPr {
    state: String,
    #[serde(flatten)]
    pr: RawPr,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFoundIssue {
    state: String,
    state_reason: Option<String>,
    #[serde(flatten)]
    issue: RawIssue,
}

#[derive(Deserialize)]
struct ThreadAnswer {
    data: ThreadData,
}

#[derive(Deserialize)]
struct ThreadData {
    repository: Option<ThreadRepository>,
}

#[derive(Deserialize)]
struct ThreadRepository {
    issue: Option<RawThreadIssue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThreadIssue {
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    comments: Nodes<RawPost>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawPost {
    author: Option<Author>,
    author_association: String,
    created_at: Timestamp,
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
}

#[derive(Deserialize)]
struct ConversationAnswer {
    data: ConversationData,
}

#[derive(Deserialize)]
struct ConversationData {
    repository: Option<ConversationRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConversationRepository {
    pull_request: Option<RawConversation>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawConversation {
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    created_at: Timestamp,
    additions: u32,
    deletions: u32,
    changed_files: u32,
    timeline_items: RawTimeline,
    review_threads: Nodes<RawReviewThread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTimeline {
    filtered_count: u32,
    nodes: Vec<Option<RawTimelineItem>>,
}

#[derive(Deserialize)]
#[serde(tag = "__typename")]
enum RawTimelineItem {
    IssueComment(RawPost),
    PullRequestReview(RawReviewPost),
    PullRequestCommit(RawPrCommit),
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReviewPost {
    id: String,
    author: Option<Author>,
    author_association: String,
    state: String,
    submitted_at: Option<Timestamp>,
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
}

#[derive(Deserialize)]
struct RawPrCommit {
    commit: RawTimelineCommit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTimelineCommit {
    oid: String,
    committed_date: Timestamp,
    message_headline: String,
    author: Option<RawGitActor>,
}

impl From<RawPrCommit> for Commit {
    fn from(node: RawPrCommit) -> Self {
        let commit = node.commit;
        Self {
            oid: commit.oid,
            headline: commit.message_headline,
            author: commit
                .author
                .and_then(|a| a.user.map(|u| u.login).or(a.name))
                .unwrap_or_else(|| "ghost".to_owned()),
            at: commit.committed_date,
        }
    }
}

/// The author of a commit as git records it, and the account GitHub links to it.
#[derive(Deserialize)]
struct RawGitActor {
    name: Option<String>,
    user: Option<RawUser>,
}

#[derive(Deserialize)]
struct RawUser {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawReviewThread {
    is_resolved: bool,
    is_outdated: bool,
    path: String,
    line: Option<u32>,
    original_line: Option<u32>,
    diff_side: Option<String>,
    start_diff_side: Option<String>,
    start_line: Option<u32>,
    original_start_line: Option<u32>,
    comments: Nodes<RawThreadPost>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawThreadPost {
    author: Option<Author>,
    author_association: String,
    created_at: Timestamp,
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    diff_hunk: String,
    pull_request_review: Option<RawReviewId>,
}

#[derive(Deserialize)]
struct RawReviewId {
    id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`account_with`] in an environment with `vars`, where `gh` is signed in as ann on
    /// github.com and as anna on ghe.example.com.
    fn account_in(vars: &[(&str, &str)]) -> Option<Account> {
        let env = |name: &str| {
            vars.iter()
                .find(|(var, _)| *var == name)
                .map(|(_, value)| (*value).to_owned())
        };
        account_with(env, |host| match host {
            "github.com" => Some("ann\n".to_owned()),
            "ghe.example.com" => Some("anna\n".to_owned()),
            _ => None,
        })
    }

    #[test]
    fn the_account_is_the_login_gh_is_signed_in_to_on_its_host() {
        assert_eq!(account_in(&[]), Some(Account::new("github.com", "ann")));
        let ghe = [("GH_HOST", "ghe.example.com")];
        assert_eq!(
            account_in(&ghe),
            Some(Account::new("ghe.example.com", "anna"))
        );
        assert_eq!(account_in(&[("GH_HOST", "")]), account_in(&[]));
        assert_eq!(account_in(&[("GH_HOST", "other.example.com")]), None);
        assert_eq!(account_in(&[("GH_TOKEN", "")]), account_in(&[]));
    }

    #[test]
    fn a_token_in_the_environment_leaves_the_account_unknown() {
        for var in TOKEN_VARIABLES {
            assert_eq!(account_in(&[(var, "ghp_x")]), None, "{var}");
        }
        let blank = account_with(|_| None, |_| Some("  \n".to_owned()));
        assert_eq!(blank, None, "signed in to no account");
    }

    #[test]
    fn an_answer_with_the_login_gives_every_assignee() {
        let issue = r#"{"number": 7, "assignees": [{"login": "bob"}, {"login": "Ann"}]}"#;
        let assignees = assignees_after("acme/rocket", issue, "ann").unwrap();
        assert_eq!(assignees, ["bob", "Ann"], "a login is not case-sensitive");
    }

    #[test]
    fn picture_links_map_what_the_markdown_wrote_to_what_to_fetch() {
        // As GitHub renders a proxied picture, an attachment in a private repository, and
        // an emoji.
        let html = r#"<p><a target="_blank" rel="nofollow" href="https://camo.githubusercontent.com/ab/12"><img src="https://camo.githubusercontent.com/ab/12" data-canonical-src="https://example.com/a.png?x=1&amp;y=2" alt="plot" style="max-width: 100%;"></a></p>
<p><a target="_blank" href="https://github.com/user-attachments/assets/0f1e"><img width="600" alt="image" src="https://private-user-images.githubusercontent.com/1/2.png?jwt=e.y.J" style="max-width: 100%;"></a>
<g-emoji class="g-emoji" alias="+1"><img class="emoji" src="https://github.githubassets.com/images/icons/emoji/unicode/1f44d.png"></g-emoji></p>"#;
        let links = picture_links(html);
        assert_eq!(links.len(), 2, "{links:?}");
        assert_eq!(
            links[0].written[0], "https://example.com/a.png?x=1&y=2",
            "entities are decoded"
        );
        assert_eq!(links[0].src, "https://camo.githubusercontent.com/ab/12");
        assert!(
            links[1]
                .written
                .contains(&"https://github.com/user-attachments/assets/0f1e".to_owned())
        );
        assert_eq!(
            links[1].src,
            "https://private-user-images.githubusercontent.com/1/2.png?jwt=e.y.J"
        );
    }

    #[test]
    fn a_thread_reads_the_body_and_each_comment_with_its_side() {
        let answer = r#"{"data": {"repository": {"issue": {
            "body": "Body", "bodyHTML": "<p>Body</p>",
            "comments": {"nodes": [
                {"author": {"__typename": "User", "login": "cy"}, "authorAssociation": "MEMBER",
                 "createdAt": "2026-11-27T07:00:00Z", "body": "On it.", "bodyHTML": "<p>On it.</p>"},
                {"author": null, "authorAssociation": "NONE",
                 "createdAt": "2026-11-28T07:00:00Z", "body": "Gone.", "bodyHTML": "<p>Gone.</p>"}
            ]}}}}}"#;
        let thread = parse_thread("acme/rocket", 88, answer).unwrap();
        assert_eq!(thread.body.markdown, "Body");
        let (first, text) = &thread.comments[0];
        assert!(first.on_team && !first.is_bot);
        assert_eq!(text.markdown, "On it.");
        assert_eq!(thread.comments[1].0.author, "ghost");
        let missing = r#"{"data": {"repository": {"issue": null}}}"#;
        assert_eq!(
            parse_thread("acme/rocket", 7, missing)
                .unwrap_err()
                .to_string(),
            "acme/rocket has no issue #7"
        );
    }

    #[test]
    fn a_conversation_puts_threads_under_their_review_and_runs_commits_together() {
        let answer = include_str!("../tests/fixtures/pull-104.json");
        let talk = parse_conversation("acme/rocket", 104, answer).unwrap();
        assert_eq!(
            (talk.additions, talk.deletions, talk.changed_files),
            (118, 12, 3)
        );
        assert_eq!(talk.earlier, 0);
        let kinds: Vec<&str> = talk
            .timeline
            .iter()
            .map(|item| match item {
                TimelineItem::Comment(..) => "comment",
                TimelineItem::Review(_) => "review",
                TimelineItem::Commits(_) => "commits",
            })
            .collect();
        assert_eq!(
            kinds,
            ["commits", "review", "commits", "comment"],
            "ann's empty review only holds her replies, which are in their threads"
        );
        let TimelineItem::Commits(run) = &talk.timeline[0] else {
            unreachable!()
        };
        assert_eq!(run.len(), 2);
        assert_eq!(run[1].author, "ann");
        let TimelineItem::Review(review) = &talk.timeline[1] else {
            unreachable!()
        };
        assert_eq!(review.state, ReviewState::ChangesRequested);
        assert_eq!(review.threads.len(), 3, "bob started all three");
        let outdated = &review.threads[2];
        assert!(outdated.outdated && !outdated.resolved);
        assert_eq!(outdated.line, Some(99), "the line it was on");
        assert_eq!(outdated.comments.len(), 2);
        assert!(outdated.hunk.ends_with("let frame = self.decode(raw);"));
        let TimelineItem::Comment(bot, _) = &talk.timeline[3] else {
            unreachable!()
        };
        assert!(bot.is_bot && !bot.on_team);
        assert!(talk.loose_threads.is_empty());
    }

    #[test]
    fn a_thread_of_a_pending_or_unread_review_is_loose() {
        let thread = |review: &str| {
            format!(
                r#"{{"isResolved": false, "isOutdated": false, "path": "a.rs", "line": 9,
                "originalLine": 9, "startLine": 7, "originalStartLine": 7,
                "diffSide": "LEFT", "startDiffSide": "LEFT",
                "comments": {{"nodes": [{{"author": {{"__typename": "User", "login": "bob"}},
                "authorAssociation": "MEMBER", "createdAt": "2026-12-01T09:00:00Z",
                "body": "Hm.", "bodyHTML": "<p>Hm.</p>", "diffHunk": "@@ -1 +1 @@",
                "pullRequestReview": {{"id": "{review}"}}}}]}}}}"#
            )
        };
        let answer = format!(
            r#"{{"data": {{"repository": {{"pullRequest": {{
            "body": "", "bodyHTML": "", "createdAt": "2026-11-30T09:00:00Z",
            "additions": 1, "deletions": 0, "changedFiles": 1,
            "timelineItems": {{"filteredCount": 140, "nodes": [
                {{"__typename": "PullRequestReview", "id": "P", "author": {{"login": "ann"}},
                 "authorAssociation": "OWNER", "state": "PENDING", "submittedAt": null,
                 "body": "", "bodyHTML": ""}},
                {{"__typename": "HeadRefForcePushedEvent"}}
            ]}},
            "reviewThreads": {{"nodes": [{}, {}]}}}}}}}}}}"#,
            thread("P"),
            thread("OLD")
        );
        let talk = parse_conversation("acme/rocket", 7, &answer).unwrap();
        assert!(talk.timeline.is_empty(), "a pending review is not shown");
        assert_eq!(talk.earlier, 138);
        assert_eq!(talk.loose_threads.len(), 2);
        assert_eq!(talk.loose_threads[0].lines, 3, "lines 7 to 9");
        assert!(talk.loose_threads[0].left, "a thread on the old file");
        let missing = r#"{"data": {"repository": {"pullRequest": null}}}"#;
        assert_eq!(
            parse_conversation("acme/rocket", 7, missing)
                .unwrap_err()
                .to_string(),
            "acme/rocket has no pull request #7"
        );
    }

    #[test]
    fn merged_pull_requests_keep_the_issues_they_close_here() {
        let pages = include_str!("../tests/fixtures/merged.json");
        let now = "2026-12-08T09:00:00Z".parse().unwrap();
        let merged = parse_merged("acme/rocket", pages, now).unwrap();
        assert_eq!(merged.rate_remaining, Some(4937), "from the last page");
        let numbers: Vec<u64> = merged.prs.iter().map(|pr| pr.number).collect();
        assert_eq!(numbers, [94, 96, 98], "both pages, by number, and no issue");
        let fork = &merged.prs[0];
        assert_eq!((fork.author.as_str(), fork.is_fork), ("ghost", true));
        let retry = &merged.prs[1];
        assert_eq!(retry.merged_at, "2026-12-07T15:00:00Z".parse().unwrap());
        assert_eq!(
            retry.closes,
            [IssueRef {
                number: 89,
                title: "Uplink handshake times out".into()
            }],
            "an issue in another repository is left out"
        );
        let timings = &merged.prs[2];
        assert_eq!(
            (timings.base.as_str(), timings.head.as_str()),
            ("fusion/stage-1", "fusion/timings-1")
        );
        assert!(timings.closes.is_empty());
    }

    #[test]
    fn a_read_by_number_keeps_the_issues_and_drops_the_rest() {
        let query = issue_refs_query(&[120, 95, 95]);
        assert_eq!(query.matches("issueOrPullRequest").count(), 2, "{query}");
        assert!(
            query.contains("i95: issueOrPullRequest(number: 95)"),
            "{query}"
        );
        // As GitHub answers: #95 is a closed issue, #104 a pull request, and #120 names
        // nothing, which comes with an error beside the data.
        let answer = r#"{"data": {"repository": {
            "i95": {"__typename": "Issue", "number": 95, "title": "Telemetry uploads fail"},
            "i104": {"__typename": "PullRequest"},
            "i120": null}},
            "errors": [{"type": "NOT_FOUND", "path": ["repository", "i120"],
                "message": "Could not resolve to an issue or pull request with the number of 120."}]}"#;
        let issues = parse_issue_refs("acme/rocket", answer).unwrap();
        assert_eq!(
            issues,
            [IssueRef {
                number: 95,
                title: "Telemetry uploads fail".into()
            }]
        );
        let missing = r#"{"data": {"repository": null}, "errors": [{"type": "NOT_FOUND"}]}"#;
        assert_eq!(
            parse_issue_refs("acme/rocket", missing)
                .unwrap_err()
                .to_string(),
            "GitHub has no repository `acme/rocket` that you can read"
        );
    }

    #[test]
    fn an_answer_without_the_login_is_a_failure() {
        let issue = r#"{"number": 7, "assignees": [{"login": "bob"}]}"#;
        let error = assignees_after("acme/rocket", issue, "ann").unwrap_err();
        assert_eq!(
            error.to_string(),
            "GitHub did not add you: that takes write access to acme/rocket"
        );
    }
}
