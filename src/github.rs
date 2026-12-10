//! Reads the open pull requests of a repository with one GraphQL query and its open
//! issues with another, reads one issue's conversation for its preview, and assigns the
//! viewer to a pull request or an issue, through the `gh` CLI so that this program holds
//! no token.

use std::io::ErrorKind;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};
use jiff::Timestamp;
use serde::Deserialize;

use crate::model::{
    Checks, Comment, Decision, Issue, IssueComment, Issues, Pr, Review, ReviewState, Snapshot,
    Text, Thread, Threads,
};

/// One page of 50 issues costs about 3 of the 5,000 API points an hour. Issues need a
/// query of their own because `gh --paginate` follows one cursor. Closed pull requests
/// are left out of the closing references by default.
const ISSUE_QUERY: &str = "query($owner: String!, $name: String!, $endCursor: String) {
  rateLimit { remaining }
  repository(owner: $owner, name: $name) {
    hasIssuesEnabled
    issues(states: OPEN, first: 50, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title url createdAt updatedAt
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

/// One page costs about 29 of the 5,000 API points an hour. `gh --paginate` needs the
/// cursor variable to be called `endCursor`.
const QUERY: &str = "query($owner: String!, $name: String!, $endCursor: String) {
  viewer { login }
  rateLimit { remaining }
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 50, after: $endCursor, orderBy: {field: CREATED_AT, direction: ASC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title url isDraft isCrossRepository updatedAt
        author { login }
        baseRefName headRefName headRefOid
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
        } }
      }
    }
  }
}";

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

fn split(repo: &str) -> Result<(&str, &str)> {
    repo.split_once('/')
        .with_context(|| format!("`{repo}` is not OWNER/NAME"))
}

/// Runs `gh` with `args` and returns what it printed.
fn gh(args: &[&str]) -> Result<String> {
    let output = Command::new("gh").args(args).stdin(Stdio::null()).output();
    let output = match output {
        Ok(output) => output,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            bail!("the GitHub CLI `gh` is not installed or not on PATH")
        }
        Err(e) => return Err(e).context("could not run `gh`"),
    };
    if !output.status.success() {
        // gh starts its own messages with `gh:`.
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    String::from_utf8(output.stdout).context("gh printed text that is not UTF-8")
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
        prs.extend(repository.pull_requests.into_iter().map(pr));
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

fn pr(raw: RawPr) -> Pr {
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
                state: match review.state.as_str() {
                    "APPROVED" => ReviewState::Approved,
                    "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
                    "COMMENTED" => ReviewState::Commented,
                    "DISMISSED" => ReviewState::Dismissed,
                    _ => ReviewState::Pending,
                },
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
        author,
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
    let mut rate_remaining = None;
    let mut enabled = true;
    let mut issues = Vec::new();
    for page in pages {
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
    head_ref_oid: String,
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn an_answer_without_the_login_is_a_failure() {
        let issue = r#"{"number": 7, "assignees": [{"login": "bob"}]}"#;
        let error = assignees_after("acme/rocket", issue, "ann").unwrap_err();
        assert_eq!(
            error.to_string(),
            "GitHub did not add you: that takes write access to acme/rocket"
        );
    }
}
