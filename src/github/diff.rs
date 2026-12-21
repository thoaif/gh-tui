//! The pull request's Files tab. GraphQL gives us the viewer's marks and reviews,
//! and REST gives us the patches of the pull request, a comparison or one commit.

use anyhow::{Context as _, Result, bail, ensure};
use serde::Deserialize;

use super::{Author, RawPrCommit, RawReview, gh, login, review_state, split};
use crate::model::{ChangedFile, Commit, Diff, DiffInfo, ReviewPoint, ReviewState, ViewedState};

// gh --paginate follows only one connection. Each of these has its own cursor,
// and a connection drops out of the query once we have its last page.
const QUERY: &str = "query(
  $owner: String!, $name: String!, $number: Int!,
  $files: String, $commits: String, $reviews: String,
  $skipFiles: Boolean!, $skipCommits: Boolean!, $skipReviews: Boolean!
) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      id author { login } baseRefOid headRefOid
      files(first: 100, after: $files) @skip(if: $skipFiles) {
        pageInfo { hasNextPage endCursor }
        nodes { path changeType viewerViewedState }
      }
      commits(first: 100, after: $commits) @skip(if: $skipCommits) {
        pageInfo { hasNextPage endCursor }
        nodes { commit { oid committedDate messageHeadline author { name user { login } } } }
      }
      reviews(first: 100, after: $reviews) @skip(if: $skipReviews) {
        pageInfo { hasNextPage endCursor }
        nodes { author { login } state submittedAt commit { oid } }
      }
    }
  }
}";

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    viewer: Author,
    repository: Repository,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repository {
    pull_request: Option<Pull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    id: String,
    author: Option<Author>,
    base_ref_oid: String,
    head_ref_oid: String,
    files: Option<Connection<Mark>>,
    commits: Option<Connection<RawPrCommit>>,
    reviews: Option<Connection<Submitted>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    nodes: Vec<Option<T>>,
    page_info: Option<PageInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mark {
    path: String,
    viewer_viewed_state: ViewedState,
}

#[derive(Deserialize)]
struct Submitted {
    #[serde(flatten)]
    review: RawReview,
    commit: Option<Oid>,
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
}

pub fn info(repo: &str, number: u64) -> Result<DiffInfo> {
    info_with(repo, number, gh)
}

fn info_with(
    repo: &str,
    number: u64,
    mut read: impl FnMut(&[&str]) -> Result<String>,
) -> Result<DiffInfo> {
    let (owner, name) = split(repo)?;
    let query = format!("query={QUERY}");
    let owner = format!("owner={owner}");
    let name = format!("name={name}");
    let n = format!("number={number}");
    let args = vec![
        "api", "graphql", "-f", &query, "-f", &owner, "-f", &name, "-F", &n,
    ];
    let mut earlier = None;
    let mut cursors = [None, None, None];
    loop {
        let mut next = Vec::new();
        let first = earlier.is_none();
        for ((field, skip), cursor) in [
            ("files", "skipFiles"),
            ("commits", "skipCommits"),
            ("reviews", "skipReviews"),
        ]
        .into_iter()
        .zip(&cursors)
        {
            next.push(("-F", format!("{skip}={}", !first && cursor.is_none())));
            if let Some(after) = cursor {
                next.push(("-f", format!("{field}={after}")));
            }
        }
        let mut request = args.clone();
        for (flag, arg) in &next {
            request.extend([*flag, arg.as_str()]);
        }
        let answer: Answer = serde_json::from_str(&read(&request)?)
            .context("unexpected Files answer from GitHub")?;
        let viewer = answer.data.viewer.login;
        let pr = answer
            .data
            .repository
            .pull_request
            .with_context(|| format!("{repo} has no pull request #{number}"))?;
        let mut info = earlier.unwrap_or_else(|| DiffInfo {
            id: pr.id.clone(),
            viewer: viewer.clone(),
            base: pr.base_ref_oid.clone(),
            head: pr.head_ref_oid.clone(),
            commits: Vec::new(),
            review: None,
            viewed: Default::default(),
        });
        ensure!(
            info.viewer == viewer
                && info.id == pr.id
                && info.base == pr.base_ref_oid
                && info.head == pr.head_ref_oid,
            "The pull request or account changed while reading files. Read GitHub again."
        );
        let mine = login(pr.author).eq_ignore_ascii_case(&viewer);
        let files = take_page(pr.files, &mut cursors[0], first)?;
        let commits = take_page(pr.commits, &mut cursors[1], first)?;
        let reviews = take_page(pr.reviews, &mut cursors[2], first)?;
        info.viewed
            .extend(files.map(|m| (m.path, m.viewer_viewed_state)));
        info.commits.extend(commits.map(Commit::from));
        for submitted in reviews {
            let review = submitted.review;
            let Some(at) = review.submitted_at else {
                continue;
            };
            let state = review_state(&review.state);
            let author = login(review.author);
            if state == ReviewState::Pending
                || author.eq_ignore_ascii_case(&viewer) == mine
                || info.review.as_ref().is_some_and(|last| last.at > at)
            {
                continue;
            }
            info.review = Some(ReviewPoint {
                oid: submitted.commit.map(|c| c.oid).unwrap_or_default(),
                author,
                state,
                at,
            });
        }
        if cursors.iter().all(Option::is_none) {
            return Ok(info);
        }
        earlier = Some(info);
    }
}

fn take_page<T>(
    page: Option<Connection<T>>,
    cursor: &mut Option<String>,
    first: bool,
) -> Result<impl Iterator<Item = T> + use<T>> {
    if !first && cursor.is_none() {
        return Ok(Vec::new().into_iter().flatten());
    }
    let page = page.context("GitHub omitted a requested connection")?;
    *cursor = match page.page_info {
        Some(info) if info.has_next_page => {
            ensure!(
                info.end_cursor.is_some() && info.end_cursor != *cursor,
                "Invalid page cursor from GitHub"
            );
            info.end_cursor
        }
        _ => None,
    };
    Ok(page.nodes.into_iter().flatten())
}

#[derive(Deserialize)]
struct File {
    filename: String,
    previous_filename: Option<String>,
    status: String,
    additions: u32,
    deletions: u32,
    patch: Option<String>,
    blob_url: Option<String>,
}

impl File {
    fn changed(self, fallback: &str) -> ChangedFile {
        ChangedFile {
            path: self.filename,
            old_path: self.previous_filename,
            status: self.status,
            additions: self.additions,
            deletions: self.deletions,
            hunks: self
                .patch
                .as_deref()
                .map(crate::diff::parse)
                .unwrap_or_default(),
            url: self
                .blob_url
                .filter(|url| url.starts_with("https://"))
                .unwrap_or_else(|| fallback.to_owned()),
        }
    }
}

fn link(repo: &str, path: &str) -> String {
    let host = std::env::var("GH_HOST")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "github.com".into());
    format!("https://{host}/{repo}/{path}")
}

