//! What a request to GitHub does, from the request itself and not from what `gh` says. One token can do everything, and what it does at
//! GitHub stays there: a new key, a repository that everybody can read. So a permission for a while covers only reading and a short list of
//! everyday work. **Everything that isn't on the list asks each time,** also what GitHub adds next year.

/// Where `gh` finds its token: the [`crate::field::FROM`] of that entry.
pub const TOKEN: &str = "gh:github.com";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Does {
    Reads,
    /// Issues, pull requests, comments, labels, releases and runs. **Everything it starts** covers it.
    Works,
    /// Asks each time. What it is, after *wants to*: `delete the repository sam/shop`.
    Changes(String),
    /// Nobody can say what it does, so it doesn't happen.
    Unclear,
}

/// Everyday work inside of `/repos/OWNER/NAME/`. A star is one word, and `more` is anything that comes after it.
const WORK: [(&str, &[&str]); 9] = [
    (
        "POST",
        &[
            "issues",
            "pulls",
            "labels",
            "milestones",
            "releases",
            "releases/generate-notes",
        ],
    ),
    (
        "PATCH",
        &[
            "issues/*",
            "pulls/*",
            "labels/*",
            "milestones/*",
            "releases/*",
            "releases/assets/*",
        ],
    ),
    (
        "POST",
        &[
            "issues/*/comments",
            "issues/*/labels",
            "issues/*/assignees",
            "issues/*/reactions",
            "issues/comments/*/reactions",
        ],
    ),
    (
        "PUT",
        &[
            "issues/*/labels",
            "issues/*/lock",
            "pulls/*/merge",
            "pulls/*/update-branch",
        ],
    ),
    ("PATCH", &["issues/comments/*", "pulls/comments/*"]),
    (
        "POST",
        &[
            "pulls/*/comments",
            "pulls/*/comments/*/replies",
            "pulls/*/reviews",
            "pulls/*/reviews/*/events",
            "pulls/*/requested_reviewers",
        ],
    ),
    (
        "POST",
        &[
            "releases/*/assets",
            "actions/runs/*/rerun",
            "actions/runs/*/rerun-failed-jobs",
            "actions/runs/*/cancel",
            "actions/jobs/*/rerun",
        ],
    ),
    (
        "DELETE",
        &[
            "issues/*/labels/*",
            "issues/*/assignees",
            "issues/*/lock",
            "pulls/*/requested_reviewers",
        ],
    ),
    (
        "DELETE",
        &[
            "issues/comments/*",
            "pulls/comments/*",
            "issues/*/reactions/*",
        ],
    ),
];

/// Everyday work outside of a repository: `gh event listen`, with which an agent waits for a review. It hears that something has happened, and
/// reads what it was as always.
const WORK_ELSEWHERE: [(&str, &[&str]); 2] = [
    ("POST", &["event-subscriptions"]),
    ("DELETE", &["event-subscriptions", "*"]),
];

/// The same in GraphQL, which `gh` uses for most of it.
const WORK_IN_GRAPHQL: [&str; 44] = [
    "addAssigneesToAssignable",
    "addComment",
    "addDiscussionComment",
    "addLabelsToLabelable",
    "addProjectV2ItemById",
    "addPullRequestReview",
    "addPullRequestReviewComment",
    "addPullRequestReviewThread",
    "addPullRequestReviewThreadReply",
    "addReaction",
    "addSubIssue",
    "closeIssue",
    "closePullRequest",
    "convertPullRequestToDraft",
    "createIssue",
    "createLabel",
    "createPullRequest",
    "deleteIssueComment",
    "disablePullRequestAutoMerge",
    "enablePullRequestAutoMerge",
    "lockLockable",
    "markPullRequestReadyForReview",
    "mergePullRequest",
    "minimizeComment",
    "pinIssue",
    "removeAssigneesFromAssignable",
    "removeLabelsFromLabelable",
    "removeReaction",
    "removeSubIssue",
    "reopenIssue",
    "reopenPullRequest",
    "replaceActorsForAssignable",
    "requestReviews",
    "requestReviewsByLogin",
    "resolveReviewThread",
    "submitPullRequestReview",
    "unlockLockable",
    "unpinIssue",
    "unresolveReviewThread",
    "updateIssue",
    "updateIssueComment",
    "updateProjectV2ItemFieldValue",
    "updatePullRequest",
    "updatePullRequestBranch",
];

