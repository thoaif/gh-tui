//! What GitHub says about the pull requests and issues of one repository: the open ones,
//! and one read by its number. Nothing here is decided by this program.

use std::collections::HashMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    /// `OWNER/NAME`.
    pub repo: String,
    /// The login the `gh` CLI is signed in as.
    pub viewer: String,
    pub fetched_at: Timestamp,
    /// GitHub API points left in the current hour.
    pub rate_remaining: Option<u32>,
    /// Every open pull request, drafts included, ordered by number.
    pub prs: Vec<Pr>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub base: String,
    pub head: String,
    /// Only live reads can validate the base of a diff.
    #[serde(skip)]
    pub base_oid: String,
    pub head_oid: String,
    pub is_draft: bool,
    /// The head branch is in a fork, so its name says nothing about branches here.
    pub is_fork: bool,
    pub updated_at: Timestamp,
    /// GitHub's own review decision.
    pub decision: Option<Decision>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    /// Logins and team slugs whose review is requested.
    pub requested: Vec<String>,
    /// Oldest first. An author's replies in review threads are reviews too.
    pub reviews: Vec<Review>,
    /// When the head commit was committed.
    pub pushed_at: Option<Timestamp>,
    pub checks: Option<Checks>,
    /// The latest comments on the pull request itself, oldest first.
    pub comments: Vec<Comment>,
    pub threads: Threads,
    /// The issues of this repository its closing references name, open or closed. GitHub
    /// closes the open ones when it merges into the default branch.
    pub closes: Vec<IssueRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
    Pending,
}

impl ReviewState {
    /// A review in one of these states still counts for its reviewer.
    pub fn stands(self) -> bool {
        matches!(
            self,
            Self::Approved | Self::ChangesRequested | Self::Commented
        )
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::ChangesRequested => "changes requested",
            Self::Commented => "commented",
            Self::Dismissed => "dismissed",
            Self::Pending => "pending",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Review {
    pub author: String,
    pub state: ReviewState,
    /// A pending review has no time.
    pub at: Option<Timestamp>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Comment {
    pub author: String,
    pub is_bot: bool,
    pub at: Timestamp,
}

/// Review threads. `resolved` and `answered` count among the `seen` threads, which are
/// all of them unless there are more than the query asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Threads {
    pub total: u32,
    pub seen: u32,
    pub resolved: u32,
    /// Threads in which the pull request's author spoke last.
    pub answered: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checks {
    Success,
    Failure,
    Pending,
}

impl Checks {
    pub fn words(self) -> &'static str {
        match self {
            Self::Success => "passing",
            Self::Failure => "failing",
            Self::Pending => "running",
        }
    }
}

/// The open issues of the repository. They are read by a query of their own, the first
/// time the Issues tab opens, and with every read after that.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Issues {
    pub viewer: String,
    pub fetched_at: Timestamp,
    pub rate_remaining: Option<u32>,
    /// False when the repository has issues turned off.
    pub enabled: bool,
    /// Ordered by number.
    pub issues: Vec<Issue>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// GitHub calls the author an owner, member or collaborator of the repository.
    pub author_on_team: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub milestone: Option<String>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    /// How many people gave it a thumbs up.
    pub thumbs_up: u32,
    /// How many comments it has. `comments` holds the latest of them.
    pub comment_count: u32,
    /// The latest comments, oldest first.
    pub comments: Vec<IssueComment>,
    /// The text of the latest comment, without its Markdown.
    pub latest: Option<String>,
    /// The open pull requests of this repository that will close it when they merge.
    pub fixes: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueComment {
    pub author: String,
    /// GitHub calls the author an owner, member or collaborator of the repository.
    pub on_team: bool,
    pub is_bot: bool,
    pub at: Timestamp,
}

/// The pull requests merged lately, read by a query of their own. The issues they closed
/// are closed by now, so they are not among the open issues.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Merged {
    pub fetched_at: Timestamp,
    pub rate_remaining: Option<u32>,
    /// Ordered by number.
    pub prs: Vec<MergedPr>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MergedPr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub merged_at: Timestamp,
    pub base: String,
    pub head: String,
    /// The head branch is in a fork, so its name says nothing about branches here.
    pub is_fork: bool,
    /// The issues of this repository its closing references name.
    pub closes: Vec<IssueRef>,
}

/// An issue that a pull request or a link names, which may be closed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRef {
    pub number: u64,
    pub title: String,
}

