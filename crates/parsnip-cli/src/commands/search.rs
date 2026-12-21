//! Search commands

use std::collections::{HashMap, HashSet};

use clap::Args;

use crate::commands::not_found::{project_for_list, refused};
use crate::view::{emit, SearchHit, SearchHitRelation, SearchView};
use crate::{AppContext, Cli};
use parsnip_core::{ProjectId, Relation, SearchMode, SearchQuery};

/// The values of `--mode`. clap refuses a value that is not in this list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ModeArg {
    // No doc comments on the values: with them clap prints the long help layout for all
    // options of `search --help`.
    // The text is a part of a name, a type, an observation or a tag.
    Exact,
    // Tolerant of typing errors.
    Fuzzy,
    // The words of the text, in rank order (BM25).
    Fulltext,
    // The full-text hits in rank order, then the exact matches that are not in the list.
    Hybrid,
}

impl From<ModeArg> for SearchMode {
    fn from(mode: ModeArg) -> Self {
        match mode {
            ModeArg::Exact => SearchMode::Exact,
            ModeArg::Fuzzy => SearchMode::Fuzzy,
            ModeArg::Fulltext => SearchMode::FullText,
            ModeArg::Hybrid => SearchMode::Hybrid,
        }
    }
}

#[derive(Args)]
pub struct SearchArgs {
    /// Search query. The text can start with a hyphen.
    // allow_hyphen_values: a query such as "-MP3" is text. A known flag (for example
    // --tag) is still a flag.
    #[arg(allow_hyphen_values = true)]
    pub query: Option<String>,

    /// Search all projects
    #[arg(long)]
    pub all_projects: bool,

    /// Enable fuzzy search (the same as --mode fuzzy)
    #[arg(long)]
    pub fuzzy: bool,

    /// Fuzzy threshold (0.0-1.0)
    #[arg(long, default_value = "0.3")]
    pub threshold: f32,

    /// Filter by entity type
    #[arg(short = 't', long)]
    pub r#type: Option<String>,

    /// Filter by tag (can be used multiple times)
    #[arg(long)]
    pub tag: Vec<String>,

    /// Search mode. hybrid: the full-text hits in rank order, then the other exact matches
    /// [default: hybrid; exact for a daemon that is older than 0.3.0]
    // The default of the CLI is hybrid. `SearchMode::default()` in parsnip-core stays
    // exact, because MCP clients that send no mode must get the results that they got.
    // An `Option`, so that the command knows if the user gave the flag.
    #[arg(long, value_enum)]
    pub mode: Option<ModeArg>,

    /// Limit results
    #[arg(short, long, default_value = "100")]
    pub limit: usize,

    /// Include relations in output
    #[arg(long)]
    pub include_relations: bool,
}

