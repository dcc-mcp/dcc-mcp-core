use axum::body::to_bytes;
use axum::response::IntoResponse;

use super::*;

#[tokio::test]
async fn sse_broadcast_and_session_streams_emit_explicit_lag_notice_on_overflow() {
    let (tx, rx) = tokio::sync::broadcast::channel::<String>(2);
    for i in 0..6 {
        let _ = tx.send(format!("{{\"seq\":{i}}}"));
    }

    let resp =
        Sse::new(tokio_stream::StreamExt::take(make_broadcast_stream(rx), 1)).into_response();
    let bytes = to_bytes(resp.into_body(), 1024 * 64).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(
        text.contains("event: lagged"),
        "expected lagged event, got {text}"
    );
    assert!(
        text.contains("notifications/$/dcc.sseLagged"),
        "expected sseLagged notification payload, got {text}"
    );
    assert!(
        text.contains("\"skipped\":4"),
        "expected skipped count 4, got {text}"
    );

    let (stx, srx) = tokio::sync::broadcast::channel::<String>(2);
    for i in 0..5 {
        let _ = stx.send(format!("data: {{\"seq\":{i}}}\n\n"));
    }
    let sess_resp =
        Sse::new(tokio_stream::StreamExt::take(make_session_stream(srx), 1)).into_response();
    let sess_bytes = to_bytes(sess_resp.into_body(), 1024 * 64).await.unwrap();
    let sess_text = String::from_utf8(sess_bytes.to_vec()).unwrap();
    assert!(sess_text.contains("event: lagged"), "{sess_text}");
    assert!(sess_text.contains("\"skipped\":3"), "{sess_text}");
}
