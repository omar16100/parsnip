//! Project commands

use clap::{Args, Subcommand};

use crate::commands::not_found::{refused, refused_as_view};
use crate::view::{emit, CountRow, MutationView, ProjectListView, ProjectRow, ProjectStatsView};
use crate::{AppContext, Cli};

#[derive(Args)]
pub struct ProjectArgs {
    #[command(subcommand)]
    pub command: ProjectCommands,
}

#[derive(Subcommand)]
pub enum ProjectCommands {
    /// List all projects
    List,
    /// Create a new project
    Create {
        /// Project name. Not empty, and no whitespace at the start or the end
        name: String,
        /// Project description
        // No short form: -d is taken by the global --data-dir.
        #[arg(long)]
        description: Option<String>,
    },
    /// Has no effect in this version: give -p NAME on each command
    Use {
        /// Project name
        name: String,
    },
    /// Delete a project
    Delete {
        /// Project name
        name: String,
        /// Force deletion without confirmation
        // No short form: -f is taken by the global --format.
        #[arg(long)]
        force: bool,
    },
    /// Show project statistics
    Stats {
        /// Project name (default: current project)
        name: Option<String>,
    },
}

pub async fn run(args: &ProjectArgs, cli: &Cli, ctx: &AppContext) -> anyhow::Result<()> {
    tracing::debug!("Running project command");

    match &args.command {
        ProjectCommands::List => {
            let projects = ctx.storage.get_all_projects().await?;
            tracing::info!("Found {} projects", projects.len());

            let view = ProjectListView {
                projects: projects
                    .iter()
                    .map(|p| ProjectRow {
                        name: p.name.clone(),
                        description: p.description.clone(),
                        current: p.name == cli.project,
                    })
                    .collect(),
            };
            emit(&view, cli.format)?;
        }
        ProjectCommands::Create { name, description } => {
            // Check if project already exists
            // Nothing is created or changed, so this is a refusal with exit code 1, as
            // `entity add` of an entity that exists. The message goes through the view,
            // so that `--format json` gives JSON.
            if ctx.storage.get_project(name).await?.is_some() {
                return Err(refused_as_view(
                    &format!("Project '{}' already exists", name),
                    cli.format,
                ));
            }

            // Created through the atomic path rather than minting an id here: if another
            // client created the same name in the meantime, reuse its id instead of
            // rebinding the name and orphaning that client's entities.
            let mut project = ctx.project_for_create(name).await?;
            if let Some(desc) = description {
                if project.description.is_none() {
                    project = project.with_description(desc);
                    ctx.storage.save_project(&project).await?;
                }
            }
            tracing::info!("Created project: {}", name);

            let details = description
                .as_ref()
                .map(|d| vec![format!("  description: {}", d)])
                .unwrap_or_default();
            emit(
                &MutationView::with_details(format!("Created project: {}", name), details),
                cli.format,
            )?;
        }
        ProjectCommands::Use { name } => {
            // Check if project exists
            if ctx.storage.get_project(name).await?.is_none() {
                return Err(refused(&format!(
                    "Project '{}' not found. Create it with 'parsnip project create {}'",
                    name, name
                )));
            }

            // No command reads `default_project` from the config file: `--project` has a
            // default value, so the CLI cannot tell "no flag" from `-p default`. The
            // command printed "Default project set to" and changed nothing for the
            // commands after it. It now says so, writes nothing and gives exit code 1.
            return Err(refused(&format!(
                "'parsnip project use' has no effect in this version: no command reads a \
                 default project. Give -p {} on each command.",
                name
            )));
        }
        ProjectCommands::Delete { name, force } => {
            // Check if project exists
            let project = match ctx.storage.get_project(name).await? {
                Some(p) => p,
                None => {
                    return Err(refused(&format!("Project '{}' not found", name)));
                }
            };

            // Get entity count for warning
            let entity_count = ctx.storage.get_all_entities(&project.id).await?.len();
            let relation_count = ctx.storage.get_all_relations(&project.id).await?.len();

            // Nothing is deleted with no --force, so the exit code is 1. The two lines are
            // one refusal: as two writes, a reader that closed the pipe ended the command
            // with exit code 0 at the first line.
            if !force {
                return Err(refused(&format!(
                    "Project '{}' has {} entities and {} relations\nUse --force to confirm deletion",
                    name, entity_count, relation_count
                )));
            }

            ctx.storage.delete_project(name).await?;
            tracing::info!(
                "Deleted project: {} ({} entities, {} relations)",
                name,
                entity_count,
                relation_count
            );
            emit(
                &MutationView::new(format!(
                    "Deleted project: {} ({} entities, {} relations)",
                    name, entity_count, relation_count
                )),
                cli.format,
            )?;
        }
        ProjectCommands::Stats { name } => {
            let project_name = name.as_deref().unwrap_or(&cli.project);

            let project = match ctx.storage.get_project(project_name).await? {
                Some(p) => p,
                None => {
                    return Err(refused(&format!("Project '{}' not found", project_name)));
                }
            };

            let entities = ctx.storage.get_all_entities(&project.id).await?;
            let relations = ctx.storage.get_all_relations(&project.id).await?;

            // Count entities by type
            let mut type_counts: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            let mut total_observations = 0;
            let mut total_tags = 0;

            for entity in &entities {
                *type_counts.entry(entity.entity_type.0.clone()).or_insert(0) += 1;
                total_observations += entity.observations.len();
                total_tags += entity.tags.len();
            }

            // Count relations by type
            let mut rel_type_counts: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            for relation in &relations {
                *rel_type_counts
                    .entry(relation.relation_type.clone())
                    .or_insert(0) += 1;
            }

            tracing::info!("Stats for project: {}", project_name);

            // Sorted: these came out of HashMaps, so two runs over identical data
            // printed the breakdown lines in different orders.
            let to_sorted_rows = |counts: std::collections::HashMap<String, usize>| {
                let mut rows: Vec<CountRow> = counts
                    .into_iter()
                    .map(|(name, count)| CountRow { name, count })
                    .collect();
                rows.sort_by(|a, b| a.name.cmp(&b.name));
                rows
            };

            let view = ProjectStatsView {
                project: project_name.to_string(),
                description: project.description.clone(),
                created_at: project.created_at.to_string(),
                entity_count: entities.len(),
                entities_by_type: to_sorted_rows(type_counts),
                observation_count: total_observations,
                tag_count: total_tags,
                relation_count: relations.len(),
                relations_by_type: to_sorted_rows(rel_type_counts),
            };
            emit(&view, cli.format)?;
        }
    }

    Ok(())
}