pub async fn run(args: &SearchArgs, cli: &Cli, ctx: &AppContext) -> anyhow::Result<()> {
    let scope = if args.all_projects {
        "all projects"
    } else {
        &cli.project
    };

    // The limits of the query text, the same as the search function applies: whitespace
    // at the two ends is removed, a text of only whitespace is no query, and a long text
    // is cut. They apply here also, so that the request to a daemon has the text after
    // the limits and so that the user gets a note about a cut.
    let query_text: Option<String> = args.query.as_deref().and_then(|text| {
        let limited = parsnip_search::limit_query_text(text);
        if limited.was_cut() {
            tracing::info!(
                cut_chars = limited.cut_chars,
                cut_words = limited.cut_words,
                "the query is longer than the limit"
            );
            crate::out::errln!(
                "The query is longer than the limit ({} characters, {} words). This search \
                 uses only the first part of it.",
                parsnip_search::MAX_QUERY_CHARS,
                parsnip_search::MAX_QUERY_TERMS
            );
        }
        limited.text
    });

    // Build search query. A search needs a query text, a tag or a type. With a tag or a
    // type and no text, the result is the entities that pass the filters.
    let mut query = if let Some(ref q) = query_text {
        SearchQuery::new(q)
    } else if !args.tag.is_empty() || args.r#type.is_some() {
        SearchQuery::empty()
    } else {
        return Err(refused("Please provide a search query, --tag or --type"));
    };

    // Apply filters
    if let Some(ref t) = args.r#type {
        query = query.with_entity_type(t);
    }
    for tag in &args.tag {
        query = query.with_tag(tag);
    }

    // Set search mode
    query = query.with_mode(match args.mode {
        Some(mode) => mode.into(),
        None => default_mode(args, ctx),
    });

    if args.fuzzy {
        query = query
            .with_mode(SearchMode::Fuzzy)
            .with_fuzzy_threshold(args.threshold);
    }

    // The engines stop at the page size of the query, and its default is 100. Without
    // this line `--limit 150` gave 100 results at most.
    let limit = effective_limit(args.limit);
    query = query.with_pagination(0, limit);

    // Set project scope. One lookup gives the project id for the query and for the local
    // path below. The lookup does not create the project.
    let project_id = if args.all_projects {
        query = query.in_all_projects();
        None
    } else {
        match project_for_list(ctx, &cli.project).await? {
            Some(project_id) => {
                query = query.in_project(project_id.clone());
                Some(project_id)
            }
            // A project that does not exist has no results.
            None => return render_results(&[], args, cli, ctx, scope, query_text.as_deref()).await,
        }
    };

    // In remote mode the daemon runs the search. Pulling the whole entity set across the
    // network per query would be wasteful, and full-text cannot work client-side at all
    // because the index belongs to whoever owns the data.
    #[cfg(feature = "remote")]
    if let Some(remote) = &ctx.remote {
        let results = remote.search(&query, Some(args.limit)).await?;
        return render_results(&results, args, cli, ctx, scope, query_text.as_deref()).await;
    }

    // Get entities to search
    let entities = match &project_id {
        Some(project_id) => ctx.storage.get_all_entities(project_id).await?,
        None => ctx.storage.get_all_entities_all_projects().await?,
    };

    // One function has the mode switch. The daemon and the MCP server call the same
    // function, so a local search and a remote search give the same results.
    let results = parsnip_search::run_search(&query, &entities).await?;

    render_results(&results, args, cli, ctx, scope, query_text.as_deref()).await
}

/// The page size for `--limit`. The library has a maximum page size; a larger limit is
/// cut to it, with a note on stderr.
fn effective_limit(requested: usize) -> usize {
    use parsnip_core::query::MAX_PAGE_SIZE;
    if requested > MAX_PAGE_SIZE {
        tracing::info!("--limit {requested} is above the maximum {MAX_PAGE_SIZE}");
        crate::out::errln!(
            "The maximum of --limit is {MAX_PAGE_SIZE}. This search uses --limit {MAX_PAGE_SIZE}."
        );
        return MAX_PAGE_SIZE;
    }
    requested.max(1)
}

/// The mode of a search with no `--mode`: `hybrid`.
///
/// The exception is a daemon that is older than this client (no `search/v2` in its
/// capabilities). Its `hybrid` is the full-text search of 0.2.0: a part of a word gives no
/// result, and some query texts are errors. For such a daemon the default is `exact`, as
/// it was in 0.2.0, with one note on stderr.
fn default_mode(args: &SearchArgs, ctx: &AppContext) -> SearchMode {
    #[cfg(feature = "remote")]
    if let Some(remote) = &ctx.remote {
        use parsnip_storage::remote::client::CAPABILITY_SEARCH_V2;
        // `--fuzzy` selects the mode after this function, so there is no note for it.
        if !remote.has_capability(CAPABILITY_SEARCH_V2) {
            if !args.fuzzy {
                tracing::info!("the daemon has no {CAPABILITY_SEARCH_V2}: default mode exact");
                crate::out::errln!(
                    "The daemon is older than this client (it has no {CAPABILITY_SEARCH_V2}). \
                     This search uses --mode exact. Upgrade parsnip on the daemon host, or \
                     give --mode."
                );
            }
            return SearchMode::Exact;
        }
    }
    #[cfg(not(feature = "remote"))]
    let _ = (args, ctx);
    SearchMode::Hybrid
}