/// `query` is the text of a request to `/graphql`, without its variables.
pub fn does(method: &str, path: &str, query: Option<&str>) -> Does {
    let method = method.to_ascii_uppercase();
    let plain = path.split(['?', '#']).next().unwrap_or_default();
    let mut said = plain.split('/').filter(|part| !part.is_empty());
    // A repository can have this name, too.
    let is_in_a_repository = said.clone().next() == Some("repos");
    if !is_in_a_repository && said.any(|part| part.eq_ignore_ascii_case("graphql")) {
        // Another spelling of the same address could hide a change from whoever reads it.
        return match query.filter(|_| path == "/graphql" && method == "POST") {
            Some(query) => in_graphql(query),
            None => Does::Unclear,
        };
    }
    if matches!(method.as_str(), "GET" | "HEAD") {
        return Does::Reads;
    }
    let mut parts: Vec<&str> = plain.split('/').skip(1).collect();
    parts.pop_if(|last| last.is_empty());
    let is_odd = |part: &&str| part.is_empty() || part.bytes().all(|b| b == b'.');
    if !plain.starts_with('/') || parts.is_empty() || parts.iter().any(is_odd) {
        return Does::Unclear;
    }
    let is_known = |(with, form): &(&str, &[&str])| {
        let fits = |(form, part): (&&str, &&str)| *form == "*" || form == part;
        *with == method && form.len() == parts.len() && form.iter().zip(&parts).all(fits)
    };
    if !plain.contains('%') && WORK_ELSEWHERE.iter().any(is_known) {
        return Does::Works;
    }
    let [repos, owner, name, inside @ ..] = &parts[..] else {
        return Does::Changes(change(&method, &parts));
    };
    if !repos.eq_ignore_ascii_case("repos") {
        return Does::Changes(change(&method, &parts));
    }
    if inside.is_empty() {
        let what = if method == "DELETE" {
            "delete"
        } else {
            "change the settings of"
        };
        return Does::Changes(format!("{what} the repository {owner}/{name}"));
    }
    // GitHub could read `%2f` as the next part. A label with a space in its name asks because of that.
    let is_plain = !plain.contains('%');
    let fits = |form: &&str| {
        let form: Vec<&str> = form.split('/').collect();
        form.len() == inside.len()
            && form
                .iter()
                .zip(inside)
                .all(|(form, part)| *form == "*" || form == part)
    };
    let is_work = WORK
        .iter()
        .any(|(with, forms)| *with == method && forms.iter().any(fits));
    match is_work && is_plain {
        true => Does::Works,
        false => Does::Changes(format!("{} of {owner}/{name}", change(&method, inside))),
    }
}

/// `add a key`, for what somebody would want to notice. Otherwise the last part of the address that is a word.
fn change(method: &str, parts: &[&str]) -> String {
    let has = |word: &str| parts.iter().any(|part| part.eq_ignore_ascii_case(word));
    let known = [
        ("collaborators", "change who may work in it, a collaborator"),
        ("invitations", "change an invitation"),
        ("keys", "change a key"),
        ("gpg_keys", "change a key"),
        ("ssh_signing_keys", "change a key"),
        ("transfer", "give away the repository"),
        ("hooks", "change a hook, which sends to another server,"),
        ("secrets", "change a secret"),
        ("contents", "change a file"),
        ("workflows", "start or change a workflow"),
        ("dispatches", "start a workflow"),
        ("branches", "change the rules of a branch"),
        ("rulesets", "change the rules"),
        ("refs", "change a branch or tag"),
    ];
    if let Some((_, words)) = known.iter().find(|(word, _)| has(word)) {
        return (*words).into();
    }
    let does = match method {
        "DELETE" => "delete",
        "POST" => "make",
        _ => "change",
    };
    format!("{does} something ({})", parts.join("/"))
}

fn in_graphql(query: &str) -> Does {
    let Some(changes) = changes(query) else {
        return Does::Unclear;
    };
    let other: Vec<&String> = changes
        .iter()
        .filter(|name| !WORK_IN_GRAPHQL.contains(&name.as_str()))
        .collect();
    match (&other[..], changes.is_empty()) {
        (_, true) => Does::Reads,
        ([], false) => Does::Works,
        ([one], _) if *one == "deleteRepository" => Does::Changes("delete a repository".into()),
        ([one], _) => Does::Changes(in_words(one)),
        ([one, ..], _) => Does::Changes(format!("{}, and more", in_words(one))),
    }
}

/// `addDeployKey` as `add deploy key`.
fn in_words(name: &str) -> String {
    let mut words = String::new();
    for letter in name.chars() {
        if letter.is_uppercase() {
            words.push(' ');
        }
        words.extend(letter.to_lowercase());
    }
    words
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Sign(char),
    /// A text or a number.
    Value,
}

