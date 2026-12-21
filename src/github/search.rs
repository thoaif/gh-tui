//! Repository search reads only enough to pick an item. Opening it reads the full
//! item by number, as `gh-tui preview` does.

use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;

use super::{RawRepositoryName, gh, item_state};
use crate::model::State;

const QUERY: &str = "query($q: String!, $after: String) {
  search(query: $q, type: ISSUE, first: 100, after: $after) {
    issueCount
    pageInfo { hasNextPage endCursor }
    nodes {
      __typename
      ... on Issue { number title state repository { nameWithOwner } }
      ... on PullRequest { number title state repository { nameWithOwner } }
    }
  }
}";

pub(crate) struct Hit {
    pub number: u64,
    pub pull: bool,
    pub state: State,
    pub title: String,
}

#[derive(Default)]
pub(crate) struct Page {
    pub items: Vec<Hit>,
    pub total: usize,
    pub next: Option<String>,
}

pub(crate) fn titles(repo: &str, text: &str, after: Option<&str>) -> Result<Page> {
    let query = format!("query={QUERY}");
    let q = format!("q={}", title_query(repo, text)?);
    let mut args = vec!["api", "graphql", "-f", &query, "-f", &q];
    let cursor;
    if let Some(after) = after {
        cursor = format!("after={after}");
        args.extend(["-f", &cursor]);
    }
    parse(repo, &gh(&args)?)
}

fn title_query(repo: &str, text: &str) -> Result<String> {
    // Quote each word separately so words need not be adjacent and a qualifier
    // such as `is:open` is part of the title.
    let mut query = format!("repo:{repo} in:title");
    let prefix = query.len();
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\\')) {
        if !word.is_empty() {
            query.push_str(" \"");
            query.push_str(word);
            query.push('"');
        }
    }
    ensure!(
        query.len() > prefix,
        "Enter words from a title or a number."
    );
    Ok(query)
}

#[derive(Deserialize)]
struct Answer {
    data: Data,
}

#[derive(Deserialize)]
struct Data {
    search: Search,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    issue_count: usize,
    page_info: PageInfo,
    nodes: Vec<Option<Node>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
enum Kind {
    Issue,
    PullRequest,
}

#[derive(Deserialize)]
struct Node {
    #[serde(rename = "__typename")]
    kind: Kind,
    repository: RawRepositoryName,
    number: u64,
    title: String,
    state: String,
}

fn parse(repo: &str, answer: &str) -> Result<Page> {
    let answer: Answer =
        serde_json::from_str(answer).context("unexpected search answer from GitHub")?;
    let search = answer.data.search;
    let items = search
        .nodes
        .into_iter()
        .flatten()
        .filter(|node| node.repository.name_with_owner.eq_ignore_ascii_case(repo))
        .map(|node| Hit {
            number: node.number,
            pull: matches!(node.kind, Kind::PullRequest),
            state: item_state(&node.state, None),
            title: node.title,
        })
        .collect();
    Ok(Page {
        items,
        total: search.issue_count,
        next: search
            .page_info
            .end_cursor
            .filter(|_| search.page_info.has_next_page),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_words_cannot_change_the_repository_or_filter_by_state() {
        assert_eq!(
            title_query("acme/rocket", r#"Fix "lift off" repo:other/repo is:open"#).unwrap(),
            r#"repo:acme/rocket in:title "Fix" "lift" "off" "repo:other/repo" "is:open""#
        );
        assert!(title_query("acme/rocket", "  \" ").is_err());
    }

    #[test]
    fn a_search_keeps_both_kinds_and_all_states_in_this_repository() {
        let answer = r#"{"data":{"search":{
            "issueCount":7, "pageInfo":{"hasNextPage":true,"endCursor":"second"},
            "nodes":[
                {"__typename":"Issue","number":1,"title":"Lift","state":"OPEN","repository":{"nameWithOwner":"Acme/Rocket"}},
                {"__typename":"Issue","number":2,"title":"Lift off","state":"CLOSED","repository":{"nameWithOwner":"acme/rocket"}},
                {"__typename":"PullRequest","number":3,"title":"Lift off","state":"OPEN","repository":{"nameWithOwner":"acme/rocket"}},
                {"__typename":"PullRequest","number":4,"title":"Lift off","state":"MERGED","repository":{"nameWithOwner":"acme/rocket"}},
                {"__typename":"PullRequest","number":5,"title":"Lift off","state":"CLOSED","repository":{"nameWithOwner":"acme/rocket"}},
                {"__typename":"Issue","number":6,"title":"Lift","state":"OPEN","repository":{"nameWithOwner":"other/repo"}},
                null
            ]}}}"#;
        let page = parse("acme/rocket", answer).unwrap();
        assert_eq!(page.total, 7);
        assert_eq!(page.next.as_deref(), Some("second"));
        assert_eq!(page.items[0].title, "Lift");
        let rows: Vec<_> = page
            .items
            .iter()
            .map(|r| (r.number, r.pull, r.state))
            .collect();
        assert_eq!(
            rows,
            [
                (1, false, State::Open),
                (2, false, State::Closed),
                (3, true, State::Open),
                (4, true, State::Merged),
                (5, true, State::Closed),
            ]
        );
    }
}
