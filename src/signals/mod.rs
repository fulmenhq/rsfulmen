//! Runtime signal handling, process catalog re-exports, and Fulmen admin
//! signal endpoint adapter.
//!
//! Runtime signal management ([`SignalManager`], [`Policy`], [`DoubleTap`],
//! [`GraceMs`], [`Registration`], [`StopHandle`], [`ExitAdapter`],
//! [`Diagnostic`], [`ManagerError`], [`Readiness`], [`reduce`], and [`guard`])
//! is re-exported directly from `sysprims-signal`.
//!
//! Process signal catalog helpers are re-exported from
//! [`crate::foundry::signals`].
//!
//! Fulmen-specific `POST /admin/signal` request validation, correlation-ID
//! normalization, structured audit logging, and thin HTTP framing live in
//! [`AdminSignalEndpoint`].

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

pub use crate::foundry::signals::*;
#[cfg(any(unix, windows))]
pub use sysprims_signal::guard;
pub use sysprims_signal::manager::{
    reduce, DoubleTap, Effect, Event, ForceExitReason, GraceMs, Phase, Policy, PolicyError,
    ReduceError, State, MAX_DOUBLE_TAP_WINDOW_MS, MAX_EXIT_CODE, MAX_GRACE_MS, MAX_NOW_MS,
    MIN_DOUBLE_TAP_WINDOW_MS, MIN_EXIT_CODE,
};
#[cfg(any(unix, windows))]
pub use sysprims_signal::manager::{
    Diagnostic, ExitAdapter, ManagerError, Readiness, Registration, SignalManager, StopHandle,
};

/// Accepted short signal tokens for `POST /admin/signal` (catchable control signals).
const ADMIN_ENDPOINT_SIGNALS: &[(&str, &str)] = &[
    ("HUP", "hup"),
    ("TERM", "term"),
    ("INT", "int"),
    ("QUIT", "quit"),
    ("USR1", "usr1"),
    ("USR2", "usr2"),
];

const ADMIN_ENDPOINT_SIGNAL_TOKENS: &[&str] = &["HUP", "TERM", "INT", "QUIT", "USR1", "USR2"];

/// Logger callback used for `/admin/signal` endpoint request events.
pub type EndpointLogFn = dyn Fn(&SignalEndpointLogEvent) + Send + Sync + 'static;

/// Dispatcher callback invoked when a `POST /admin/signal` request is accepted.
///
/// Receives the canonical catalog signal id (`"hup"`, `"term"`, `"int"`,
/// `"quit"`, `"usr1"`, `"usr2"`).
pub type AdminSignalDispatchFn = dyn Fn(&'static str) -> Result<(), String> + Send + Sync + 'static;

/// Request payload for `POST /admin/signal`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalEndpointRequest {
    /// Signal token: one of `HUP`, `TERM`, `INT`, `QUIT`, `USR1`, `USR2`
    /// (with optional `SIG` prefix, ASCII case-insensitive).
    pub signal: String,
    /// Optional operator-provided reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Optional request correlation identifier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
}

/// Optional endpoint metadata typically derived from the HTTP layer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignalEndpointMetadata {
    /// Source client IP, if known.
    pub source_ip: Option<String>,
    /// Authenticated principal, if known.
    pub authenticated_identity: Option<String>,
}

/// Success response body for accepted endpoint requests.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalEndpointAccepted {
    /// Fixed status marker: `accepted`.
    pub status: String,
    /// Echoed short signal token (for example: `HUP`).
    pub signal: String,
    /// Echoed correlation ID (canonicalized when `foundry-correlation` is enabled).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// Human-friendly result message.
    pub message: String,
}

/// Error response body for endpoint request failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignalEndpointErrorResponse {
    /// Fixed status marker: `error`.
    pub status: String,
    /// Machine-readable error identifier.
    pub error: String,
    /// Human-friendly error detail.
    pub message: String,
}

