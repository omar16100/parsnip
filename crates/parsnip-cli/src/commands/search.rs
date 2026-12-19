//! Search commands

use std::collections::{HashMap, HashSet};

use clap::Args;

use crate::view::{emit, SearchHit, SearchHitRelation, SearchView};
use crate::{AppContext, Cli};
use parsnip_core::{ProjectId, Relation, SearchMode, SearchQuery};
use parsnip_search::{ExactSearchEngine, FuzzySearchEngine, SearchEngine};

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

    /// Enable fuzzy search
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

    /// Search mode: exact, fuzzy, fulltext, hybrid
    #[arg(long, default_value = "exact")]
    pub mode: String,

    /// Limit results
    #[arg(short, long, default_value = "100")]
    pub limit: usize,

    /// Include relations in output
    #[arg(long)]
    pub include_relations: bool,
}

/// Delegates to [`AppContext::project_id`], which is atomic in remote mode.
async fn get_project_id(project_name: &str, ctx: &AppContext) -> anyhow::Result<ProjectId> {
    ctx.project_id(project_name).await
}

pub async fn run(args: &SearchArgs, cli: &Cli, ctx: &AppContext) -> anyhow::Result<()> {
    let scope = if args.all_projects {
        "all projects"
    } else {
        &cli.project
    };

    // Build search query
    let mut query = if let Some(ref q) = args.query {
        SearchQuery::new(q)
    } else if !args.tag.is_empty() {
        SearchQuery::empty()
    } else {
        println!("Please provide a search query or tags");
        return Ok(());
    };

    // Apply filters
    if let Some(ref t) = args.r#type {
        query = query.with_entity_type(t);
    }
    for tag in &args.tag {
        query = query.with_tag(tag);
    }

    // Set search mode
    let mode = match args.mode.as_str() {
        "fuzzy" => SearchMode::Fuzzy,
        "fulltext" => SearchMode::FullText,
        "hybrid" => SearchMode::Hybrid,
        _ => SearchMode::Exact,
    };
    query = query.with_mode(mode);

    if args.fuzzy {
        query = query
            .with_mode(SearchMode::Fuzzy)
            .with_fuzzy_threshold(args.threshold);
    }

    // Set project scope
    if args.all_projects {
        query = query.in_all_projects();
    } else {
        let project_id = get_project_id(&cli.project, ctx).await?;
        query = query.in_project(project_id);
    }

    // In remote mode the daemon runs the search. Pulling the whole entity set across the
    // network per query would be wasteful, and full-text cannot work client-side at all
    // because the index belongs to whoever owns the data.
    #[cfg(feature = "remote")]
    if let Some(remote) = &ctx.remote {
        let results = remote.search(&query, Some(args.limit)).await?;
        return render_results(&results, args, cli, ctx, scope).await;
    }

    // Get entities to search
    let entities = if args.all_projects {
        ctx.storage.get_all_entities_all_projects().await?
    } else {
        let project_id = get_project_id(&cli.project, ctx).await?;
        ctx.storage.get_all_entities(&project_id).await?
    };

    // Perform search based on mode
    let results = match query.mode {
        SearchMode::Fuzzy => {
            let search_engine = FuzzySearchEngine::new();
            search_engine.search(&query, &entities).await?
        }
        #[cfg(feature = "fulltext")]
        SearchMode::FullText | SearchMode::Hybrid => {
            // Built per query against the entities just fetched, rather than reusing an
            // on-disk index. The on-disk copy took tantivy's writer lock on every CLI
            // invocation, including ones that never search, and it cannot exist at all in
            // remote mode where the daemon owns the data.
            //
            // Results are unchanged: the on-disk index rebuilt itself whenever the reader
            // saw no documents, and hits are filtered against `entities` either way.
            // Cost is a full reindex per query, O(corpus). Fine at this scale, and the
            // MCP server has always worked this way.
            use parsnip_search::SearchEngine;
            match parsnip_search::FullTextSearchEngine::in_memory() {
                Ok(engine) => engine.search(&query, &entities).await?,
                Err(e) => {
                    tracing::warn!("Full-text search unavailable ({e}), falling back to exact");
                    ExactSearchEngine::new().search(&query, &entities).await?
                }
            }
        }
        #[cfg(not(feature = "fulltext"))]
        SearchMode::FullText | SearchMode::Hybrid => {
            tracing::warn!("Full-text search not enabled, falling back to exact search");
            let search_engine = ExactSearchEngine::new();
            search_engine.search(&query, &entities).await?
        }
        _ => {
            let search_engine = ExactSearchEngine::new();
            search_engine.search(&query, &entities).await?
        }
    };

    render_results(&results, args, cli, ctx, scope).await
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

    let view = SearchView {
        query: args.query.clone(),
        tags: args.tag.clone(),
        scope: scope.to_string(),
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
                    relations,
                }
            })
            .collect(),
    };

    emit(&view, cli.format)?;

    Ok(())
}
