//! Walls and search: `/catalog`, `/catalog/query` and the libraries.

use axum::Json;
use axum::extract::State;
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Routes, Shared};
use crate::art::hash;
use crate::auth::{MaybeViewer, Viewer};
use crate::card::{self, Sizes};
use crate::data::{Kind, Node, Title, fold};
use crate::page::{LIMITS, Limits, Params, Payload, paginate};
use crate::problem::Problem;
use crate::state::{App, ProfileData};

pub(super) fn routes() -> Routes {
    Routes::new()
        .route("/user/libraries", get(libraries))
        .route("/catalog", get(catalog))
        .route("/catalog/query", post(query))
}

async fn libraries(State(app): Shared, _viewer: MaybeViewer) -> Json<Value> {
    let items: Vec<Value> = (0..)
        .zip(&app.catalog.libraries)
        .map(|(order, l): (u32, _)| {
            json!({
                "id": l.id,
                "name": l.name,
                "type": l.kind,
                "sort_order": order,
                "box_sets_enabled": l.kind == "movies",
            })
        })
        .collect();
    Json(json!({ "items": items, "page": { "has_more": false } }))
}

/// A child profile sees what is rated for everyone.
pub(super) fn visible(title: &Title, child: bool) -> bool {
    !child || title.age.as_deref() == Some("TP")
}

#[derive(Deserialize)]
struct Rule {
    field: String,
    op: String,
    value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    #[serde(rename = "match")]
    mode: Option<String>,
    rules: Vec<Rule>,
}

fn rule_error(detail: &str) -> Problem {
    Problem::validation("body.groups", "invalid", detail)
}

fn matches(rule: &Rule, node: Node<'_>, data: &ProfileData) -> Result<bool, Problem> {
    let title = node.title();
    let text = rule.value.as_str().map(fold).unwrap_or_default();
    let number = |v: &Value| v.as_f64().ok_or_else(|| rule_error("This rule needs a number."));
    let compare = |actual: f64| -> Result<bool, Problem> {
        Ok(match rule.op.as_str() {
            "is" => actual == number(&rule.value)?,
            "gt" => actual > number(&rule.value)?,
            "gte" => actual >= number(&rule.value)?,
            "lt" => actual < number(&rule.value)?,
            "lte" => actual <= number(&rule.value)?,
            "between" => match rule.value.as_array().map(Vec::as_slice) {
                Some([low, high]) => actual >= number(low)? && actual <= number(high)?,
                _ => return Err(rule_error("between needs [min, max].")),
            },
            _ => return Err(rule_error("Unsupported operator for this field.")),
        })
    };
    let equals = |actual: bool| -> Result<bool, Problem> {
        match rule.op.as_str() {
            "is" => Ok(actual),
            "is_not" => Ok(!actual),
            _ => Err(rule_error("Unsupported operator for this field.")),
        }
    };
    match rule.field.as_str() {
        "title" => {
            let actual = fold(&title.title);
            Ok(match rule.op.as_str() {
                "contains" => actual.contains(&text),
                "not_contains" => !actual.contains(&text),
                "is" => actual == text,
                "is_not" => actual != text,
                "begins_with" => actual.starts_with(&text),
                "ends_with" => actual.ends_with(&text),
                _ => return Err(rule_error("Unsupported operator for title.")),
            })
        }
        "genre" => equals(title.genres.iter().any(|g| fold(g) == text)),
        "content_rating" => equals(title.age.as_deref().map(fold) == Some(text.clone())),
        "watched" => {
            let watched = data.progress.get(&node.id()).is_some_and(|p| p.completed);
            equals(watched == rule.value.as_bool().unwrap_or(true))
        }
        "year" => compare(f64::from(title.year.unwrap_or(0))),
        "runtime" => compare(f64::from(title.minutes)),
        "rating_imdb" | "rating_tmdb" => compare(title.rating.unwrap_or(0.0)),
        _ => Err(rule_error("Unknown rule field.")),
    }
}

fn combine(mode: Option<&str>, mut verdicts: impl Iterator<Item = bool>) -> bool {
    if mode == Some("any") { verdicts.any(|v| v) } else { verdicts.all(|v| v) }
}

