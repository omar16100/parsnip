//! The "not found" and "refused" results of the commands.
//!
//! The message stays on stdout, because agents frequently hide stderr and because tools
//! match its text. The process exit code is 1, so that a shell chain (`a && b`) stops.

use parsnip_core::{Entity, ProjectId};

use crate::exit::{SilentExit, EXIT_REFUSED};
use crate::out::{errln, outln};
use crate::view::{emit, MutationView, OutputFormat};
use crate::AppContext;

/// Report that an entity is not in the project. Return the error that ends the command.
///
/// `label` is the start of the message: `Entity`, `Source entity` or `Target entity`.
/// When other projects have an entity with this name, a second line names them.
pub async fn entity_not_found(
    ctx: &AppContext,
    project: &str,
    label: &str,
    name: &str,
) -> anyhow::Error {
    tracing::info!("{label} '{name}' not found in project '{project}'");
    // The exit code is 1 also when the message cannot be written. A reader that closed
    // the pipe (`parsnip entity get x | true`) does not make "not found" a success.
    if let Err(error) = print_entity_not_found(ctx, project, label, name).await {
        tracing::debug!("could not write the \"not found\" message: {error}");
    }
    SilentExit(EXIT_REFUSED).into()
}

async fn print_entity_not_found(
    ctx: &AppContext,
    project: &str,
    label: &str,
    name: &str,
) -> std::io::Result<()> {
    outln!("{label} '{name}' not found in project '{project}'")?;

    match projects_with_entity(ctx, name, project).await {
        Ok(projects) => {
            if let Some(hint) = project_hint(&projects) {
                outln!("{hint}")?;
            }
        }
        // The hint is an aid only. Its failure must not hide the "not found" result.
        Err(error) => tracing::warn!("Could not look for '{name}' in other projects: {error}"),
    }
    Ok(())
}

/// Find the project of a command that only lists: `search`, `entity list` and
/// `relation list`. The lookup does not create the project.
///
/// `None` means that the project does not exist. Then stderr has a note, and the caller
/// prints its usual empty result with exit code 0.
pub async fn project_for_list(
    ctx: &AppContext,
    project: &str,
) -> anyhow::Result<Option<ProjectId>> {
    let found = ctx.find_project_id(project).await?;
    if found.is_none() {
        note_missing_project(project);
    }
    Ok(found)
}

/// Find the project of a command that needs an entity. The lookup does not create the
/// project.
///
/// When the project does not exist, the entity is not there: the error is the "not found"
/// result for the entity, and stderr has a note about the project.
pub async fn project_for_entity(
    ctx: &AppContext,
    project: &str,
    label: &str,
    name: &str,
) -> anyhow::Result<ProjectId> {
    match ctx.find_project_id(project).await? {
        Some(project_id) => Ok(project_id),
        None => {
            note_missing_project(project);
            Err(entity_not_found(ctx, project, label, name).await)
        }
    }
}

/// Tell the user on stderr that the project does not exist.
pub fn note_missing_project(project: &str) {
    tracing::info!("Project '{project}' does not exist");
    errln!("Project '{project}' does not exist.");
}

/// Report a result that has one message line: a project that is not found, or a change
/// that the command refuses. Return the error that ends the command with exit code 1.
pub fn refused(message: &str) -> anyhow::Error {
    tracing::info!("{message}");
    // The exit code is 1 also when the message cannot be written (a closed pipe).
    if let Err(error) = outln!("{message}") {
        tracing::debug!("could not write the message: {error}");
    }
    SilentExit(EXIT_REFUSED).into()
}

/// Report a refusal through the view layer, so that `--format json` gives JSON and not a
/// line of plain text. Return the error that ends the command with exit code 1.
///
/// As in [`refused`], the exit code is 1 also when the message cannot be written.
pub fn refused_as_view(message: &str, format: OutputFormat) -> anyhow::Error {
    tracing::info!("{message}");
    if let Err(error) = emit(&MutationView::new(message), format) {
        tracing::debug!("could not write the message: {error}");
    }
    SilentExit(EXIT_REFUSED).into()
}

/// The hint line for the projects that have the entity. `None` when there is no project.
fn project_hint(projects: &[String]) -> Option<String> {
    match projects {
        [] => None,
        [one] => Some(format!("Found in project: {one} (use -p {one})")),
        many => Some(format!(
            "Found in projects: {} (use -p NAME)",
            many.join(", ")
        )),
    }
}

/// Give the sorted names of the other projects that have an entity with this exact name.
///
/// The cost is two storage calls: one search for the name in all projects, then one list
/// of the projects. There is no call for each project.
async fn projects_with_entity(
    ctx: &AppContext,
    name: &str,
    current_project: &str,
) -> anyhow::Result<Vec<String>> {
    let matches = entities_with_name(ctx, name).await?;
    if matches.is_empty() {
        return Ok(Vec::new());
    }

    let projects = ctx.storage.get_all_projects().await?;
    let mut names: Vec<String> = projects
        .iter()
        .filter(|p| p.name != current_project && matches.iter().any(|e| e.project_id == p.id))
        .map(|p| p.name.clone())
        .collect();
    names.sort();
    names.dedup();
    tracing::debug!(
        entity = name,
        ?names,
        "other projects with this entity name"
    );
    Ok(names)
}

/// Find the entities in all projects that have this exact name.
async fn entities_with_name(ctx: &AppContext, name: &str) -> anyhow::Result<Vec<Entity>> {
    // In remote mode the daemon does the search. The client does not get all entities.
    #[cfg(feature = "remote")]
    if let Some(remote) = &ctx.remote {
        use parsnip_core::query::MAX_PAGE_SIZE;
        use parsnip_core::{SearchMode, SearchQuery};

        // The exact engine matches a part of the text, so the client keeps only the
        // entities that have the full name.
        let query = SearchQuery::new(name)
            .with_mode(SearchMode::Exact)
            .in_all_projects()
            .with_pagination(0, MAX_PAGE_SIZE);
        let hits = remote.search(&query, None).await?;
        return Ok(hits.into_iter().filter(|e| e.name == name).collect());
    }

    let all = ctx.storage.get_all_entities_all_projects().await?;
    Ok(all.into_iter().filter(|e| e.name == name).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_project_gives_no_hint() {
        assert_eq!(project_hint(&[]), None);
    }

    #[test]
    fn one_project_gives_the_flag_to_use() {
        assert_eq!(
            project_hint(&["work".to_string()]).as_deref(),
            Some("Found in project: work (use -p work)")
        );
    }

    #[test]
    fn two_projects_give_a_list() {
        assert_eq!(
            project_hint(&["home".to_string(), "work".to_string()]).as_deref(),
            Some("Found in projects: home, work (use -p NAME)")
        );
    }
}
