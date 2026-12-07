//! Gateway-owned review publications backed by immutable, verified file snapshots.

mod descriptors;
mod import;
pub(crate) mod preview;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use dcc_mcp_artefact::hash_bytes_sha256;
use dcc_mcp_artefact::publication::{
    MAX_FILES, MAX_PAGE_BYTES, MAX_VERSION_BYTES, PAGE_NAME, Publication, PublicationFile,
    PublicationSummary, valid_file_name, valid_id,
};
use dcc_mcp_db::infra::publications::{
    NewRevision, PublicationError, PublicationQuery, PublicationStore,
};
use dcc_mcp_gateway_core::policy::GatewayPolicyOperation;
use dcc_mcp_jsonrpc::{CallToolResult, McpTool};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;

use super::capability_service::{ServiceError, enforce_record_policy};
use super::state::GatewayState;
pub(crate) use descriptors::{CAPABILITIES, OWNER};
use descriptors::{LIST, PUBLISH, READ, TOOLS};
use import::Source;

fn bad_request(message: impl Into<String>) -> ServiceError {
    ServiceError::new("bad-request", message)
}

fn validate_key(value: Option<&str>, name: &str) -> Result<(), ServiceError> {
    if value.is_some_and(|s| {
        s.trim().is_empty() || s.chars().count() > 128 || s.chars().any(char::is_control)
    }) {
        return Err(bad_request(format!(
            "{name} must contain 1 to 128 printable characters"
        )));
    }
    Ok(())
}

fn check_id(id: &str) -> Result<(), ServiceError> {
    if !valid_id(id) {
        return Err(bad_request(
            "Expected a 32-character lowercase hexadecimal publication ID",
        ));
    }
    Ok(())
}

pub(crate) fn describe(name: &str) -> Result<McpTool, ServiceError> {
    TOOLS
        .iter()
        .find(|t| t.name == name)
        .cloned()
        .ok_or_else(|| ServiceError::new("unknown-slug", "Unknown publication capability"))
}

/// Browser and MCP resource reads enforce the same capability policy as tool calls.
fn authorize(gs: &GatewayState, name: &str) -> Result<(), ServiceError> {
    let record = CAPABILITIES
        .records
        .iter()
        .find(|r| r.callable_id == name)
        .ok_or_else(|| ServiceError::new("unknown-slug", "Unknown publication capability"))?;
    enforce_record_policy(&gs.policy, GatewayPolicyOperation::Call, record)
}

fn store_error(error: PublicationError) -> ServiceError {
    match error {
        PublicationError::Conflict { .. } => {
            ServiceError::new("version-conflict", error.to_string())
        }
        PublicationError::NotFound => ServiceError::new("publication-not-found", error.to_string()),
        other => {
            tracing::error!(error = %other, "Publication catalog failed");
            ServiceError::new(
                "publication-store-error",
                "Could not access the publication catalog",
            )
        }
    }
}