/// The titles a `source` selects, in its own order.
fn source<'a>(app: &'a App, data: &ProfileData, params: &Params) -> Result<Vec<Node<'a>>, Problem> {
    let catalog = &app.catalog;
    let nodes =
        |ids: &mut dyn Iterator<Item = &str>| -> Vec<Node<'a>> { ids.filter_map(|id| catalog.find(id)).collect() };
    let newest = |map: &std::collections::BTreeMap<String, jiff::Timestamp>| {
        let mut ids: Vec<_> = map.iter().collect();
        ids.sort_by(|a, b| b.1.cmp(a.1).then(b.0.cmp(a.0)));
        nodes(&mut ids.into_iter().map(|(id, _)| id.as_str()))
    };
    let missing = |name: &str| Problem::validation(&format!("query.{name}"), "required", "This source needs it.");
    let all = || catalog.titles.iter().map(Node::Title).collect();
    let by_person = |id: &str| {
        catalog
            .titles
            .iter()
            .filter(|t| t.director.as_deref() == Some(id) || t.cast.iter().any(|c| c.0 == id))
            .map(Node::Title)
            .collect()
    };
    Ok(match params.get("source").unwrap_or("query") {
        "query" => params.get("person_id").map_or_else(all, by_person),
        "person" => by_person(params.get("person_id").ok_or_else(|| missing("person_id"))?),
        "favorites" => newest(&data.favorites),
        "watchlist" => newest(&data.watchlist),
        "history" => {
            let mut seen: Vec<_> = data.progress.iter().collect();
            seen.sort_by_key(|entry| std::cmp::Reverse(entry.1.updated_at));
            nodes(&mut seen.into_iter().map(|(id, _)| id.as_str()))
        }
        "library_collection" | "user_collection" => {
            let id = params.get("collection_id").ok_or_else(|| missing("collection_id"))?;
            let collection = catalog
                .collections
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| Problem::not_found("No such collection."))?;
            nodes(&mut collection.items.iter().map(String::as_str))
        }
        "section" => {
            let id = params.get("section_id").ok_or_else(|| missing("section_id"))?;
            let section = super::home::sections(app, data, false)
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(|| Problem::not_found("No such section."))?;
            section.items
        }
        _ => {
            return Err(Problem::validation("query.source", "invalid", "Unknown source."));
        }
    })
}