/// One pull request or issue read by its number, open or not, for a preview of it alone.
#[derive(Clone, Debug)]
pub struct Found {
    /// The login the `gh` CLI is signed in as.
    pub viewer: String,
    pub fetched_at: Timestamp,
    pub state: State,
    pub item: FoundItem,
}

#[derive(Clone, Debug)]
pub enum FoundItem {
    Pr(Pr),
    Issue(Issue),
}

/// Whether a pull request or an issue is open, and how it ended when it is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Open,
    /// A pull request that was merged.
    Merged,
    /// A pull request closed without merging, or an issue closed as done.
    Closed,
    /// An issue closed as not planned.
    NotPlanned,
    /// An issue closed as a duplicate of another.
    Duplicate,
}

/// An issue's text and its conversation, read when its preview opens.
#[derive(Clone, Debug)]
pub struct Thread {
    pub body: Text,
    /// Oldest first.
    pub comments: Vec<(IssueComment, Text)>,
}

/// A pull request's description and conversation, read when its preview opens.
#[derive(Clone, Debug)]
pub struct Conversation {
    pub body: Text,
    pub created_at: Timestamp,
    pub additions: u32,
    pub deletions: u32,
    pub changed_files: u32,
    /// The latest of the timeline, oldest first.
    pub timeline: Vec<TimelineItem>,
    /// How many older comments, reviews and commits there are than `timeline` holds.
    pub earlier: u32,
    /// Review threads whose review is not in `timeline`: one in a review older than the
    /// part read, or in the viewer's pending review.
    pub loose_threads: Vec<ReviewThread>,
}

/// One step of a pull request's conversation.
#[derive(Clone, Debug)]
pub enum TimelineItem {
    /// A comment on the pull request itself. GitHub calls it an issue comment too.
    Comment(IssueComment, Text),
    Review(ReviewPost),
    /// Commits that came one after another, oldest first.
    Commits(Vec<Commit>),
}

/// A submitted review, with the threads it started.
#[derive(Clone, Debug)]
pub struct ReviewPost {
    pub by: IssueComment,
    pub state: ReviewState,
    pub text: Text,
    pub threads: Vec<ReviewThread>,
}

/// Comments on one place in the changed code.
#[derive(Clone, Debug)]
pub struct ReviewThread {
    pub path: String,
    /// A line on the old side of the diff.
    pub left: bool,
    /// The line it is on, or was on before the code changed under it.
    pub line: Option<u32>,
    /// How many lines it covers, ending at `line`: the lines a suggestion replaces.
    pub lines: u32,
    pub resolved: bool,
    /// The code it is on has changed since.
    pub outdated: bool,
    /// The diff as the first comment saw it, ending on the line it is on.
    pub hunk: String,
    /// Oldest first.
    pub comments: Vec<(IssueComment, Text)>,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub oid: String,
    pub headline: String,
    /// The author's login, or their name when GitHub links no account to them.
    pub author: String,
    pub at: Timestamp,
}

/// The patches between two commits. GitHub caps the number of files it returns.
#[derive(Clone, Debug)]
pub(crate) struct Diff {
    pub base: String,
    pub head: String,
    pub files: Vec<ChangedFile>,
    pub commits: usize,
    /// The number of files reached the API limit, so there may be more.
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ChangedFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    /// Empty for a binary file or a patch GitHub left out.
    pub hunks: Vec<crate::diff::Hunk>,
    pub url: String,
}

/// The viewer's state belongs to the pull request, shared by every range of commits.
#[derive(Clone, Debug)]
pub(crate) struct DiffInfo {
    pub id: String,
    pub viewer: String,
    pub base: String,
    pub head: String,
    /// Oldest first.
    pub commits: Vec<Commit>,
    pub review: Option<ReviewPoint>,
    pub viewed: HashMap<String, ViewedState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ViewedState {
    Viewed,
    Unviewed,
    /// The file changed after it was marked viewed.
    Dismissed,
}

#[derive(Clone, Debug)]
pub(crate) struct ReviewPoint {
    /// Empty when GitHub no longer has the commit the review read.
    pub oid: String,
    pub author: String,
    pub state: ReviewState,
    pub at: Timestamp,
}

/// Text someone wrote on GitHub: the Markdown, and the HTML GitHub makes of it.
#[derive(Clone, Debug, Default)]
pub struct Text {
    pub markdown: String,
    pub html: String,
}