async fn with_store<T: Send + 'static>(
    gs: &GatewayState,
    f: impl FnOnce(&mut PublicationStore) -> Result<T, PublicationError> + Send + 'static,
) -> Result<T, ServiceError> {
    let path = gs.registry.registry_dir().join("publications.sqlite3");
    tokio::task::spawn_blocking(move || f(&mut PublicationStore::open(&path)?))
        .await
        .map_err(|_| {
            ServiceError::new("publication-store-error", "Publication worker interrupted")
        })?
        .map_err(store_error)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishRequest {
    id: Option<String>,
    expected_version: Option<i64>,
    project_id: Option<String>,
    job_id: Option<String>,
    instance_id: Option<String>,
    title: String,
    html: Option<String>,
    #[serde(default)]
    files: BTreeMap<String, Option<Source>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadRequest {
    id: String,
    version: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ListRequest {
    id: Option<String>,
    project_id: Option<String>,
    job_id: Option<String>,
    before: Option<i64>,
    limit: Option<usize>,
}

impl ListRequest {
    fn query(&self) -> Result<PublicationQuery, ServiceError> {
        if let Some(id) = &self.id {
            check_id(id)?;
        }
        validate_key(self.project_id.as_deref(), "project_id")?;
        validate_key(self.job_id.as_deref(), "job_id")?;
        let limit = self.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) || self.before.is_some_and(|v| v < 1) {
            return Err(bad_request(
                "Use a limit of 1 to 100 and a positive pagination cursor",
            ));
        }
        Ok(PublicationQuery {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            job_id: self.job_id.clone(),
            before: self.before,
            limit,
        })
    }
}

fn parse<T: DeserializeOwned>(arguments: Value) -> Result<T, ServiceError> {
    serde_json::from_value(arguments).map_err(|e| bad_request(e.to_string()))
}

pub(crate) async fn call(
    gs: &GatewayState,
    name: &str,
    arguments: Value,
) -> Result<Value, ServiceError> {
    let payload = match name {
        PUBLISH => manifest(gs, publish(gs, parse(arguments)?).await?),
        READ => {
            let ReadRequest { id, version } = parse(arguments)?;
            check_id(&id)?;
            if version.is_some_and(|n| n < 1) {
                return Err(bad_request("Version must be positive"));
            }
            manifest(gs, with_store(gs, move |db| db.read(&id, version)).await?)
        }
        LIST => {
            let query = parse::<ListRequest>(arguments)?.query()?;
            let page = with_store(gs, move |db| db.list(query)).await?;
            json!({"publications":page.publications.iter().map(|p| linked_summary(gs, p)).collect::<Vec<_>>(),
                "next_cursor":page.next_cursor})
        }
        _ => {
            return Err(ServiceError::new(
                "unknown-slug",
                "Unknown publication capability",
            ));
        }
    };
    Ok(json!(CallToolResult::from_tool_payload(payload)))
}

async fn publish(gs: &GatewayState, request: PublishRequest) -> Result<Publication, ServiceError> {
    if request.title.trim().is_empty() || request.title.chars().count() > 120 {
        return Err(bad_request("Title must contain 1 to 120 characters"));
    }
    if request.id.is_some() != request.expected_version.is_some() {
        return Err(bad_request(
            "Provide both id and expected_version when updating a review",
        ));
    }
    let id = request
        .id
        .unwrap_or_else(|| Uuid::new_v4().simple().to_string());
    check_id(&id)?;
    validate_key(request.project_id.as_deref(), "project_id")?;
    validate_key(request.job_id.as_deref(), "job_id")?;
    let expected = request.expected_version.unwrap_or(0);
    if expected < 0 {
        return Err(bad_request("expected_version must be nonnegative"));
    }
    if request
        .html
        .as_ref()
        .is_some_and(|s| s.is_empty() || s.len() > MAX_PAGE_BYTES)
    {
        return Err(bad_request("Review HTML must contain 1 byte to 512 KiB"));
    }
    if request.files.keys().any(|name| !valid_file_name(name))
        || request.files.len() > MAX_FILES + 1
    {
        return Err(bad_request(
            "Invalid attachment paths or too many file changes",
        ));
    }
    if request.html.is_some() && request.files.contains_key(PAGE_NAME) {
        return Err(bad_request(
            "Choose inline HTML or an index.html FileRef for the page",
        ));
    }

    let mut project_id = request.project_id;
    let mut files = BTreeMap::new();
    if expected > 0 {
        let previous_id = id.clone();
        let previous = with_store(gs, move |db| db.read(&previous_id, None)).await?;
        if previous.summary.version != expected {
            return Err(store_error(PublicationError::Conflict {
                expected,
                actual: previous.summary.version,
            }));
        }
        if project_id.is_some() && project_id != previous.summary.project_id {
            return Err(bad_request("A review belongs to its original project"));
        }
        project_id = previous.summary.project_id;
        files = previous.files;
    }
    files.remove(PAGE_NAME);
    for path in request.files.keys() {
        files.remove(path);
    }
    let additions = request
        .files
        .into_iter()
        .filter_map(|(name, source)| Some((name, source?)))
        .collect::<Vec<_>>();
    if files.len()
        + additions
            .iter()
            .filter(|(name, _)| name != PAGE_NAME)
            .count()
        > MAX_FILES
    {
        return Err(bad_request("A review supports up to 32 attachments"));
    }

    let mut size: usize = files.values().map(|f: &PublicationFile| f.size_bytes).sum();
    size += request.html.as_ref().map_or(0, String::len);
    if size > MAX_VERSION_BYTES {
        return Err(bad_request("Review exceeds 16 MiB"));
    }
    let mut bodies = Vec::new();
    let mut jobs: BTreeSet<_> = request.job_id.iter().cloned().collect();
    for (name, source) in additions {
        let mut budget = MAX_VERSION_BYTES - size;
        if name == PAGE_NAME {
            budget = budget.min(MAX_PAGE_BYTES);
        }
        let (file, bytes) = source
            .fetch(gs, request.instance_id.as_deref(), budget)
            .await?;
        if name == PAGE_NAME && (bytes.is_empty() || std::str::from_utf8(&bytes).is_err()) {
            return Err(bad_request("An index.html FileRef must contain UTF-8 HTML"));
        }
        jobs.extend(file.producer_job_id.iter().cloned());
        size += bytes.len();
        bodies.push((file.digest.clone(), bytes));
        files.insert(name, file);
    }

    let job_id = request
        .job_id
        .or_else(|| (jobs.len() == 1).then(|| jobs.first().unwrap().clone()));
    if !files.contains_key(PAGE_NAME) {
        if files.is_empty() && request.html.is_none() {
            return Err(bad_request("Provide review HTML or at least one FileRef"));
        }
        let html = request
            .html
            .unwrap_or_else(|| preview::render_review(&id, &request.title, &files));
        if files.values().map(|f| f.size_bytes).sum::<usize>() + html.len() > MAX_VERSION_BYTES {
            return Err(bad_request("Review exceeds 16 MiB"));
        }
        let digest = format!("sha256:{}", hash_bytes_sha256(html.as_bytes()));
        files.insert(
            PAGE_NAME.into(),
            PublicationFile {
                digest: digest.clone(),
                size_bytes: html.len(),
                mime: "text/html".into(),
                source_uri: None,
                instance_id: None,
                producer_job_id: None,
                tool_call_id: None,
            },
        );
        bodies.push((digest, html.into_bytes()));
    }
    let revision = NewRevision {
        id,
        expected_version: expected,
        title: request.title,
        project_id,
        job_id,
        jobs,
        files,
        bodies,
    };
    with_store(gs, move |db| db.append(revision)).await
}

fn linked_summary(gs: &GatewayState, summary: &PublicationSummary) -> Value {
    let path = format!("/reviews/{}/", summary.id);
    let version_path = format!("{path}{}/", summary.version);
    let host = match gs.own_host.as_str() {
        "0.0.0.0" => "127.0.0.1".into(),
        "::" | "[::]" => "[::1]".into(),
        h if h.parse::<std::net::Ipv6Addr>().is_ok() => format!("[{h}]"),
        h => h.to_owned(),
    };
    let base = format!("http://{host}:{}", gs.own_port);
    let mut row = json!(summary);
    row["url"] = json!(format!("{base}{path}"));
    row["version_url"] = json!(format!("{base}{version_path}"));
    row["path"] = json!(path);
    row["version_path"] = json!(version_path);
    row
}

const RESOURCE_PREFIX: &str = "gateway://publications/";

fn manifest(gs: &GatewayState, publication: Publication) -> Value {
    let mut row = linked_summary(gs, &publication.summary);
    let mut files = serde_json::Map::new();
    for (name, file) in publication.files {
        let mut data = json!(file);
        data["uri"] = json!(format!(
            "{RESOURCE_PREFIX}{}/{}/{name}",
            publication.summary.id, publication.summary.version
        ));
        files.insert(name, data);
    }
    row["files"] = Value::Object(files);
    row
}

pub(crate) async fn read_resource(
    gs: &GatewayState,
    uri: &str,
) -> Option<Result<Value, ServiceError>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let path = uri.strip_prefix(RESOURCE_PREFIX)?;
    Some(
        async {
            authorize(gs, READ)?;
            let mut parts = path.splitn(3, '/');
            let id = parts.next().unwrap_or_default();
            let version = parts
                .next()
                .and_then(|v| v.parse::<i64>().ok())
                .filter(|v| *v > 0);
            let name = parts.next().filter(|n| valid_file_name(n));
            let (Some(version), Some(name)) = (version, name) else {
                return Err(bad_request("Invalid publication resource URI"));
            };
            check_id(id)?;
            let (id, name) = (id.to_owned(), name.to_owned());
            let (file, bytes) = with_store(gs, move |db| db.file(&id, version, &name)).await?;
            Ok(json!({"contents":[{"uri":uri,"mimeType":file.mime,"blob":STANDARD.encode(bytes)}]}))
        }
        .await,
    )
}
