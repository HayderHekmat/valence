use super::runtime::CellRuntime;
use crate::error::UiError;
use crate::library::{
    self, ApplyTemplateReq, ApplyTemplateResp, LibraryTemplate, LibraryTemplateView,
    SaveFromEntityReq,
};
use crate::state::{AppState, load_agents, load_cell_config, load_teams, sanitize_identifier};
use axum::extract::{Path as AxumPath, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::path::Path;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/library", get(get_library).post(post_library))
        .route("/api/library/import", post(post_library_import))
        .route(
            "/api/library/from-agent/{id}",
            post(post_library_from_agent),
        )
        .route("/api/library/from-team/{id}", post(post_library_from_team))
        .route(
            "/api/library/from-routine/{id}",
            post(post_library_from_routine),
        )
        .route(
            "/api/library/from-plugin/{id}",
            post(post_library_from_plugin),
        )
        .route("/api/library/{id}", delete(delete_library_item))
        .route("/api/library/{id}/apply", post(post_library_apply))
}

async fn save_and_list(
    rt: &CellRuntime,
    cell: &Path,
    template: LibraryTemplate,
    update_id: Option<&str>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let raw_secrets = rt.raw_secret_values().await;
    library::upsert_custom_template(rt.library_path(), template, update_id, &raw_secrets)?;
    Ok(Json(library::list_library_views(cell, rt.library_path())?))
}

async fn get_library(
    State(rt): State<CellRuntime>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let cell = rt.active_cell().await;
    Ok(Json(library::list_library_views(&cell, rt.library_path())?))
}

#[derive(Debug, Deserialize)]
struct SaveLibraryReq {
    #[serde(default)]
    update_id: Option<String>,
    #[serde(flatten)]
    template: LibraryTemplate,
}

async fn post_library(
    State(rt): State<CellRuntime>,
    Json(req): Json<SaveLibraryReq>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let cell = rt.active_cell().await;
    save_and_list(&rt, &cell, req.template, req.update_id.as_deref()).await
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ImportLibraryReq {
    Wrapped { templates: Vec<LibraryTemplate> },
    List(Vec<LibraryTemplate>),
    Single(Box<LibraryTemplate>),
}

async fn post_library_import(
    State(rt): State<CellRuntime>,
    Json(req): Json<ImportLibraryReq>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let items = match req {
        ImportLibraryReq::Wrapped { templates } | ImportLibraryReq::List(templates) => templates,
        ImportLibraryReq::Single(template) => vec![*template],
    };
    let raw_secrets = rt.raw_secret_values().await;
    library::import_library_templates(rt.library_path(), items, &raw_secrets)?;
    let cell = rt.active_cell().await;
    Ok(Json(library::list_library_views(&cell, rt.library_path())?))
}

async fn post_library_from_agent(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<SaveFromEntityReq>>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let clean_id = sanitize_identifier(&id)?;
    let cell = rt.active_cell().await;
    let agent = load_agents(&cell)?
        .into_iter()
        .find(|a| a.id == clean_id)
        .ok_or_else(|| UiError::NotFound(format!("agent `{clean_id}` not found")))?;
    let opts = req.map(|Json(r)| r).unwrap_or_default();
    save_and_list(
        &rt,
        &cell,
        library::template_from_agent(&agent, &opts),
        None,
    )
    .await
}

async fn post_library_from_team(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<SaveFromEntityReq>>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let clean_id = sanitize_identifier(&id)?;
    let cell = rt.active_cell().await;
    let agents = load_agents(&cell)?;
    let team = load_teams(&cell)?
        .into_iter()
        .find(|t| t.id == clean_id)
        .ok_or_else(|| UiError::NotFound(format!("team `{clean_id}` not found")))?;
    let opts = req.map(|Json(r)| r).unwrap_or_default();
    save_and_list(
        &rt,
        &cell,
        library::template_from_team(&team, &agents, &opts),
        None,
    )
    .await
}

async fn post_library_from_routine(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<SaveFromEntityReq>>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let cell = rt.active_cell().await;
    let routine = load_cell_config(&cell)?
        .routines
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| UiError::NotFound(format!("routine `{id}` not found")))?;
    let opts = req.map(|Json(r)| r).unwrap_or_default();
    save_and_list(
        &rt,
        &cell,
        library::template_from_routine(&routine, &opts),
        None,
    )
    .await
}

async fn post_library_from_plugin(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<SaveFromEntityReq>>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    let clean_id = sanitize_identifier(&id)?;
    let cell = rt.active_cell().await;
    let manifest = crate::roam::load_plugin(&cell, &clean_id)?;
    let files = crate::roam::load_plugin_files(&cell, &clean_id)?;
    let opts = req.map(|Json(r)| r).unwrap_or_default();
    let raw_secrets = rt.raw_secret_values().await;
    library::upsert_plugin_template(
        rt.library_path(),
        library::template_from_plugin(&manifest, files, &opts),
        &raw_secrets,
    )?;
    Ok(Json(library::list_library_views(&cell, rt.library_path())?))
}

async fn delete_library_item(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<LibraryTemplateView>>, UiError> {
    library::delete_custom_template(rt.library_path(), &id)?;
    let cell = rt.active_cell().await;
    Ok(Json(library::list_library_views(&cell, rt.library_path())?))
}

async fn post_library_apply(
    State(rt): State<CellRuntime>,
    AxumPath(id): AxumPath<String>,
    req: Option<Json<ApplyTemplateReq>>,
) -> Result<Json<ApplyTemplateResp>, UiError> {
    let cell = rt.active_cell().await;
    let opts = req.map(|Json(r)| r).unwrap_or_default();
    let resp = library::apply_template(&cell, rt.library_path(), &id, opts)?;
    if resp.kind == library::TemplateKind::Plugin {
        rt.notify_plugins_updated(&cell, &id);
    }
    Ok(Json(resp))
}
