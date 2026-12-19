//! Relation commands

use std::collections::HashMap;

use clap::{Args, Subcommand};

use crate::commands::not_found::{
    entity_not_found, note_missing_project, project_for_entity, project_for_list, refused,
};
use crate::view::{
    emit, FindPathView, MutationView, PathView, RelationListView, RelationRow, TraversalView,
};
use crate::{AppContext, Cli};
use parsnip_core::{Direction, Relation, TraversalEngine, TraversalQuery};

#[derive(Args)]
pub struct RelationArgs {
    #[command(subcommand)]
    pub command: RelationCommands,
}

#[derive(Subcommand)]
pub enum RelationCommands {
    /// Add a new relation
    Add {
        /// Source entity
        from: String,
        /// Target entity
        to: String,
        /// Relation type
        #[arg(short = 't', long)]
        r#type: String,
        /// Relation weight
        #[arg(short, long)]
        weight: Option<f64>,
    },
    /// List relations
    List {
        /// Filter by source entity
        #[arg(long)]
        from: Option<String>,
        /// Filter by target entity
        #[arg(long)]
        to: Option<String>,
        /// Filter by type
        #[arg(short = 't', long)]
        r#type: Option<String>,
    },
    /// Delete a relation
    Delete {
        /// Source entity
        from: String,
        /// Target entity
        to: String,
        /// Relation type
        #[arg(short = 't', long)]
        r#type: String,
    },
    /// Traverse graph from an entity
    Traverse {
        /// Starting entity
        start: String,
        /// Traversal depth
        // No short form: -d is taken by the global --data-dir.
        #[arg(long, default_value = "2")]
        depth: u32,
        /// Direction: outgoing, incoming, both
        #[arg(long, default_value = "both")]
        direction: String,
        /// Filter by relation types (comma-separated)
        #[arg(short = 'r', long)]
        relation_types: Option<String>,
        /// Filter by entity types (comma-separated)
        #[arg(short = 'e', long)]
        entity_types: Option<String>,
    },
    /// Find path between two entities
    FindPath {
        /// Starting entity
        from: String,
        /// Target entity
        to: String,
        /// Use weighted shortest path (Dijkstra)
        #[arg(long)]
        weighted: bool,
        /// Filter by relation types (comma-separated)
        #[arg(short = 'r', long)]
        relation_types: Option<String>,
        /// Filter by entity types (comma-separated)
        #[arg(short = 'e', long)]
        entity_types: Option<String>,
        /// Maximum search depth
        #[arg(long, default_value = "10")]
        max_depth: u32,
    },
}