/// Response wrapper for `/admin/signal` helper processing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalEndpointResponse {
    /// Request accepted and dispatched.
    Accepted(SignalEndpointAccepted),
    /// Request rejected due to invalid input or dispatch failure.
    Error(SignalEndpointErrorResponse),
}

impl SignalEndpointResponse {
    /// HTTP status code aligned with the response payload.
    pub fn status_code(&self) -> u16 {
        match self {
            SignalEndpointResponse::Accepted(_) => 202,
            SignalEndpointResponse::Error(err) => match err.error.as_str() {
                "invalid_signal" | "invalid_correlation_id" => 400,
                _ => 500,
            },
        }
    }
}

/// Structured endpoint log event emitted after request processing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalEndpointLogEvent {
    /// Resolved short signal token.
    pub signal: String,
    /// Optional request reason.
    pub reason: Option<String>,
    /// Optional correlation identifier.
    pub correlation_id: Option<String>,
    /// Optional source IP from HTTP metadata.
    pub source_ip: Option<String>,
    /// Optional authenticated identity from HTTP metadata.
    pub authenticated_identity: Option<String>,
    /// Outcome status: `accepted` or `error`.
    pub status: String,
    /// Optional error code when status is `error`.
    pub error: Option<String>,
}

/// Fulmen `POST /admin/signal` request and HTTP adapter.
///
/// Validates incoming signal requests against the catchable admin signal set,
/// normalizes correlation IDs, emits structured [`SignalEndpointLogEvent`]
/// notifications, and invokes a caller-supplied dispatcher callback with the
/// canonical catalog signal id (`"hup"`, `"term"`, etc.).
///
/// Authentication, TLS, and rate-limiting stay with the caller's HTTP server.
#[derive(Clone)]
pub struct AdminSignalEndpoint {
    dispatcher: Arc<AdminSignalDispatchFn>,
    endpoint_logger: Arc<Mutex<Option<Arc<EndpointLogFn>>>>,
}

