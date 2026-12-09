//! What GitHub says about the open pull requests of one repository. Nothing here is
//! decided by this program.

use jiff::Timestamp;

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug)]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub base: String,
    pub head: String,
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Debug)]
pub struct Review {
    pub author: String,
    pub state: ReviewState,
    /// A pending review has no time.
    pub at: Option<Timestamp>,
}

#[derive(Clone, Debug)]
pub struct Comment {
    pub author: String,
    pub is_bot: bool,
    pub at: Timestamp,
}

/// Review threads. `resolved` and `answered` count among the `seen` threads, which are
/// all of them unless there are more than the query asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Threads {
    pub total: u32,
    pub seen: u32,
    pub resolved: u32,
    /// Threads in which the pull request's author spoke last.
    pub answered: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
