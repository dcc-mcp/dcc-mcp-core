use std::sync::LazyLock;

use dcc_mcp_gateway_core::capability::builder::{
    BuildInput, BuildOutcome, build_records_from_backend,
};
use dcc_mcp_jsonrpc::{McpTool, McpToolAnnotations};
use serde_json::{Value, json};
use uuid::Uuid;

// Stable across restarts so persisted slugs and operator allowlists keep working.
pub(crate) const OWNER: Uuid = Uuid::from_u128(0xdcc00001_0000_5000_8000_000000000001);
pub(super) const PUBLISH: &str = "artefact_publication__publish";
pub(super) const READ: &str = "artefact_publication__read";
pub(super) const LIST: &str = "artefact_publication__list";

pub(super) static TOOLS: LazyLock<[McpTool; 3]> = LazyLock::new(|| {
    let id = json!({"type":"string","pattern":"^[0-9a-f]{32}$"});
    let key = json!({"type":"string","minLength":1,"maxLength":128});
    let owner = json!({"type":"string","description":"Producing DCC instance UUID or unique UUID prefix for an unqualified FileRef."});
    let file = json!({"type":"object","required":["uri"],"properties":{
        "uri":{"type":"string","description":"Content-addressed artefact URI from a DCC tool."},
        "instance_id":owner, "mime":{"type":["string","null"]}, "size_bytes":{"type":["integer","null"],"minimum":0},
        "digest":{"type":["string","null"]}, "producer_job_id":{"type":["string","null"]}, "tool_call_id":{"type":["string","null"]}
    }});
    [
        descriptor(
            PUBLISH,
            "Publish DCC FileRefs as a versioned artefact review page. Supply a project and job to find the output later.",
            json!({
                "title":{"type":"string","minLength":1,"maxLength":120},
                "html":{"type":"string","description":"Optional static review HTML with relative attachment links. Omit for a generated file review."},
                "files":{"type":"object","description":"Relative attachment paths mapped to FileRefs, owner-qualified URIs, or null to remove. Omitted attachments carry forward.","additionalProperties":{"oneOf":[file,{"type":"string"},{"type":"null"}]}},
                "project_id":key, "job_id":key, "instance_id":owner, "id":id,
                "expected_version":{"type":"integer","minimum":0,"description":"Required with id. Use zero to create, or the current head to append a revision."}
            }),
            &["title"],
        ),
        descriptor(
            READ,
            "Read the latest or a historical artefact review version and its immutable file links.",
            json!({
                "id":id, "version":{"type":"integer","minimum":1}
            }),
            &["id"],
        ),
        descriptor(
            LIST,
            "Find artefact review pages by project or job. List a review's version history by ID.",
            json!({
                "project_id":key, "job_id":key, "id":id,
                "limit":{"type":"integer","minimum":1,"maximum":100,"default":20},
                "before":{"type":"integer","minimum":1,"description":"The next_cursor from the preceding page with the same filters."}
            }),
            &[],
        ),
    ]
});

fn descriptor(name: &str, description: &str, properties: Value, required: &[&str]) -> McpTool {
    let read_only = name != PUBLISH;
    McpTool {
        name: name.into(),
        description: description.into(),
        input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
        annotations: Some(McpToolAnnotations {
            read_only_hint: Some(read_only),
            destructive_hint: Some(false),
            idempotent_hint: Some(read_only),
            open_world_hint: Some(!read_only),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub(crate) static CAPABILITIES: LazyLock<BuildOutcome> = LazyLock::new(|| {
    build_records_from_backend(BuildInput {
        instance_id: OWNER,
        dcc_type: "gateway",
        backend_tools: TOOLS.as_slice(),
    })
});