/// Sorts by `field` or `-field` and says what was applied.
fn sort(nodes: &mut [Node<'_>], sort: &str) -> Result<Value, Problem> {
    let (descending, field) = sort.strip_prefix('-').map_or((false, sort), |f| (true, f));
    match field {
        "title" => nodes.sort_by(|a, b| a.title().sort.cmp(&b.title().sort)),
        "year" | "release_date" => nodes.sort_by_key(|n| n.title().year.unwrap_or(0)),
        "added_at" => nodes.sort_by_key(|n| n.title().added_at),
        "rating" | "rating_imdb" | "rating_tmdb" => nodes.sort_by(|a, b| {
            let rating = |n: &Node<'_>| n.title().rating.unwrap_or(0.0);
            rating(a).total_cmp(&rating(b))
        }),
        "runtime" => nodes.sort_by_key(|n| n.minutes()),
        "random" => nodes.sort_by_key(|n| hash(&n.id())),
        _ => {
            return Err(Problem::validation("query.sort", "invalid", "Unknown sort field."));
        }
    }
    if descending {
        nodes.reverse();
    }
    Ok(json!({ "field": field, "order": if descending { "desc" } else { "asc" } }))
}

fn browse(app: &App, viewer: &Viewer, params: &Params, groups: &[Group], limits: &Limits) -> Result<Value, Problem> {
    let sizes = Sizes::from_params(params)?;
    let data = app.store().profile(&viewer.profile).clone();
    let mut nodes = source(app, &data, params)?;

    let kind = params.get("type");
    let q = params.get("q").map(fold);
    // Episodes only show when asked for, on their own or with a search.
    if matches!(kind, Some("episode" | "video_with_episodes")) && q.is_some() || kind == Some("episode") {
        let episodes: Vec<Node<'_>> =
            app.catalog.titles.iter().flat_map(|t| t.episodes().map(move |(s, n)| Node::Episode(t, s, n))).collect();
        nodes.extend(episodes);
    }
    let prefix = params.get("name_prefix").map(fold);
    let year = |name: &str| params.number(name);
    let (year_min, year_max) = (year("year_min")?, year("year_max")?);
    let library = params.get("library_id");
    let genre = params.get("genre").map(fold);
    let rating = params.get("content_rating");

    let mut kept = Vec::with_capacity(nodes.len());
    for node in nodes {
        let title = node.title();
        let wanted_kind = match kind {
            None => node.kind() != "episode",
            Some("movie") => node.kind() == "movie",
            Some("series") => node.kind() == "series",
            Some("episode") => node.kind() == "episode",
            Some("video") => node.kind() != "episode",
            Some("video_with_episodes") => true,
            Some(_) => false,
        };
        let text = |needle: &str| match node {
            Node::Episode(_, s, n) => fold(&s.episodes[n as usize - 1]).contains(needle),
            _ => title.search.contains(needle),
        };
        let year = title.year.map(u64::from);
        if !(wanted_kind
            && visible(title, viewer.child)
            && q.as_deref().is_none_or(text)
            && prefix.as_deref().is_none_or(|p| {
                if p == "#" {
                    !title.sort.starts_with(|c: char| c.is_ascii_alphabetic())
                } else {
                    title.sort.starts_with(p)
                }
            })
            && library.is_none_or(|l| title.library_id() == l)
            && genre.as_deref().is_none_or(|g| title.genres.iter().any(|have| fold(have) == g))
            && rating.is_none_or(|r| title.age.as_deref() == Some(r))
            && year_min.is_none_or(|min| year.is_some_and(|y| y >= min))
            && year_max.is_none_or(|max| year.is_some_and(|y| y <= max)))
        {
            continue;
        }
        let mut verdicts = Vec::with_capacity(groups.len());
        for group in groups {
            let rules = group.rules.iter().map(|r| matches(r, node, &data)).collect::<Result<Vec<_>, _>>()?;
            verdicts.push(combine(group.mode.as_deref(), rules.into_iter()));
        }
        if groups.is_empty() || combine(params.get("match"), verdicts.into_iter()) {
            kept.push(node);
        }
    }

    let own_order = !matches!(params.get("source"), None | Some("query"));
    let effective = match params.get("sort") {
        Some(field) => Some(sort(&mut kept, field)?),
        None if own_order => None,
        None if q.is_some() => {
            // Relevance: titles that start with the search come first.
            let needle = q.as_deref().unwrap_or_default();
            kept.sort_by_key(|n| (!n.title().sort.starts_with(needle), n.title().sort.clone()));
            None
        }
        None => Some(sort(&mut kept, "-added_at")?),
    };

    let total = kept.len();
    let filter = params.filter_key(&format!(
        "catalog:{}:{}",
        viewer.profile,
        groups.iter().map(|g| g.rules.len()).sum::<usize>()
    ));
    let window = paginate(kept, params, limits, &filter)?;
    let skip = params.flag("skip_total");
    let exact = !skip && window.offset == 0;
    let page = window.info();
    let items: Vec<Value> = window.items.into_iter().map(|n| card::item(app, &data, n, sizes)).collect();
    let mut body = json!({
        "items": items,
        "page": page,
        "total": if skip { 0 } else { total },
        "total_exact": exact,
        "window_cursor": URL_SAFE_NO_PAD.encode(format!("{:016x}", hash(&filter))),
    });
    if let Some(effective) = effective {
        body["effective_sort"] = effective;
    }
    Ok(body)
}

async fn catalog(State(app): Shared, viewer: Viewer, params: Params) -> Result<Json<Value>, Problem> {
    let groups: Vec<Group> = match params.get("groups") {
        Some(text) => {
            serde_json::from_str(text).map_err(|e| Problem::validation("query.groups", "invalid", e.to_string()))?
        }
        None => Vec::new(),
    };
    browse(&app, &viewer, &params, &groups, &LIMITS).map(Json)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogQuery {
    collection_id: Option<String>,
    cursor: Option<String>,
    group: Option<String>,
    groups: Option<Vec<Group>>,
    library_id: Option<String>,
    limit: Option<u64>,
    #[serde(rename = "match")]
    mode: Option<String>,
    name_prefix: Option<String>,
    order: Option<String>,
    person_id: Option<String>,
    q: Option<String>,
    query_limit: Option<u64>,
    scope: Option<String>,
    section_id: Option<String>,
    seek: Option<u64>,
    skip_total: Option<bool>,
    sort: Option<String>,
    source: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

async fn query(
    State(app): Shared,
    viewer: Viewer,
    mut params: Params,
    Payload(body): Payload<CatalogQuery>,
) -> Result<Json<Value>, Problem> {
    let sort = body.sort.map(|field| {
        if body.order.as_deref() == Some("desc") && !field.starts_with('-') { format!("-{field}") } else { field }
    });
    let fields = [
        ("collection_id", body.collection_id),
        ("cursor", body.cursor),
        ("group", body.group),
        ("library_id", body.library_id),
        ("limit", body.limit.map(|v| v.to_string())),
        ("match", body.mode),
        ("name_prefix", body.name_prefix),
        ("person_id", body.person_id),
        ("q", body.q),
        ("query_limit", body.query_limit.map(|v| v.to_string())),
        ("scope", body.scope),
        ("section_id", body.section_id),
        ("seek", body.seek.map(|v| v.to_string())),
        ("skip_total", body.skip_total.map(|v| v.to_string())),
        ("sort", sort),
        ("source", body.source),
        ("type", body.kind),
    ];
    for (name, value) in fields {
        if let Some(value) = value {
            params.0.insert(name.to_owned(), value);
        }
    }
    let limits = Limits { default: 50, max: 100 };
    let groups = body.groups.unwrap_or_default();
    browse(&app, &viewer, &params, &groups, &limits).map(Json)
}

/// Films and series that are not generated filler, newest additions first.
pub(super) fn newest(app: &App, child: bool, kind: Option<Kind>) -> Vec<Node<'_>> {
    let mut titles: Vec<&Title> =
        app.catalog.titles.iter().filter(|t| visible(t, child) && kind.is_none_or(|k| t.kind == k)).collect();
    titles.sort_by_key(|t| std::cmp::Reverse(t.added_at));
    titles.into_iter().map(Node::Title).collect()
}