impl AdminSignalEndpoint {
    /// Create a new `/admin/signal` endpoint adapter backed by `dispatcher`.
    pub fn new<F>(dispatcher: F) -> Self
    where
        F: Fn(&'static str) -> Result<(), String> + Send + Sync + 'static,
    {
        Self {
            dispatcher: Arc::new(dispatcher),
            endpoint_logger: Arc::new(Mutex::new(None)),
        }
    }

    /// Install a structured logger callback for endpoint events.
    pub fn set_endpoint_logger<F>(&self, logger: F)
    where
        F: Fn(&SignalEndpointLogEvent) + Send + Sync + 'static,
    {
        let mut guard = self
            .endpoint_logger
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = Some(Arc::new(logger));
    }

    /// Clear any installed endpoint logger callback.
    pub fn clear_endpoint_logger(&self) {
        let mut guard = self
            .endpoint_logger
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = None;
    }

    /// Process a `POST /admin/signal` request with default empty metadata.
    pub fn handle_admin_signal_request(
        &self,
        request: SignalEndpointRequest,
    ) -> SignalEndpointResponse {
        self.handle_admin_signal_request_with_metadata(request, SignalEndpointMetadata::default())
    }

    /// Process a `POST /admin/signal` request body with HTTP-derived metadata.
    pub fn handle_admin_signal_request_with_metadata(
        &self,
        request: SignalEndpointRequest,
        metadata: SignalEndpointMetadata,
    ) -> SignalEndpointResponse {
        let Some((token, signal_id)) = parse_admin_signal(&request.signal) else {
            let error = SignalEndpointErrorResponse {
                status: "error".to_string(),
                error: "invalid_signal".to_string(),
                message: format!(
                    "Signal '{}' is not recognized. Valid signals: {}",
                    request.signal.trim(),
                    ADMIN_ENDPOINT_SIGNAL_TOKENS.join(", ")
                ),
            };
            self.emit_endpoint_log_event(SignalEndpointLogEvent {
                signal: request.signal.trim().to_ascii_uppercase(),
                reason: request.reason,
                correlation_id: request.correlation_id,
                source_ip: metadata.source_ip,
                authenticated_identity: metadata.authenticated_identity,
                status: "error".to_string(),
                error: Some("invalid_signal".to_string()),
            });
            return SignalEndpointResponse::Error(error);
        };

        let correlation_id =
            match normalize_endpoint_correlation_id(request.correlation_id.as_deref()) {
                Ok(value) => value,
                Err(message) => {
                    let error = SignalEndpointErrorResponse {
                        status: "error".to_string(),
                        error: "invalid_correlation_id".to_string(),
                        message,
                    };
                    self.emit_endpoint_log_event(SignalEndpointLogEvent {
                        signal: token.to_string(),
                        reason: request.reason,
                        correlation_id: request.correlation_id,
                        source_ip: metadata.source_ip,
                        authenticated_identity: metadata.authenticated_identity,
                        status: "error".to_string(),
                        error: Some("invalid_correlation_id".to_string()),
                    });
                    return SignalEndpointResponse::Error(error);
                }
            };

        if let Err(err_msg) = (self.dispatcher)(signal_id) {
            let error = SignalEndpointErrorResponse {
                status: "error".to_string(),
                error: "dispatch_failed".to_string(),
                message: err_msg,
            };
            self.emit_endpoint_log_event(SignalEndpointLogEvent {
                signal: token.to_string(),
                reason: request.reason,
                correlation_id,
                source_ip: metadata.source_ip,
                authenticated_identity: metadata.authenticated_identity,
                status: "error".to_string(),
                error: Some("dispatch_failed".to_string()),
            });
            return SignalEndpointResponse::Error(error);
        }

        let accepted = SignalEndpointAccepted {
            status: "accepted".to_string(),
            signal: token.to_string(),
            correlation_id: correlation_id.clone(),
            message: "Signal will be processed asynchronously".to_string(),
        };

        self.emit_endpoint_log_event(SignalEndpointLogEvent {
            signal: accepted.signal.clone(),
            reason: request.reason,
            correlation_id,
            source_ip: metadata.source_ip,
            authenticated_identity: metadata.authenticated_identity,
            status: "accepted".to_string(),
            error: None,
        });

        SignalEndpointResponse::Accepted(accepted)
    }

    /// Thin HTTP adapter for `POST /admin/signal`.
    ///
    /// No server crate: the caller supplies method, path, and body. Returns
    /// `(status_code, json_body)`. Other methods/paths are 405/404.
    ///
    /// Authentication, TLS, and rate-limit (401/403/429) stay with the caller.
    /// Requires the `json` feature (`serde_json`); `foundry-core` alone does
    /// not enable this method.
    #[cfg(feature = "json")]
    pub fn handle_admin_signal_http(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        metadata: SignalEndpointMetadata,
    ) -> (u16, String) {
        let path = path.split('?').next().unwrap_or(path);
        if path != "/admin/signal" {
            return (
                404,
                r#"{"status":"error","error":"not_found","message":"not found"}"#.to_string(),
            );
        }
        if !method.eq_ignore_ascii_case("POST") {
            return (
                405,
                r#"{"status":"error","error":"method_not_allowed","message":"POST required"}"#
                    .to_string(),
            );
        }
        let request = match serde_json::from_slice::<SignalEndpointRequest>(body) {
            Ok(req) => req,
            Err(err) => {
                let resp = SignalEndpointErrorResponse {
                    status: "error".to_string(),
                    error: "invalid_json".to_string(),
                    message: err.to_string(),
                };
                return (
                    400,
                    serde_json::to_string(&resp).unwrap_or_else(|_| "{}".to_string()),
                );
            }
        };
        let response = self.handle_admin_signal_request_with_metadata(request, metadata);
        let status = response.status_code();
        let body = match response {
            SignalEndpointResponse::Accepted(ok) => serde_json::to_string(&ok),
            SignalEndpointResponse::Error(err) => serde_json::to_string(&err),
        }
        .unwrap_or_else(|_| "{}".to_string());
        (status, body)
    }

    fn emit_endpoint_log_event(&self, event: SignalEndpointLogEvent) {
        let logger = self
            .endpoint_logger
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        if let Some(logger) = logger {
            logger(&event);
        }
    }
}

fn parse_admin_signal(raw: &str) -> Option<(&'static str, &'static str)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .strip_prefix("SIG")
        .or_else(|| trimmed.strip_prefix("sig"))
        .or_else(|| {
            if trimmed.len() >= 3 && trimmed[..3].eq_ignore_ascii_case("sig") {
                Some(&trimmed[3..])
            } else {
                None
            }
        })
        .unwrap_or(trimmed);
    ADMIN_ENDPOINT_SIGNALS
        .iter()
        .copied()
        .find(|(token, _)| token.eq_ignore_ascii_case(normalized))
}