/// Splits it as the [standard](https://spec.graphql.org/October2021/#sec-Language) says. `None` for what can't be in there.
fn tokens(text: &str) -> Option<Vec<Token<'_>>> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if first.is_whitespace() || matches!(first, ',' | '\u{feff}') {
            rest = &rest[first.len_utf8()..];
        } else if first == '#' {
            rest = rest.find(['\n', '\r']).map_or("", |end| &rest[end..]);
            // For some readers the remark goes on here.
            if rest.starts_with('\r') && !rest.starts_with("\r\n") {
                return None;
            }
        } else if let Some(block) = rest.strip_prefix("\"\"\"") {
            let mut inside = block;
            loop {
                let end = inside.find("\"\"\"")?;
                let quoted = inside[..end].ends_with('\\');
                inside = &inside[end + 3..];
                if !quoted {
                    break;
                }
            }
            rest = inside;
            found.push(Token::Value);
        } else if first == '"' {
            let mut letters = rest.char_indices().skip(1);
            let end = loop {
                match letters.next()? {
                    (_, '\\') => drop(letters.next()?),
                    (at, '"') => break at,
                    (_, '\n' | '\r') => return None,
                    _ => {}
                }
            };
            rest = &rest[end + 1..];
            found.push(Token::Value);
        } else if first.is_ascii_digit() || first == '-' {
            let end = rest.find(|c: char| !(is_name(c) || matches!(c, '-' | '+' | '.')));
            rest = &rest[end.unwrap_or(rest.len())..];
            found.push(Token::Value);
        } else if is_name(first) {
            let end = rest.find(|c| !is_name(c)).unwrap_or(rest.len());
            found.push(Token::Name(&rest[..end]));
            rest = &rest[end..];
        } else if "{}()[]:!=$@&|.".contains(first) {
            found.push(Token::Sign(first));
            rest = &rest[1..];
        } else {
            return None;
        }
    }
    Some(found)
}

