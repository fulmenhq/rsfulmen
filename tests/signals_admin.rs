//! Integration coverage for `POST /admin/signal`.
//!
//! The HTTP adapter needs `serde_json` (`json` feature). `foundry-core` alone
//! compiles the request/response types and `handle_admin_signal_request`.

#![cfg(all(feature = "json", feature = "foundry-core"))]

use std::sync::{Arc, Mutex};

use rsfulmen::signals::{AdminSignalEndpoint, SignalEndpointMetadata};

fn test_endpoint() -> (AdminSignalEndpoint, Arc<Mutex<Vec<&'static str>>>) {
    let dispatched = Arc::new(Mutex::new(Vec::new()));
    let d = Arc::clone(&dispatched);
    let endpoint = AdminSignalEndpoint::new(move |sig| {
        d.lock().unwrap().push(sig);
        Ok(())
    });
    (endpoint, dispatched)
}

#[test]
fn admin_signal_http_accepts_hup() {
    let (endpoint, dispatched) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        br#"{"signal":"HUP","reason":"reload"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 202, "body={body}");
    assert!(body.contains("\"status\":\"accepted\""));
    assert!(body.contains("\"signal\":\"HUP\""));
    assert_eq!(*dispatched.lock().unwrap(), vec!["hup"]);
}

#[test]
fn admin_signal_http_rejects_unknown_signal() {
    let (endpoint, dispatched) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        br#"{"signal":"KILL"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 400, "body={body}");
    assert!(body.contains("invalid_signal"));
    assert!(dispatched.lock().unwrap().is_empty());
}

#[test]
fn admin_signal_http_rejects_wrong_method_and_path() {
    let (endpoint, _) = test_endpoint();
    let (status, _) = endpoint.handle_admin_signal_http(
        "GET",
        "/admin/signal",
        b"{}",
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 405);
    let (status, _) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/other",
        b"{}",
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 404);
}

#[test]
fn admin_signal_http_rejects_invalid_json() {
    let (endpoint, _) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        b"not-json",
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 400);
    assert!(body.contains("invalid_json"));
}

#[test]
fn admin_signal_http_rejects_missing_signal_field() {
    let (endpoint, _) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        b"{}",
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 400, "body={body}");
    assert!(body.contains("invalid_json"));
}

#[test]
fn admin_signal_http_accepts_sig_prefix_and_query_path() {
    let (endpoint, dispatched) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "post",
        "/admin/signal?source=ops",
        br#"{"signal":"SIGHUP"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 202, "body={body}");
    assert!(body.contains("\"signal\":\"HUP\""));
    assert_eq!(*dispatched.lock().unwrap(), vec!["hup"]);
}

#[test]
fn admin_signal_http_put_is_method_not_allowed() {
    let (endpoint, _) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "PUT",
        "/admin/signal",
        br#"{"signal":"HUP"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 405);
    assert!(body.contains("method_not_allowed"));
}

#[test]
fn admin_signal_http_accepts_without_auth_identity() {
    let (endpoint, _) = test_endpoint();
    let (status, _) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        br#"{"signal":"USR1"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(
        status, 202,
        "adapter has no auth; missing identity is not 401"
    );
}

#[test]
fn admin_signal_http_concurrent_posts() {
    use std::thread;

    let (endpoint, dispatched) = test_endpoint();
    let endpoint = Arc::new(endpoint);
    let mut joins = Vec::new();
    for _ in 0..8 {
        let endpoint = Arc::clone(&endpoint);
        joins.push(thread::spawn(move || {
            endpoint.handle_admin_signal_http(
                "POST",
                "/admin/signal",
                br#"{"signal":"USR2"}"#,
                SignalEndpointMetadata::default(),
            )
        }));
    }

    let mut accepted = 0;
    for join in joins {
        let (status, body) = join.join().expect("worker");
        assert_eq!(status, 202, "body={body}");
        accepted += 1;
    }
    assert_eq!(accepted, 8);
    assert_eq!(dispatched.lock().unwrap().len(), 8);
}

#[test]
fn admin_signal_http_rejects_blank_signal() {
    let (endpoint, _) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal",
        br#"{"signal":"   "}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 400, "body={body}");
    assert!(body.contains("invalid_signal"), "body={body}");
}

#[test]
fn admin_signal_http_rejects_trailing_slash_path() {
    let (endpoint, _) = test_endpoint();
    let (status, body) = endpoint.handle_admin_signal_http(
        "POST",
        "/admin/signal/",
        br#"{"signal":"HUP"}"#,
        SignalEndpointMetadata::default(),
    );
    assert_eq!(status, 404, "body={body}");
}

#[test]
fn admin_signal_http_rejects_multibyte_utf8_without_panicking() {
    let (endpoint, dispatched) = test_endpoint();
    for payload in [
        r#"{"signal":"éé"}"#,
        r#"{"signal":"😀"}"#,
        r#"{"signal":"S😀"}"#,
    ] {
        let (status, body) = endpoint.handle_admin_signal_http(
            "POST",
            "/admin/signal",
            payload.as_bytes(),
            SignalEndpointMetadata::default(),
        );
        assert_eq!(status, 400, "payload={payload} body={body}");
        assert!(body.contains("invalid_signal"), "body={body}");
    }
    assert!(dispatched.lock().unwrap().is_empty());
}