/// REST lists the files by pull number, and the viewed mutation takes only a
/// path. Check which revision and account those refer to before accepting either.
pub(crate) fn check_revision(repo: &str, number: u64, info: &DiffInfo) -> Result<()> {
    let (owner, name) = split(repo)?;
    let query = "query=query Revision($owner: String!, $name: String!, $number: Int!) {
      viewer { login }
      repository(owner: $owner, name: $name) {
        pullRequest(number: $number) { id baseRefOid headRefOid }
      }
    }";
    let answer: Answer = serde_json::from_str(&gh(&[
        "api",
        "graphql",
        "-f",
        query,
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        "-F",
        &format!("number={number}"),
    ])?)?;
    let pr = answer
        .data
        .repository
        .pull_request
        .context("Pull request unavailable")?;
    ensure!(
        info.id == pr.id
            && info.head == pr.head_ref_oid
            && info.base == pr.base_ref_oid
            && info.viewer == answer.data.viewer.login,
        "Pull request or account changed. Reload files."
    );
    Ok(())
}

pub fn all(repo: &str, number: u64, info: &DiffInfo) -> Result<Diff> {
    let pages = gh(&[
        "api",
        &format!("repos/{repo}/pulls/{number}/files?per_page=100"),
        "--paginate",
    ])?;
    check_revision(repo, number, info)?;
    let files = pull_files(&pages, &link(repo, &format!("pull/{number}/files")))?;
    Ok(Diff {
        base: info.base.clone(),
        head: info.head.clone(),
        commits: info.commits.len(),
        truncated: files.len() >= 3000,
        files,
    })
}

fn pull_files(pages: &str, fallback: &str) -> Result<Vec<ChangedFile>> {
    ensure!(
        !pages.trim().is_empty(),
        "Missing files response from GitHub"
    );
    let mut files = Vec::new();
    for page in serde_json::Deserializer::from_str(pages).into_iter::<Vec<File>>() {
        let page = page.context("unexpected list of files from GitHub")?;
        files.extend(page.into_iter().map(|file| file.changed(fallback)));
    }
    Ok(files)
}

pub fn since(repo: &str, base: &str, head: &str) -> Result<Diff> {
    let answer = gh(&["api", &format!("repos/{repo}/compare/{base}...{head}")])?;
    comparison(&answer, repo, base, head)
}