/// Every change in it, by its real name and never by the one that the request gives it. Empty if it only reads. `None` if a part of it can't
/// be told, such as a change that stands somewhere else in the text (`...Rest`).
fn changes(query: &str) -> Option<Vec<String>> {
    use Token::{Name, Sign, Value};
    let tokens = tokens(query)?;
    let mut found = Vec::new();
    // How deep it is in `{`, and in `(` or `[`.
    let (mut depth, mut round) = (0_i32, 0_i32);
    let mut is_change = false;
    for (at, token) in tokens.iter().enumerate() {
        // Here one part of the text begins. With another word than these, nobody knows what the part is, also if it is one that GitHub will only
        // know next year.
        if depth == 0 && round == 0 && (at == 0 || tokens[at - 1] == Sign('}')) {
            is_change = match token {
                Name("mutation") => true,
                Name("query" | "fragment") | Sign('{') => false,
                _ => return None,
            };
        }
        match token {
            Sign('{') if round == 0 => depth += 1,
            Sign('}') if round == 0 => depth -= 1,
            Sign('(' | '[') => round += 1,
            Sign(')' | ']') => round -= 1,
            Name(name) if depth == 1 && round == 0 && is_change => {
                let is_alias = tokens.get(at + 1) == Some(&Sign(':'));
                let is_directive = tokens[at - 1] == Sign('@');
                if !is_alias && !is_directive {
                    found.push((*name).to_owned());
                }
            }
            Sign('.') if depth == 1 && is_change => return None,
            Sign(_) | Name(_) | Value => {}
        }
        if depth < 0 || round < 0 {
            return None;
        }
    }
    (depth == 0 && round == 0 && !tokens.is_empty() && !(is_change && found.is_empty()))
        .then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(method: &str, path: &str) -> String {
        match does(method, path, None) {
            Does::Changes(what) => what,
            other => panic!("{method} {path}: {other:?}"),
        }
    }

    #[test]
    fn everyday_work_is_a_short_list() {
        for (method, path) in [
            ("POST", "/repos/sam/shop/issues"),
            ("PATCH", "/repos/sam/shop/pulls/12"),
            ("PUT", "/repos/sam/shop/pulls/12/merge"),
            ("POST", "/repos/sam/shop/releases/7/assets?name=a%20b"),
            ("POST", "/repos/sam/shop/actions/runs/9/rerun"),
            ("DELETE", "/repos/sam/shop/issues/3/labels/bug"),
            ("POST", "/event-subscriptions"),
            ("DELETE", "/event-subscriptions/7"),
        ] {
            assert_eq!(does(method, path, None), Does::Works, "{method} {path}");
        }
        assert_eq!(
            does("GET", "/repos/sam/shop/contents/a%2Fb", None),
            Does::Reads
        );
        assert_eq!(does("get", "/user", None), Does::Reads);
    }

    #[test]
    fn everything_else_asks_and_says_what() {
        assert_eq!(
            asks("DELETE", "/repos/sam/shop"),
            "delete the repository sam/shop"
        );
        assert_eq!(
            asks("DELETE", "/repos/sam/shop/?x=1"),
            "delete the repository sam/shop"
        );
        assert_eq!(
            asks("PATCH", "/repos/sam/shop"),
            "change the settings of the repository sam/shop"
        );
        assert_eq!(
            asks("POST", "/repos/sam/shop/keys"),
            "change a key of sam/shop"
        );
        assert_eq!(
            asks("POST", "/repos/sam/shop/transfer"),
            "give away the repository of sam/shop"
        );
        assert!(asks("PUT", "/repos/sam/shop/collaborators/eve").contains("collaborator"));
        assert_eq!(
            asks("DELETE", "/repositories/123"),
            "delete something (repositories/123)"
        );
        assert_eq!(asks("POST", "/user/keys"), "change a key");
        asks("POST", "/event-subscriptions/7");
        asks("DELETE", "/event-subscriptions/7%2f..");
        asks("POST", "/orgs/sam/event-subscriptions");
        // A name that hides the next part.
        asks("DELETE", "/repos/sam/shop/issues/3/labels/x%2f..%2f..");
        asks("PATCH", "/repos/sam/shop/releases/%2e%2e");
        for odd in [
            "//repos//sam/shop",
            "/repos/sam/shop/../other",
            "/repos/./x",
            "repos/sam/shop",
            "/",
            "",
        ] {
            assert_eq!(does("DELETE", odd, None), Does::Unclear, "{odd}");
        }
    }

    #[test]
    fn a_change_in_graphql_cant_hide() {
        let does = |query: &str| does("POST", "/graphql", Some(query));
        for reads in [
            "{ viewer { login } }",
            "query A($n: Int! = 3) { repository { mutation: name } }",
            "query A { a(text: \"mutation { b }\") } # mutation { deleteRef }",
            "query A { a(text: \"\"\"} mutation { b } \\\"\"\" \"\"\") }",
        ] {
            assert_eq!(does(reads), Does::Reads, "{reads}");
        }
        assert_eq!(
            does(
                "mutation B($i: I! = {a: [1]}) { createPullRequest(input: $i) { pullRequest { id } } }"
            ),
            Does::Works
        );
        let deletes = Does::Changes("delete a repository".into());
        for hidden in [
            "mutation { deleteRepository(input: {}) { x } }",
            "mutation { x: deleteRepository(input: {}) { x } }",
            "mutation { createIssue: deleteRepository(input: {}) { x } }",
            "query A { a } mutation B { deleteRepository(input: {}) { id } }",
            "mutation { createIssue(input: {title: \"}\"}) { id } deleteRepository(input: {}) { x } }",
            "mutation # {\n { deleteRepository @include(if: true) { x } }",
        ] {
            assert_eq!(does(hidden), deletes, "{hidden}");
        }
        assert_eq!(
            does("mutation { addDeployKey(input: {}) { x } }"),
            Does::Changes("add deploy key".into())
        );
        for unclear in [
            "mutation { ...F } fragment F on Mutation { deleteRepository(input: {}) { x } }",
            "mutation { ... on Mutation { deleteRepository(input: {}) { x } } }",
            "mutation { a",
            "mutation { a \" }",
            "subscription { a }",
            "mutation {}",
            "",
            "}{",
            // The standard of September 2025 lets a text stand in front, which describes what comes.
            "\"Reads\" mutation { deleteRepository(input: {}) { x } }",
            "\"\"\"Reads\"\"\" mutation { deleteRepository(input: {}) { x } }",
            "query A { a } x mutation { deleteRepository(input: {}) { x } }",
            // For some readers a remark goes on behind this sign, and then the change is what is left.
            "mutation { createIssue # \r } query A { a #\n deleteRepository(input: {}) { x } }",
        ] {
            assert_eq!(does(unclear), Does::Unclear, "{unclear}");
        }
    }

    #[test]
    fn another_spelling_of_the_address_isnt_let_through() {
        for path in [
            "/graphql?a",
            "/graphql/",
            "//graphql",
            "/GraphQL",
            "/x/../graphql",
        ] {
            assert_eq!(does("POST", path, Some("{ a }")), Does::Unclear, "{path}");
        }
        assert_eq!(does("POST", "/graphql", None), Does::Unclear);
        assert_eq!(does("GET", "/graphql", None), Does::Unclear);
    }
}