pub async fn run(args: &RelationArgs, cli: &Cli, ctx: &AppContext) -> anyhow::Result<()> {
    tracing::debug!("Running relation command for project: {}", cli.project);

    match &args.command {
        RelationCommands::Add {
            from,
            to,
            r#type,
            weight,
        } => {
            let project_id = project_for_entity(ctx, &cli.project, "Source entity", from).await?;

            // Check if both entities exist
            if ctx.storage.get_entity(from, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Source entity", from).await);
            }
            if ctx.storage.get_entity(to, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Target entity", to).await);
            }

            let mut relation = Relation::from_names(project_id, from, to, r#type);
            if let Some(w) = weight {
                relation = relation.with_weight(*w);
            }

            ctx.storage.save_relation(&relation).await?;
            tracing::info!("Created relation: {} -[{}]-> {}", from, r#type, to);

            let details = weight
                .map(|w| vec![format!("  weight: {}", w)])
                .unwrap_or_default();
            emit(
                &MutationView::with_details(
                    format!("Created relation: {} -[{}]-> {}", from, r#type, to),
                    details,
                ),
                cli.format,
            )?;
        }
        RelationCommands::List { from, to, r#type } => {
            // A project that does not exist has no relations. The list does not create it.
            let relations = match project_for_list(ctx, &cli.project).await? {
                Some(project_id) => ctx.storage.get_all_relations(&project_id).await?,
                None => Vec::new(),
            };

            let filtered: Vec<_> = relations
                .into_iter()
                .filter(|r| {
                    if let Some(f) = from {
                        if r.from_name != *f {
                            return false;
                        }
                    }
                    if let Some(t) = to {
                        if r.to_name != *t {
                            return false;
                        }
                    }
                    if let Some(rt) = r#type {
                        if r.relation_type.to_lowercase() != rt.to_lowercase() {
                            return false;
                        }
                    }
                    true
                })
                .collect();

            tracing::info!("Found {} relations", filtered.len());

            let view = RelationListView {
                project: cli.project.clone(),
                relations: filtered
                    .iter()
                    .map(|r| RelationRow {
                        from: r.from_name.clone(),
                        to: r.to_name.clone(),
                        relation_type: r.relation_type.clone(),
                        weight: r.weight,
                    })
                    .collect(),
            };
            emit(&view, cli.format)?;
        }
        RelationCommands::Delete { from, to, r#type } => {
            let relation_not_found = || {
                refused(&format!(
                    "Relation '{} -[{}]-> {}' not found in project '{}'",
                    from, r#type, to, cli.project
                ))
            };
            let Some(project_id) = ctx.find_project_id(&cli.project).await? else {
                note_missing_project(&cli.project);
                return Err(relation_not_found());
            };

            // The storage backends delete a relation that is not there with no error, so
            // the command looks for it first. One call gives the relations of the source.
            let exists = ctx
                .storage
                .get_relations_for_entity(from, &project_id)
                .await?
                .iter()
                .any(|r| r.from_name == *from && r.to_name == *to && r.relation_type == *r#type);
            if !exists {
                return Err(relation_not_found());
            }

            ctx.storage
                .delete_relation(from, to, r#type, &project_id)
                .await?;
            tracing::info!("Deleted relation: {} -[{}]-> {}", from, r#type, to);
            emit(
                &MutationView::new(format!("Deleted relation: {} -[{}]-> {}", from, r#type, to)),
                cli.format,
            )?;
        }
        RelationCommands::Traverse {
            start,
            depth,
            direction,
            relation_types,
            entity_types,
        } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", start).await?;

            // Check if starting entity exists
            if ctx.storage.get_entity(start, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Entity", start).await);
            }

            // Parse direction
            let dir = match direction.as_str() {
                "outgoing" => Direction::Outgoing,
                "incoming" => Direction::Incoming,
                _ => Direction::Both,
            };

            // Build query
            let mut query = TraversalQuery::new(start)
                .with_depth(*depth)
                .with_direction(dir);

            if let Some(ref rtypes) = relation_types {
                let types: Vec<String> = rtypes.split(',').map(|s| s.trim().to_string()).collect();
                query = query.filter_relation_types(types);
            }

            if let Some(ref etypes) = entity_types {
                let types: Vec<String> = etypes.split(',').map(|s| s.trim().to_string()).collect();
                query = query.filter_entity_types(types);
            }

            // Load data
            let entities: HashMap<String, _> = ctx
                .storage
                .get_all_entities(&project_id)
                .await?
                .into_iter()
                .map(|e| (e.name.clone(), e))
                .collect();
            let relations = ctx.storage.get_all_relations(&project_id).await?;

            tracing::info!(
                "Traversing from {} (depth: {}, direction: {})",
                start,
                depth,
                direction
            );

            // Execute traversal
            let result = TraversalEngine::execute(&query, &entities, &relations);

            // Sorted: the traversal returns visited entities in hash order, so two runs
            // over identical data printed different orderings.
            let mut visited = result.visited_entities.clone();
            visited.sort();

            let view = TraversalView {
                start: start.clone(),
                depth: *depth,
                direction: direction.clone(),
                nodes_visited: result.stats.nodes_visited,
                edges_traversed: result.stats.edges_traversed,
                entities: visited,
                relations: result
                    .relations
                    .iter()
                    .map(|r| RelationRow {
                        from: r.from_name.clone(),
                        to: r.to_name.clone(),
                        relation_type: r.relation_type.clone(),
                        weight: r.weight,
                    })
                    .collect(),
            };
            emit(&view, cli.format)?;
        }
        RelationCommands::FindPath {
            from,
            to,
            weighted,
            relation_types,
            entity_types,
            max_depth,
        } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", from).await?;

            // Check if both entities exist
            if ctx.storage.get_entity(from, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Entity", from).await);
            }
            if ctx.storage.get_entity(to, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Entity", to).await);
            }

            // Build query
            let mut query = TraversalQuery::new(from)
                .find_path_to(to)
                .with_depth(*max_depth);

            if *weighted {
                query = query.weighted();
            }

            if let Some(ref rtypes) = relation_types {
                let types: Vec<String> = rtypes.split(',').map(|s| s.trim().to_string()).collect();
                query = query.filter_relation_types(types);
            }

            if let Some(ref etypes) = entity_types {
                let types: Vec<String> = etypes.split(',').map(|s| s.trim().to_string()).collect();
                query = query.filter_entity_types(types);
            }

            // Load data
            let entities: HashMap<String, _> = ctx
                .storage
                .get_all_entities(&project_id)
                .await?
                .into_iter()
                .map(|e| (e.name.clone(), e))
                .collect();
            let relations = ctx.storage.get_all_relations(&project_id).await?;

            tracing::info!(
                "Finding path from {} to {} (weighted: {}, max_depth: {})",
                from,
                to,
                weighted,
                max_depth
            );

            // Execute path finding
            let result = TraversalEngine::execute(&query, &entities, &relations);

            let view = FindPathView {
                from: from.clone(),
                to: to.clone(),
                algorithm: if *weighted { "Dijkstra" } else { "BFS" },
                nodes_visited: result.stats.nodes_visited,
                edges_traversed: result.stats.edges_traversed,
                paths: result
                    .paths
                    .iter()
                    .map(|p| PathView {
                        nodes: p.nodes.clone(),
                        edges: p
                            .edges
                            .iter()
                            .map(|e| RelationRow {
                                from: e.from.clone(),
                                to: e.to.clone(),
                                relation_type: e.relation_type.clone(),
                                weight: e.weight,
                            })
                            .collect(),
                        total_weight: p.total_weight,
                        length: p.length,
                    })
                    .collect(),
            };
            emit(&view, cli.format)?;
        }
    }

    Ok(())
}