#[cfg(feature = "foundry-correlation")]
fn normalize_endpoint_correlation_id(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    crate::foundry::correlation::parse(trimmed)
        .map(|id| Some(id.to_string()))
        .map_err(|err| format!("Correlation ID is invalid UUIDv7: {err}"))
}

#[cfg(not(feature = "foundry-correlation"))]
fn normalize_endpoint_correlation_id(raw: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    Ok(Some(trimmed.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn sysprims_policy_and_reducer_reexported() {
        let dt = DoubleTap::from_catalog().expect("catalog double_tap defaults");
        assert_eq!(dt.window_ms, 2000);
        assert_eq!(dt.exit_code, 130);

        let policy = Policy::new(&["int", "term", "hup"], Some(dt), GraceMs::default())
            .expect("valid policy");
        let mut state = State::new();
        let effects = reduce(
            &mut state,
            Event::Signal {
                id: "hup",
                now_ms: 10,
            },
            &policy,
        )
        .expect("reduce hup");
        assert_eq!(state.phase(), Phase::Running);
        assert!(effects.contains(&Effect::Deliver { signal: "hup" }));
    }

    #[test]
    fn admin_endpoint_dispatches_and_logs() {
        let dispatched = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let d = Arc::clone(&dispatched);
        let endpoint = AdminSignalEndpoint::new(move |sig| {
            d.lock().unwrap().push(sig);
            Ok(())
        });

        let logged = Arc::new(Mutex::new(Vec::<SignalEndpointLogEvent>::new()));
        let l = Arc::clone(&logged);
        endpoint.set_endpoint_logger(move |ev| {
            l.lock().unwrap().push(ev.clone());
        });

        let resp = endpoint.handle_admin_signal_request(SignalEndpointRequest {
            signal: "SIGHUP".to_string(),
            reason: Some("reload".to_string()),
            correlation_id: None,
        });
        assert_eq!(resp.status_code(), 202);
        assert_eq!(*dispatched.lock().unwrap(), vec!["hup"]);
        assert_eq!(logged.lock().unwrap().len(), 1);
        assert_eq!(logged.lock().unwrap()[0].signal, "HUP");
    }

    #[test]
    fn admin_endpoint_rejects_kill_and_unknown() {
        let endpoint = AdminSignalEndpoint::new(|_| Ok(()));
        for bad in ["KILL", "SIGKILL", "PIPE", "ALRM", "   ", "NOPE"] {
            let resp = endpoint.handle_admin_signal_request(SignalEndpointRequest {
                signal: bad.to_string(),
                reason: None,
                correlation_id: None,
            });
            assert_eq!(resp.status_code(), 400, "signal={bad}");
        }
    }

    #[test]
    fn admin_endpoint_reports_dispatch_failure_as_500() {
        let endpoint = AdminSignalEndpoint::new(|_| Err("queue full".to_string()));
        let resp = endpoint.handle_admin_signal_request(SignalEndpointRequest {
            signal: "HUP".to_string(),
            reason: None,
            correlation_id: None,
        });
        assert_eq!(resp.status_code(), 500);
        match resp {
            SignalEndpointResponse::Error(err) => {
                assert_eq!(err.error, "dispatch_failed");
                assert_eq!(err.message, "queue full");
            }
            other => panic!("expected error, got {other:?}"),
        }
    }
}
