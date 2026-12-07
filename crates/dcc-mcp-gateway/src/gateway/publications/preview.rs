use std::fmt::Write;

use axum::{
    Router,
    extract::{OriginalUri, Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use dcc_mcp_artefact::publication::{PAGE_NAME, PublicationFiles, valid_file_name, valid_id};

use super::{LIST, ListRequest, READ, ServiceError, authorize, with_store};
use crate::gateway::state::GatewayState;

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route(
            "/reviews",
            get(|OriginalUri(uri): OriginalUri| async move {
                let location = uri.query().map_or_else(
                    || "/reviews/".to_owned(),
                    |query| format!("/reviews/?{query}"),
                );
                (
                    StatusCode::MOVED_PERMANENTLY,
                    [(header::LOCATION, location)],
                    (),
                )
            }),
        )
        .route("/reviews/", get(library))
        .route("/reviews/{id}/", get(head))
        .route("/reviews/{id}/{version}/", get(page))
        .route("/reviews/{id}/{version}/{*name}", get(attachment))
}

const STYLE: &str = include_str!("review.css");
type PreviewResult = Result<Response, (StatusCode, String)>;

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn document(title: &str) -> String {
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>{title}</title><style>{STYLE}</style></head><body><main>"#
    )
}

pub(super) fn render_review(id: &str, title: &str, files: &PublicationFiles) -> String {
    let title = escape(title);
    let mut html = document(&title);
    write!(html, r#"<nav><a href="/reviews/">Review library</a><a href="/reviews/?id={id}">Version history</a></nav><h1>{title}</h1><div class="files">"#).unwrap();
    for (name, file) in files {
        // Names are validated relative paths, safe in both href attributes and labels.
        html.push_str("<figure>");
        match inline_mime(&file.mime) {
            Some(mime) if mime.starts_with("image/") => {
                write!(html, r#"<img loading="lazy" src="{name}" alt="{name}">"#).unwrap()
            }
            Some(mime) if mime.starts_with("video/") => write!(
                html,
                r#"<video controls preload="metadata" src="{name}"></video>"#
            )
            .unwrap(),
            Some(mime) if mime.starts_with("audio/") => write!(
                html,
                r#"<audio controls preload="metadata" src="{name}"></audio>"#
            )
            .unwrap(),
            _ => (),
        }
        write!(html, r#"<figcaption><a href="{name}">{name}</a><small>{} · {} bytes</small></figcaption></figure>"#, escape(&file.mime), file.size_bytes).unwrap();
    }
    html.push_str("</div></main></body></html>");
    html
}

async fn library(
    State(gs): State<GatewayState>,
    Query(mut filters): Query<ListRequest>,
) -> PreviewResult {
    authorize(&gs, LIST).map_err(http_error)?;
    // An empty text input in a submitted HTML form means all projects or jobs.
    filters.project_id = filters.project_id.take().filter(|s| !s.is_empty());
    filters.job_id = filters.job_id.take().filter(|s| !s.is_empty());
    let query = filters.query().map_err(http_error)?;
    let page = with_store(&gs, move |db| db.list(query))
        .await
        .map_err(http_error)?;
    let title = if filters.id.is_some() {
        "Version history"
    } else {
        "Review library"
    };
    let mut html = document(title);
    if filters.id.is_some() {
        html.push_str(r#"<nav><a href="/reviews/">Review library</a></nav>"#);
    }
    write!(html, "<h1>{title}</h1><form method=\"get\">").unwrap();
    if let Some(id) = filters.id.as_deref() {
        write!(html, r#"<input type="hidden" name="id" value="{id}">"#).unwrap();
    }
    for (key, label, value) in [
        ("project_id", "Project", &filters.project_id),
        ("job_id", "Job", &filters.job_id),
    ] {
        write!(
            html,
            r#"<label>{label}<input name="{key}" value="{}"></label>"#,
            escape(value.as_deref().unwrap_or_default())
        )
        .unwrap();
    }
    html.push_str("<button>Find reviews</button></form>");
    if page.publications.is_empty() {
        html.push_str("<p>No reviews match these filters.</p>");
    } else {
        html.push_str("<div class=\"table\"><table><thead><tr><th>Review</th><th>Project</th><th>Job</th><th>Version</th></tr></thead><tbody>");
        for row in page.publications {
            let title = escape(&row.title);
            let project = escape(row.project_id.as_deref().unwrap_or("—"));
            let job = escape(row.job_id.as_deref().unwrap_or("—"));
            write!(html, r#"<tr><td><a href="/reviews/{}/{}/">{title}</a></td><td>{project}</td><td>{job}</td><td>v{}"#,
                    row.id, row.version, row.version).unwrap();
            if filters.id.is_none() {
                write!(html, r#"<small><a href="?id={}" aria-label="Version history for {title}">History</a></small>"#, row.id).unwrap();
            }
            html.push_str("</td></tr>");
        }
        html.push_str("</tbody></table></div>");
    }
    if let Some(before) = page.next_cursor {
        let mut params = reqwest::Url::parse("http://localhost/reviews/").expect("static URL");
        {
            let mut query = params.query_pairs_mut();
            for (key, value) in [
                ("id", &filters.id),
                ("project_id", &filters.project_id),
                ("job_id", &filters.job_id),
            ] {
                if let Some(value) = value {
                    query.append_pair(key, value);
                }
            }
            if let Some(limit) = filters.limit {
                query.append_pair("limit", &limit.to_string());
            }
            query.append_pair("before", &before.to_string());
        }
        write!(
            html,
            r#"<p><a href="?{}">Older reviews</a></p>"#,
            escape(params.query().unwrap_or_default())
        )
        .unwrap();
    }
    html.push_str("</main></body></html>");
    Ok(([
            (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"),
        ], Html(html)).into_response())
}

async fn head(State(gs): State<GatewayState>, Path(id): Path<String>) -> PreviewResult {
    authorize(&gs, READ).map_err(http_error)?;
    if !valid_id(&id) {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    let p = with_store(&gs, move |db| db.read(&id, None))
        .await
        .map_err(http_error)?;
    let location = format!("/reviews/{}/{}/", p.summary.id, p.summary.version);
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Redirect::temporary(&location),
    )
        .into_response())
}

async fn page(
    State(gs): State<GatewayState>,
    Path((id, version)): Path<(String, i64)>,
) -> PreviewResult {
    serve_file(&gs, id, version, PAGE_NAME.to_owned()).await
}

async fn attachment(
    State(gs): State<GatewayState>,
    Path((id, version, name)): Path<(String, i64, String)>,
) -> PreviewResult {
    serve_file(&gs, id, version, name).await
}

async fn serve_file(gs: &GatewayState, id: String, version: i64, name: String) -> PreviewResult {
    authorize(gs, READ).map_err(http_error)?;
    if !valid_id(&id) || version < 1 || !valid_file_name(&name) {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    // Browsers intersect these policies. 'self' pins the response origin even on IP
    // literals, while the second policy confines passive loads to this revision.
    let origin_policy = "sandbox allow-downloads; default-src 'none'; img-src 'self' data:; media-src 'self'; style-src 'unsafe-inline' 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
    let scope = format!("*:*/reviews/{id}/{version}/");
    let is_page = name == PAGE_NAME;
    let filename = name.rsplit('/').next().unwrap_or_default().to_owned();
    let (file, bytes) = with_store(gs, move |db| db.file(&id, version, &name))
        .await
        .map_err(http_error)?;
    let mime = if is_page {
        Some("text/html; charset=utf-8")
    } else {
        inline_mime(&file.mime)
    };
    let csp = format!(
        "{origin_policy}, img-src {scope} data:; media-src {scope}; style-src 'unsafe-inline' {scope}"
    );
    let mut response = (
        [
            (
                header::CONTENT_TYPE,
                mime.unwrap_or("application/octet-stream"),
            ),
            (header::CACHE_CONTROL, "private, no-cache"),
            (header::CONTENT_SECURITY_POLICY, &csp),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        bytes,
    )
        .into_response();
    if mime.is_none() {
        let disposition = format!("attachment; filename=\"{filename}\"");
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            disposition.parse().expect("validated filename"),
        );
    }
    Ok(response)
}

fn inline_mime(mime: &str) -> Option<&str> {
    match mime {
        "application/json" | "text/plain" | "text/css" | "image/png" | "image/jpeg"
        | "image/webp" | "image/gif" | "video/mp4" | "video/webm" | "audio/wav" | "audio/ogg"
        | "audio/mpeg" => Some(mime),
        _ => None,
    }
}

fn http_error(err: ServiceError) -> (StatusCode, String) {
    let status = match err.kind.as_str() {
        "policy-denied" => StatusCode::FORBIDDEN,
        "publication-not-found" => StatusCode::NOT_FOUND,
        "publication-store-error" => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::BAD_REQUEST,
    };
    (status, err.message)
}
