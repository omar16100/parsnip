//! Entity commands

use clap::{Args, Subcommand};

use crate::commands::not_found::{entity_not_found, project_for_entity, project_for_list, refused};
use crate::out::{errln, outln};
use crate::view::{
    emit, EntityDetailView, EntityListView, EntityRow, MutationView, ObservationRow,
};
use crate::{AppContext, Cli};
use parsnip_core::{Entity, ProjectId};

#[derive(Args)]
pub struct EntityArgs {
    #[command(subcommand)]
    pub command: EntityCommands,
}

#[derive(Subcommand)]
pub enum EntityCommands {
    /// Add a new entity. Use `entity observe` to add to an entity that exists
    Add {
        /// Entity name
        name: String,
        /// Entity type
        #[arg(short = 't', long)]
        r#type: String,
        /// Observations about the entity. The text can start with a hyphen.
        // allow_hyphen_values: an observation such as "--seat 12A is taken" is text, not
        // a flag. It applies to the one value after each -o.
        #[arg(short, long, allow_hyphen_values = true)]
        obs: Vec<String>,
        /// Tags for the entity
        #[arg(long)]
        tag: Vec<String>,
        /// Replace the entity when an entity with this name is in the project.
        /// Without this flag the command changes nothing and gives exit code 1.
        #[arg(long)]
        replace: bool,
    },
    /// List entities
    List {
        /// Filter by type
        #[arg(short = 't', long)]
        r#type: Option<String>,
        /// Filter by tag
        #[arg(long)]
        tag: Option<String>,
        /// Limit results
        #[arg(short, long, default_value = "100")]
        limit: usize,
    },
    /// Get entity details
    Get {
        /// Entity name
        name: String,
    },
    /// Delete an entity
    Delete {
        /// Entity name
        name: String,
        /// Force deletion without confirmation
        // No short form: -f is taken by the global --format.
        #[arg(long)]
        force: bool,
    },
    /// Add observation to entity
    Observe {
        /// Entity name
        name: String,
        /// Observation content. The text can start with a hyphen.
        #[arg(allow_hyphen_values = true)]
        content: String,
    },
    /// Update an existing entity
    Update {
        /// Entity name
        name: String,
        /// Add observations. The text can start with a hyphen.
        #[arg(long = "add-obs", allow_hyphen_values = true)]
        add_obs: Vec<String>,
        /// Add tags
        #[arg(long = "add-tag")]
        add_tag: Vec<String>,
        /// Remove tags
        #[arg(long = "remove-tag")]
        remove_tag: Vec<String>,
        /// Set entity type
        #[arg(long = "set-type")]
        set_type: Option<String>,
    },
}

/// Delegates to [`AppContext::project_id`], which is atomic in remote mode.
///
/// It creates the project when it is not there, so only `entity add` uses it.
async fn get_project_id(project_name: &str, ctx: &AppContext) -> anyhow::Result<ProjectId> {
    ctx.project_id(project_name).await
}