fn comparison(answer: &str, repo: &str, base: &str, head: &str) -> Result<Diff> {
    #[derive(Deserialize)]
    struct Compared {
        status: String,
        total_commits: usize,
        files: Vec<File>,
    }
    let compared: Compared =
        serde_json::from_str(answer).context("unexpected comparison from GitHub")?;
    // The comparison starts at the merge base. A force push can move that base
    // behind the reviewed commit, mixing in changes the reviewer has already seen.
    match compared.status.as_str() {
        "ahead" | "identical" => {}
        "diverged" => bail!("The history diverged after a force push"),
        "behind" => bail!("The head is behind the reviewed commit"),
        _ => bail!("Unknown comparison status from GitHub"),
    }
    let fallback = link(repo, &format!("compare/{base}...{head}"));
    Ok(Diff {
        base: base.to_owned(),
        head: head.to_owned(),
        commits: compared.total_commits,
        truncated: compared.files.len() >= 300,
        files: compared
            .files
            .into_iter()
            .map(|file| file.changed(&fallback))
            .collect(),
    })
}

pub fn commit(repo: &str, oid: &str) -> Result<Diff> {
    let pages = gh(&[
        "api",
        &format!("repos/{repo}/commits/{oid}?per_page=100"),
        "--paginate",
    ])?;
    single(&pages, repo, oid)
}

fn single(pages: &str, repo: &str, oid: &str) -> Result<Diff> {
    #[derive(Deserialize)]
    struct Parent {
        sha: String,
    }

    #[derive(Deserialize)]
    struct Page {
        sha: String,
        parents: Vec<Parent>,
        files: Vec<File>,
    }

    let fallback = link(repo, &format!("commit/{oid}"));
    let mut files = Vec::new();
    let mut base = None;
    for page in serde_json::Deserializer::from_str(pages).into_iter::<Page>() {
        let page = page.context("unexpected commit from GitHub")?;
        ensure!(page.sha == oid, "GitHub returned a different commit");
        base = Some(
            page.parents
                .into_iter()
                .next()
                .map(|p| p.sha)
                .unwrap_or_default(),
        );
        files.extend(page.files.into_iter().map(|file| file.changed(&fallback)));
    }
    Ok(Diff {
        base: base.context("Missing commit from GitHub")?,
        head: oid.to_owned(),
        commits: 1,
        truncated: files.len() >= 3000,
        files,
    })
}

pub fn set_viewed(id: &str, path: &str, viewed: bool) -> Result<()> {
    let action = if viewed {
        "markFileAsViewed"
    } else {
        "unmarkFileAsViewed"
    };
    let query = format!(
        "mutation($id: ID!, $path: String!) {{
      {action}(input: {{ pullRequestId: $id, path: $path }}) {{ clientMutationId }}
    }}"
    );
    // A path beginning with @ would tell gh -F to read a local file.
    let answer = gh(&[
        "api",
        "graphql",
        "-f",
        &format!("query={query}"),
        "-f",
        &format!("id={id}"),
        "-f",
        &format!("path={path}"),
    ])?;
    marked(&answer, action)
}

