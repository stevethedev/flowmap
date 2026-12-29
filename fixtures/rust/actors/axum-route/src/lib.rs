use axum::Router;
use axum::extract::Path;
use axum::routing::get;

static NOTES: &str = "notes";

pub fn app() -> Router {
    let dir = NOTES;
    Router::new().route("/notes/{id}", get(move |Path(id): Path<String>| async move { std::fs::read_to_string(format!("{dir}/{id}")).unwrap_or_default() }))
}