/// Render search results.
///
/// Shared by the local and the remote path so both produce identical output; that
/// equality is what the parity test asserts.
async fn render_results(
    results: &[parsnip_core::Entity],
    args: &SearchArgs,
    cli: &Cli,
    ctx: &AppContext,
    scope: &str,
    // The query text after the limits. The heading shows this text.
    query_text: Option<&str>,
) -> anyhow::Result<()> {
    let display_results: Vec<_> = results.iter().take(args.limit).cloned().collect();

    tracing::info!(
        "Search returned {} results in {}",
        display_results.len(),
        scope
    );

    // Pre-fetch relations once per project to avoid N+1 queries
    let all_relations: Vec<Relation> = if args.include_relations && !display_results.is_empty() {
        let project_ids: HashSet<&ProjectId> =
            display_results.iter().map(|e| &e.project_id).collect();
        let mut rels = Vec::new();
        for project_id in project_ids {
            if let Ok(r) = ctx.storage.get_all_relations(project_id).await {
                rels.extend(r);
            }
        }
        rels
    } else {
        Vec::new()
    };

    // Index relations by (project_id, entity_name) to avoid cross-project mixing
    let mut relations_by_project: HashMap<ProjectId, HashMap<&str, Vec<&Relation>>> =
        HashMap::new();
    for rel in &all_relations {
        let by_entity = relations_by_project
            .entry(rel.project_id.clone())
            .or_default();
        by_entity
            .entry(rel.from_name.as_str())
            .or_default()
            .push(rel);
        by_entity.entry(rel.to_name.as_str()).or_default().push(rel);
    }

    // The project names for a search in all projects: one call for all results. A search
    // in one project knows its name already.
    let project_names: HashMap<ProjectId, String> =
        if args.all_projects && !display_results.is_empty() {
            ctx.storage
                .get_all_projects()
                .await?
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect()
        } else {
            HashMap::new()
        };
    // An entity can have a project id that no project has (an old database can have such
    // rows). Then the result shows the id, and one log line gives the number of them.
    let unknown_projects = display_results
        .iter()
        .filter(|e| args.all_projects && !project_names.contains_key(&e.project_id))
        .count();
    if unknown_projects > 0 {
        tracing::warn!(
            "{} results have a project id that no project has. The output shows the id.",
            unknown_projects
        );
    }
    let project_of = |entity: &parsnip_core::Entity| -> String {
        if !args.all_projects {
            return cli.project.clone();
        }
        project_names
            .get(&entity.project_id)
            .cloned()
            .unwrap_or_else(|| entity.project_id.to_string())
    };

    let view = SearchView {
        query: query_text.map(str::to_string),
        tags: args.tag.clone(),
        entity_type: args.r#type.clone(),
        scope: scope.to_string(),
        show_project: args.all_projects,
        results: display_results
            .iter()
            .map(|entity| {
                let relations = relations_by_project
                    .get(&entity.project_id)
                    .and_then(|by_entity| by_entity.get(entity.name.as_str()))
                    .map(|rels| {
                        rels.iter()
                            .map(|rel| {
                                if rel.from_name == entity.name {
                                    SearchHitRelation {
                                        direction: "->",
                                        other: rel.to_name.clone(),
                                        relation_type: rel.relation_type.clone(),
                                    }
                                } else {
                                    SearchHitRelation {
                                        direction: "<-",
                                        other: rel.from_name.clone(),
                                        relation_type: rel.relation_type.clone(),
                                    }
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                SearchHit {
                    name: entity.name.clone(),
                    entity_type: entity.entity_type.0.clone(),
                    tags: entity.tags.clone(),
                    project: project_of(entity),
                    relations,
                }
            })
            .collect(),
    };

    emit(&view, cli.format)?;

    Ok(())
}