fn marked(answer: &str, action: &str) -> Result<()> {
    let answer: serde_json::Value =
        serde_json::from_str(answer).context("unexpected viewed mark response from GitHub")?;
    if let Some(message) = answer["errors"][0]["message"].as_str() {
        bail!("{message}");
    }
    ensure!(
        answer["data"][action].is_object(),
        "GitHub did not confirm the viewed mark"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(viewer: &str) -> serde_json::Value {
        json!({"data":{"viewer":{"login":viewer}, "repository":{"pullRequest":{
            "id":"PR_1", "author":{"login":"ann"}, "baseRefOid":"a", "headRefOid":"b",
            "files":{"nodes":[{"path":"cache.rs","viewerViewedState":"DISMISSED"}]},
            "commits":{"nodes":[{"commit":{"oid":"b","messageHeadline":"Bound the cache","committedDate":"2026-01-03T00:00:00Z"}}]},
            "reviews":{"nodes":[
                {"author":{"login":"me"},"state":"CHANGES_REQUESTED","submittedAt":"2026-01-01T00:00:00Z","commit":{"oid":"before"}},
                {"author":{"login":"bob"},"state":"APPROVED","submittedAt":"2026-01-03T00:00:00Z","commit":{"oid":"b"}},
                {"author":{"login":"ann"},"state":"COMMENTED","submittedAt":"2026-01-04T00:00:00Z","commit":{"oid":"b"}},
                {"author":{"login":"me"},"state":"PENDING","submittedAt":null,"commit":{"oid":"b"}}
            ]}
        }}}})
    }

    #[test]
    fn the_review_is_mine_or_the_latest_by_someone_else_on_my_own_pull_request() {
        let read = |viewer| info_with("acme/rocket", 1, |_| Ok(page(viewer).to_string())).unwrap();
        assert_eq!(read("me").review.unwrap().oid, "before");
        let own = read("ann");
        assert_eq!(own.review.unwrap().author, "bob");
        assert_eq!(own.commits[0].headline, "Bound the cache");
        assert_eq!(own.viewed["cache.rs"], ViewedState::Dismissed);
        assert!(read("other").review.is_none());
    }

    #[test]
    fn only_unfinished_connections_advance_and_a_new_head_interrupts_the_read() {
        let read = |head| {
            let mut first = page("me");
            first["data"]["repository"]["pullRequest"]["files"]["pageInfo"] =
                json!({"hasNextPage":true,"endCursor":"after"});
            let second = json!({"data":{"viewer":{"login":"me"},"repository":{"pullRequest":{
                "id":"PR_1", "author":{"login":"ann"}, "baseRefOid":"a", "headRefOid":head,
                "files":{"nodes":[{"path":"lib.rs","viewerViewedState":"VIEWED"}]}
            }}}});
            let mut pages = [first, second].into_iter();
            info_with("acme/rocket", 1, |args| {
                if pages.len() == 1 {
                    assert!(
                        args.contains(&"files=after")
                            && args.contains(&"skipCommits=true")
                            && args.contains(&"skipReviews=true")
                    );
                }
                Ok(pages.next().unwrap().to_string())
            })
        };
        let info = read("b").unwrap();
        assert_eq!(info.viewed.len(), 2);
        assert_eq!(info.commits.len(), 1);
        assert_eq!(info.viewed["lib.rs"], ViewedState::Viewed);
        assert!(read("new").is_err());
    }

    #[test]
    fn paged_files_keep_renames_and_files_without_a_patch() {
        let pages = r#"[{"filename":"new.rs","previous_filename":"old.rs","status":"renamed","additions":1,
            "deletions":1,"patch":"@@ -1 +1 @@\n-a\n+b","blob_url":"https://github.com/acme/rocket/blob/b/new.rs"}]
            [{"filename":"image.png","status":"added","additions":0,"deletions":0}]"#;
        let files = pull_files(pages, "https://github.com/acme/rocket/pull/1/files").unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].old_path.as_deref(), Some("old.rs"));
        assert_eq!(files[0].hunks.len(), 1);
        assert_eq!(files[0].url, "https://github.com/acme/rocket/blob/b/new.rs");
        assert!(files[1].hunks.is_empty());
    }

    #[test]
    fn only_a_review_under_the_head_can_be_compared() {
        let read = |status| {
            comparison(
                &json!({"status":status,"total_commits":2,"files":[]}).to_string(),
                "acme/rocket",
                "review",
                "head",
            )
        };
        assert!(
            read("diverged")
                .unwrap_err()
                .to_string()
                .contains("diverged")
        );
        assert!(read("behind").is_err());
        let diff = read("ahead").unwrap();
        assert_eq!((diff.base.as_str(), diff.head.as_str()), ("review", "head"));
        assert_eq!(diff.commits, 2);
    }

    #[test]
    fn a_single_commit_takes_files_from_each_page_and_uses_its_first_parent() {
        let pages = r#"{"sha":"abc","parents":[{"sha":"parent"}],"files":[{"filename":"a","status":"added","additions":1,"deletions":0}]}
            {"sha":"abc","parents":[{"sha":"parent"}],"files":[{"filename":"b","status":"added","additions":1,"deletions":0}]}"#;
        let diff = single(pages, "acme/rocket", "abc").unwrap();
        assert_eq!(diff.base, "parent");
        assert_eq!(diff.commits, 1);
        assert_eq!(diff.files.len(), 2);
        assert!(single(pages, "acme/rocket", "def").is_err());
    }

    #[test]
    fn an_absent_or_failed_mutation_does_not_change_the_mark() {
        assert!(
            marked(
                r#"{"data":{"markFileAsViewed":{"clientMutationId":null}}}"#,
                "markFileAsViewed"
            )
            .is_ok()
        );
        assert!(marked(r#"{"data":{"markFileAsViewed":null}}"#, "markFileAsViewed").is_err());
        assert!(
            marked(
                r#"{"data":null,"errors":[{"message":"Denied"}]}"#,
                "unmarkFileAsViewed"
            )
            .unwrap_err()
            .to_string()
            .contains("Denied")
        );
    }
}