pub async fn run(args: &EntityArgs, cli: &Cli, ctx: &AppContext) -> anyhow::Result<()> {
    tracing::debug!("Running entity command for project: {}", cli.project);

    match &args.command {
        EntityCommands::Add {
            name,
            r#type,
            obs,
            tag,
            replace,
        } => {
            let project_id = get_project_id(&cli.project, ctx).await?;

            // `save_entity` replaces an entity that has the same name. Agents called
            // `entity add` two times for one name and lost the first observations with
            // no message, so a replace needs the explicit flag.
            if !replace && ctx.storage.get_entity(name, &project_id).await?.is_some() {
                tracing::info!(
                    "Entity '{}' is in project '{}' and --replace is not set",
                    name,
                    cli.project
                );
                return Err(refused(&format!(
                    "Entity '{}' already exists in project '{}'. Use 'parsnip entity \
                     observe' to add an observation, or --replace to replace it.",
                    name, cli.project
                )));
            }

            let mut entity = Entity::new(project_id, name, r#type.as_str());
            for observation in obs {
                entity.add_observation(observation);
            }
            for t in tag {
                entity.add_tag(t);
            }

            ctx.storage.save_entity(&entity).await?;
            tracing::info!("Created entity: {} (type: {})", name, r#type);

            let mut details: Vec<String> = obs.iter().map(|o| format!("  - {}", o)).collect();
            details.extend(tag.iter().map(|t| format!("  tag: {}", t)));
            emit(
                &MutationView::with_details(
                    format!("Created entity: {} (type: {})", name, r#type),
                    details,
                ),
                cli.format,
            )?;
        }
        EntityCommands::List { r#type, tag, limit } => {
            // A project that does not exist has no entities. The list does not create it.
            let entities = match project_for_list(ctx, &cli.project).await? {
                Some(project_id) => ctx.storage.get_all_entities(&project_id).await?,
                None => Vec::new(),
            };

            let filtered: Vec<_> = entities
                .into_iter()
                .filter(|e| {
                    if let Some(t) = r#type {
                        if e.entity_type.0.to_lowercase() != t.to_lowercase() {
                            return false;
                        }
                    }
                    if let Some(t) = tag {
                        if !e
                            .tags
                            .iter()
                            .any(|et| et.to_lowercase() == t.to_lowercase())
                        {
                            return false;
                        }
                    }
                    true
                })
                .take(*limit)
                .collect();

            tracing::info!("Found {} entities", filtered.len());

            let view = EntityListView {
                project: cli.project.clone(),
                entities: filtered
                    .iter()
                    .map(|e| EntityRow {
                        name: e.name.clone(),
                        entity_type: e.entity_type.0.clone(),
                        tags: e.tags.clone(),
                    })
                    .collect(),
            };
            emit(&view, cli.format)?;
        }
        EntityCommands::Get { name } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", name).await?;

            match ctx.storage.get_entity(name, &project_id).await? {
                Some(entity) => {
                    tracing::info!("Found entity: {}", name);
                    let view = EntityDetailView {
                        name: entity.name.clone(),
                        entity_type: entity.entity_type.0.clone(),
                        project: cli.project.clone(),
                        created_at: entity.created_at.to_string(),
                        updated_at: entity.updated_at.to_string(),
                        tags: entity.tags.clone(),
                        observations: entity
                            .observations
                            .iter()
                            .map(|o| ObservationRow {
                                content: o.content.clone(),
                                created_at: o.created_at.to_string(),
                            })
                            .collect(),
                    };
                    emit(&view, cli.format)?;
                }
                None => {
                    return Err(entity_not_found(ctx, &cli.project, "Entity", name).await);
                }
            }
        }
        EntityCommands::Delete { name, force } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", name).await?;

            // The check comes before --force. The storage backends delete a name that is
            // not there with no error, so without this check the command printed
            // "Deleted entity" for an entity that was never there.
            if ctx.storage.get_entity(name, &project_id).await?.is_none() {
                return Err(entity_not_found(ctx, &cli.project, "Entity", name).await);
            }

            // Nothing is deleted with no --force, so the exit code is 1. With exit code 0
            // a script continued as if the entity was gone.
            if !force {
                return Err(refused(&format!(
                    "Use --force to confirm deletion of entity '{}'",
                    name
                )));
            }

            ctx.storage.delete_entity(name, &project_id).await?;
            tracing::info!("Deleted entity: {}", name);
            emit(
                &MutationView::new(format!("Deleted entity: {}", name)),
                cli.format,
            )?;
        }
        EntityCommands::Observe { name, content } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", name).await?;

            match ctx.storage.get_entity(name, &project_id).await? {
                Some(mut entity) => {
                    entity.add_observation(content);
                    ctx.storage.save_entity(&entity).await?;
                    tracing::info!("Added observation to entity: {}", name);
                    emit(
                        &MutationView::new(format!("Added observation to {}: {}", name, content)),
                        cli.format,
                    )?;
                }
                None => {
                    return Err(entity_not_found(ctx, &cli.project, "Entity", name).await);
                }
            }
        }
        EntityCommands::Update {
            name,
            add_obs,
            add_tag,
            remove_tag,
            set_type,
        } => {
            let project_id = project_for_entity(ctx, &cli.project, "Entity", name).await?;

            match ctx.storage.get_entity(name, &project_id).await? {
                Some(mut entity) => {
                    let mut changes = Vec::new();

                    // Add observations
                    for obs in add_obs {
                        entity.add_observation(obs);
                        changes.push(format!("added observation: {}", obs));
                    }

                    // Add tags
                    for tag in add_tag {
                        entity.add_tag(tag);
                        changes.push(format!("added tag: {}", tag));
                    }

                    // Remove tags
                    for tag in remove_tag {
                        if entity.remove_tag(tag) {
                            changes.push(format!("removed tag: {}", tag));
                        } else {
                            // On stderr: stdout has the result, which can be JSON.
                            errln!("Tag '{}' not found on entity", tag);
                        }
                    }

                    // Set type
                    if let Some(new_type) = set_type {
                        entity.entity_type = parsnip_core::EntityType::new(new_type);
                        changes.push(format!("set type: {}", new_type));
                    }

                    if changes.is_empty() {
                        outln!("No changes specified")?;
                        return Ok(());
                    }

                    ctx.storage.save_entity(&entity).await?;
                    tracing::info!("Updated entity '{}': {:?}", name, changes);

                    emit(
                        &MutationView::with_details(
                            format!("Updated entity '{}':", name),
                            changes.iter().map(|c| format!("  - {}", c)).collect(),
                        ),
                        cli.format,
                    )?;
                }
                None => {
                    return Err(entity_not_found(ctx, &cli.project, "Entity", name).await);
                }
            }
        }
    }

    Ok(())
}
