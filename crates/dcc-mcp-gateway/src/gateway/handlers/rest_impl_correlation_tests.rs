use super::rest_impl_tests::{response_json_with_headers, test_gateway_state};
use super::*;

#[tokio::test]
async fn rest_error_responses_preserve_or_generate_request_id() {
    let gs = test_gateway_state("1.2.3");

    // Caller-supplied x-request-id is echoed on error responses (including instance-resolve errors).
    let mut headers = HeaderMap::new();
    headers.insert("x-request-id", "req-caller-err-1".parse().unwrap());
    let (status, resp_headers, body) = response_json_with_headers(
        handle_v1_dcc_instance_describe(
            State(gs.clone()),
            headers,
            Path(("maya".to_string(), "deadbeef".to_string())),
            Query(DccInstanceDescribeQuery {
                backend_tool: "poly_sphere".to_string(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        resp_headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        Some("req-caller-err-1")
    );
    assert_eq!(
        resp_headers
            .get(crate::gateway::response_codec::HEADER_REQUEST_ID)
            .and_then(|v| v.to_str().ok()),
        Some("req-caller-err-1")
    );
    assert!(body.get("error").is_some());

    // x-dcc-mcp-request-id is also honoured when x-request-id is omitted.
    let mut gw_headers = HeaderMap::new();
    gw_headers.insert("x-dcc-mcp-request-id", "req-gw-echo-2".parse().unwrap());
    let (status, resp_headers, body) = response_json_with_headers(
        handle_v1_dcc_instance_describe(
            State(gs.clone()),
            gw_headers,
            Path(("houdini".to_string(), "12345678".to_string())),
            Query(DccInstanceDescribeQuery {
                backend_tool: "   ".to_string(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        resp_headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        Some("req-gw-echo-2")
    );
    assert_eq!(body["request_id"], "req-gw-echo-2");

    // Absent request id generates a single stable id shared across headers and body.
    let (status, resp_headers, body) = response_json_with_headers(
        handle_v1_dcc_instance_describe(
            State(gs),
            HeaderMap::new(),
            Path(("blender".to_string(), "abcdef01".to_string())),
            Query(DccInstanceDescribeQuery {
                backend_tool: "".to_string(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let generated = resp_headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .expect("missing generated x-request-id");
    assert_eq!(generated.len(), 36);
    assert_eq!(
        resp_headers
            .get(crate::gateway::response_codec::HEADER_REQUEST_ID)
            .and_then(|v| v.to_str().ok()),
        Some(generated)
    );
    assert_eq!(body["request_id"], generated);
}
