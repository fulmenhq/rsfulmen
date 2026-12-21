# rsfulmen Integration Guide

**For library consumers.** This guide shows how to add rsfulmen to a Rust application
and pick the features you actually need. Behaviour contracts come from
[Crucible](https://github.com/fulmenhq/crucible) (embedded snapshot **v0.5.1**).
gofulmen and tsfulmen are worked examples of the same contracts; Rust APIs are
idiomatic (`Result`, feature flags, rustdoc) and are not a Go-shaped port.

For contributor / SSOT tooling, see [GONEAT.md](GONEAT.md). For the module catalog
and feature-gate trade-offs, see [rsfulmen-overview.md](rsfulmen-overview.md).

## What is rsfulmen?

rsfulmen is the **Rust helper library** for the Fulmen ecosystem:

- **Foundry catalogs** — exit codes, HTTP statuses, country codes, signals, MIME types, patterns
- **Config paths** — XDG-compliant config/data/cache directories
- **Logging** — Simple (human) and Structured (JSON) profiles from the Crucible observability standard
- **Pathfinder** — safe filesystem discovery with glob filters and repo-root detection
- **Fulhash** — portable `algo:hex` digests (xxh3-128 default, SHA-256)
- **Crucible access** — embedded schemas, standards, and metadata via a single crate

Catalog data is embedded at compile time. There is no runtime network call for
reference data.

## Installation

Add to `Cargo.toml`. Default features match a full helper-library install.

```toml
[dependencies]
rsfulmen = "0.2"
```

### Minimal / feature-gated installs

Keep the core crate lean. Enable only what you use:

```toml
[dependencies]
# Catalogs only (signals, exit-codes, countries, HTTP statuses)
rsfulmen = { version = "0.2", default-features = false, features = ["foundry-core"] }

# Catalogs + XDG paths
rsfulmen = { version = "0.2", default-features = false, features = ["foundry-core", "config"] }

# Host-binary identity from an application build.rs (not a runtime feature)
rsfulmen = { version = "0.2", default-features = false, features = ["host-identity-producer"] }
```

See the feature matrix in the [README](../README.md#feature-flags).

## Quick start

```rust
use rsfulmen::config::{get_app_config_dir, get_fulmen_config_dir};
use rsfulmen::foundry::exit_codes::{lookup_exit_code, EXIT_CONFIG_INVALID};
use rsfulmen::logging::{self, Severity};

fn main() {
    let log = logging::new_cli("myapp", Severity::Info);
    log.info("service started", &[("config", &format!("{:?}", get_app_config_dir("myapp")))]);

    let fulmen_dir = get_fulmen_config_dir();
    log.info("fulmen config dir", &[("path", &format!("{:?}", fulmen_dir))]);

    let code = lookup_exit_code(EXIT_CONFIG_INVALID).expect("catalog embed");
    log.info("canonical exit", &[("name", code.name), ("code", "20")]);
}
```

## Available modules

### Config (`config`)

XDG Base Directory paths for the current platform. Fulmen ecosystem tools share
`~/.config/fulmen` (Linux); macOS and Windows use the platform equivalents.

```rust
use rsfulmen::config::{get_app_config_dir, get_fulmen_config_dir, get_xdg_base_dirs};

let app = get_app_config_dir("myapp");
let fulmen = get_fulmen_config_dir();
let xdg = get_xdg_base_dirs();
```

Environment-variable overlays live under `rsfulmen::config::env` (`EnvVarSpec`,
`load_env_overrides_with_report`). Three-layer loading is the `three-layer-config`
feature.

Public `config::merge` / `config::deep_copy` operate on `rsfulmen::yaml::Value`
(re-exported from memory-safe `yamlprims`): mappings merge recursively,
sequences replace, and `null` deletes a mapping key. Inputs are borrowed; the
result does not alias them.

Note on equality and limits: `rsfulmen::yaml::Value` / `Node` carry source
spans, so `==` is span-sensitive across separately parsed documents; use
`rsfulmen::yaml::key_eq` for span-insensitive semantic equality. Default
`yamlprims` limits (8 MiB input, 250,000 nodes / 100,000 expanded nodes, 64 MiB
owned memory, nesting depth 128) apply to user-supplied YAML config files.

```rust
use rsfulmen::config::{deep_copy, merge};
use rsfulmen::yaml::{key_eq, load_value};

let base = load_value("a: 1\nnested: {x: 1}").unwrap();
let overlay = load_value("nested: {y: 2}\nb: null").unwrap();
let merged = merge(&base, &overlay);
let copy = deep_copy(&merged);
assert!(key_eq(&merged, &copy));
```

### Foundry catalogs (`foundry` / `foundry-core`)

Same catalog data as gofulmen / tsfulmen / pyfulmen, from Crucible v0.5.1.

```rust
use rsfulmen::foundry::country_codes::lookup_by_alpha2;
use rsfulmen::foundry::exit_codes::{EXIT_SUCCESS, lookup_exit_code};
use rsfulmen::foundry::http_statuses::{is_success, lookup_status};

let usa = lookup_by_alpha2("US").unwrap();
let ok = lookup_status(200).unwrap();
assert!(is_success(201));
assert_eq!(lookup_exit_code(EXIT_SUCCESS).unwrap().name, "EXIT_SUCCESS");
```

Optional foundry extras (each adds deps):

| Feature               | Adds                          |
| --------------------- | ----------------------------- |
| `foundry-mime-types`  | `serde_json`                  |
| `foundry-patterns`    | `regex`, `glob`               |
| `foundry-correlation` | `uuid` (UUIDv7 correlation IDs) |

Catalog-driven extras on `foundry-core` (Crucible v0.5.1):
`simplified_modes::map_to_simplified`, `exit_codes::map_bsd_to_fulmen`,
and signal-resolution fixtures for `resolve_signal` / `match_signal_names`.

### Logging (`logging`)

Crucible observability profiles. `Simple` is human-readable on stderr;
`Structured` is JSON lines.

```rust
use rsfulmen::logging::{self, Severity};

let log = logging::new_cli("myapp", Severity::Info);
log.info("request handled", &[("path", "/health"), ("status", "200")]);

let req = log.with_fields(&[("request_id", "abc-123")]);
req.warn("slow query", &[("duration_ms", "523")]);
```

Library crates should accept an optional logger (or a `Severity::None` no-op)
rather than installing a global logger.

### Pathfinder (`pathfinder`)

Safe discovery with glob include/exclude, traversal protection, and repository
root detection.

`find_repository_root` is the historical `.git`-only unbounded `Option` walk.
`discover_repository_root` is the bounded marker API: markers, max depth
(default 10), home or explicit ancestor ceiling, and structured errors.
`HOME=/` or `/root` falls back to the current working directory. A home
that is not an ancestor stops with `BoundaryReached`. PathConstraint /
RespectConstraints is deferred; pass `boundary` instead.
The default `follow_symlinks: false` mode rejects `..` components in start and
boundary paths and hides repository markers behind symlinked directories below
the ceiling. Aliases at or above the ceiling remain allowed.

```rust
use rsfulmen::pathfinder::{
    discover_repository_root, find_repository_root, RepositoryRootOptions,
};
use std::path::Path;

let _ = find_repository_root(Path::new("."));

let opts = RepositoryRootOptions::with_markers([".git", "Cargo.toml"]);
let _ = discover_repository_root(Path::new("."), &opts);
```

### Fulhash (`fulhash`)

Portable `algo:hex` digests shared with gofulmen / tsfulmen / pyfulmen.
Algorithms: xxh3-128 (default), sha256, crc32 (IEEE), crc32c (Castagnoli).
`multi_hash` / `multi_hash_reader` compute several digests in one pass.
CRC and xxHash detect accidental corruption only; they are not an
authenticity check. For adversarial inputs use SHA-256 with an
authenticated expected digest, a signature, or a MAC.

Serialized `Algorithm` values emit catalog ids. v0.2.1 tags `Xxh3_128`
and `Sha256` still deserialize. `Digest` is constructed with
`Digest::new` (length-checked) or the hash APIs.

```rust
use rsfulmen::fulhash::{self, Algorithm};

let digest = fulhash::hash_string("hello", None).unwrap();
assert!(fulhash::verify(b"hello", &digest));

let many = fulhash::multi_hash(b"hello", &[Algorithm::Sha256, Algorithm::Crc32]).unwrap();
assert_eq!(many.len(), 2);
```

### Signals (`foundry-core`)

Signal catalog lookups and runtime signal management delegate directly to
`sysprims-catalog` (compiled-in static tables; no runtime YAML parsing) and
`sysprims-signal` (`SignalManager`, `Policy`, `DoubleTap`, `GraceMs`,
`ExitAdapter`, `Diagnostic`, and `guard`).

Key runtime guarantees from `sysprims-signal`:

- **Explicit policy**: `Policy::default()` subscribes to `int` and `term` with
  no double-tap and no grace deadlines. Opt in to double-tap
  (`DoubleTap::from_catalog()`) and per-signal shutdown grace periods
  (`GraceMs { int: Some(5_000), term: Some(30_000) }`) via `Policy::new(...)`.
- **Explicit force-exit**: The core manager never calls `std::process::exit`
  unless you install `ExitAdapter::Process` (or `ExitAdapter::Custom(...)`)
  via `SignalManager::set_exit_adapter`. Without an adapter, grace expiry and
  double-tap emit `Diagnostic::ForceExitRequested` without exiting the process.
- **Panic isolation**: Handler and shutdown-hook panics are isolated on the
  callback worker and reported as typed `Diagnostic::HandlerPanicked` /
  `Diagnostic::HookPanicked` events without retaining panic payload text.
- **Terminal lifecycle**: Call `start()` to register OS handlers, `wait()` to
  block until stopped, and `stop()` (or a cloneable `StopHandle`) to stop. A
  stopped manager is never restarted; create a new `SignalManager` instead.

`POST /admin/signal` is provided by `AdminSignalEndpoint` (a request helper,
not an HTTP server). Auth, TLS, and rate-limiting stay with the caller. The
JSON/HTTP adapter (`AdminSignalEndpoint::handle_admin_signal_http`) requires
the `json` feature; `foundry-core` alone keeps the typed
`handle_admin_signal_request` path free of `serde_json`.

```rust
use rsfulmen::signals::{
    fulmen_default_manager, AdminSignalEndpoint, SignalEndpointRequest,
};

// Standard Fulmen defaults: int + term (+ hup on Unix), catalog double-tap,
// 5s INT / 30s TERM grace, and ExitAdapter::Process installed.
let manager = fulmen_default_manager().unwrap();
#[cfg(unix)]
let _reg = manager.handle("hup", |_sig| { /* reload config */ }).unwrap();
manager.on_shutdown(|| { /* cleanup */ });

// Typed POST /admin/signal helper (foundry-core); HTTP adapter requires `json`.
let endpoint = AdminSignalEndpoint::new(|_sig_id| Ok(()));
let _ = endpoint.handle_admin_signal_request(SignalEndpointRequest {
    signal: "HUP".into(),
    reason: Some("reload".into()),
    correlation_id: None,
});
```

#### Migrating from 0.3.x

**Important:** In v0.4.0, `Policy::default()` and `SignalManager::new(...)`
**do not force-exit**. `Policy::default()` subscribes to `int` and `term` with
no grace deadlines and no double-tap, and `SignalManager` never calls
`std::process::exit` unless an `ExitAdapter` is installed. An application that
only updates the constructor from 0.3.x to 0.4.0 stops force-exiting with no
compile-time or runtime error.

To restore the pre-0.4.0 Fulmen force-exit grace defaults (30s `SIGTERM` grace
→ exit `143`, 5s `SIGINT` grace → exit `130`, `SIGHUP` on Unix), use
`fulmen_default_manager()` (or `SignalManager::new(fulmen_default_policy()?)`
when installing a custom `ExitAdapter` for tests or embedding). Catalog
double-tap for `SIGINT` (`2s`, exit `130`) is enabled by default because the
Fulmen signal standard requires it; build an explicit `Policy` with
`double_tap: None` if you want grace deadlines without double-tap:

```rust
// Before (rsfulmen 0.3.x):
// let manager = SignalManager::new();
// manager.on_shutdown(|| { /* cleanup */ Ok(()) });
// manager.on_reload(|| { /* reread config */ Ok(()) });
// manager.listen()?;

// After (rsfulmen 0.5.0+):
use rsfulmen::signals::fulmen_default_manager;

let manager = fulmen_default_manager().unwrap();
manager.on_shutdown(|| { /* cleanup */ });
#[cfg(unix)]
let _reg = manager.handle("hup", |_sig| { /* reread config */ }).unwrap();
// manager.start()?;
// manager.wait();
```

### Telemetry (`telemetry-metrics`)

JSON events are canonical. Prometheus text is a derived scrape format — this
crate does not listen on `/metrics`. HTTP helpers record the `http_*` taxonomy
and normalize raw paths (`/users/42` → `/users/:id`).

```rust
use rsfulmen::telemetry_metrics::{HttpRecord, HttpRecorder, Metrics};

let metrics = Metrics::new();
let http = HttpRecorder::new(metrics.clone(), "api").with_sizes();
let _inflight = http.enter().unwrap();
http.record(
    HttpRecord::new("GET", "/users/42", 200)
        .duration_ms(12.0)
        .sizes(128, 256),
)
.unwrap();
let _ = metrics.export_prometheus_text().unwrap();
```

Duration histograms use **seconds**. `HttpRecord::duration_ms` divides by 1000.

### Crucible metadata (`crucible`)

```rust
use rsfulmen::crucible;

let meta = crucible::metadata();
println!("crucible {}", meta.version);
```

Embedded snapshot is **v0.5.1**. Query `crucible::version()` at runtime rather
than hard-coding the pin in application logic.

### Other modules

| Feature              | Module                   | Typical use                          |
| -------------------- | ------------------------ | ------------------------------------ |
| `error-handling`     | `error_handling`         | Canonical error envelope             |
| `telemetry-metrics`  | `telemetry_metrics`      | JSON / Prometheus text + HTTP helpers |
| `appidentity`        | `appidentity`            | `.fulmen/app.yaml` upward search     |
| `ascii`              | `ascii`                  | Display width, box drawing           |
| `similarity`         | `similarity`             | Fuzzy match / "did you mean?"        |
| `schema-validation`  | `schema_validation`      | Offline JSON Schema (Draft 2020-12)  |
| `fulencode`          | `fulencode`              | Encode/decode, NFC, BOM              |
| `fulpack`            | `fulpack`                | tar/zip inspect/create/extract       |
| `docscribe`          | `docscribe`              | Markdown frontmatter                 |
| `host-identity-producer` | `buildinfo::producer` | Stamp host identity from `build.rs` |

## Integration patterns

### CLI

Redaction is fully supported and **off by default**. `new_cli` / `new` use an
empty middleware chain. Enable it by attaching `RedactSecretsMiddleware` first:

```rust
use rsfulmen::logging::{self, MiddlewareChain, RedactSecretsMiddleware, Severity};

fn main() {
    let log = logging::new_cli("my-tool", Severity::Info);
    let chain = MiddlewareChain::new().with(RedactSecretsMiddleware::defaults().unwrap());
    let log = log.with_middleware_chain(chain);
    if let Err(err) = run(&log) {
        log.error("command failed", &[("error", &err.to_string())]);
        std::process::exit(1);
    }
}

fn run(log: &rsfulmen::logging::Logger) -> Result<(), Box<dyn std::error::Error>> {
    log.info("ready", &[]);
    Ok(())
}
```

### Library crate

Do not create a process-wide logger inside a library. Accept one, or stay silent:

```rust
use rsfulmen::logging::{self, Logger, Severity};

pub struct Client {
    log: Logger,
}

impl Client {
    pub fn new(log: Option<Logger>) -> Self {
        Self {
            log: log.unwrap_or_else(|| logging::new_cli("mylib", Severity::None)),
        }
    }
}
```

### Host binary identity

Product CLIs should report **the binary they are**, not rsfulmen's git. In the
application `build.rs`, depend with `default-features = false` and
`features = ["host-identity-producer"]`, then call
`rsfulmen::buildinfo::producer::emit_host_identity()`. At runtime:

```rust
let info = rsfulmen::host_identity!();
println!("{}", info.format_basic("mycli"));
```

`host_identity!()` is compile-stamp-only. Missing stamps use documented defaults
and never read process `FULMEN_HOST_*`.

## Configuration locations

**Fulmen ecosystem tools** share the Fulmen directory:

```rust
let shared = rsfulmen::config::get_fulmen_config_dir();
```

**Independent applications** use their own app name:

```rust
let config = rsfulmen::config::get_app_config_dir("myapp");
let data = rsfulmen::config::get_app_data_dir("myapp");
let cache = rsfulmen::config::get_app_cache_dir("myapp");
```

## Best practices

1. **Feature-gate** — depend on `foundry-core` (or a short list) unless you need the default set.
2. **Prefer structured fields** — `log.info("msg", &[("key", "value")])` over interpolated strings.
3. **Use catalog constants** — `EXIT_CONFIG_INVALID` rather than a magic `20`, so alerting matches Go/TS/Python.
4. **Validate user paths** with pathfinder rather than concatenating strings.
5. **Log Crucible version** on service startup (`crucible::version()`).
6. **Do not** treat rsfulmen as a global process manager. Signals, logging, and identity are façades you compose.

## Troubleshooting

### Feature not found / module missing

The type lives behind a Cargo feature. Check the [feature matrix](../README.md#feature-flags)
and enable it explicitly when using `default-features = false`.

### Catalog mismatch with gofulmen / tsfulmen

Confirm the embedded Crucible version:

```rust
assert!(rsfulmen::crucible::version().contains("0.5.1"));
```

All language foundations should embed the same Crucible tag for catalog parity.

### Config directory not where you expect

Config paths follow the platform conventions documented in
[Fulmen Config Paths](crucible-rs/standards/config/fulmen-config-paths.md).
Resolution is std-only (no `dirs` crate). Absolute `XDG_*` environment
variables win on every platform; otherwise Unix, macOS, and Windows fallbacks
from that table apply.

## Support

- Issues: https://github.com/fulmenhq/rsfulmen/issues
- Crucible SSOT: https://github.com/fulmenhq/crucible
- Sister libraries: [gofulmen](https://github.com/fulmenhq/gofulmen),
  [tsfulmen](https://github.com/fulmenhq/tsfulmen),
  [pyfulmen](https://github.com/fulmenhq/pyfulmen)

## Next steps

1. Add `rsfulmen` with the smallest feature set that covers your use case.
2. Read rustdoc (`cargo doc --open --package rsfulmen`) for the modules you enabled.
3. If you contribute to rsfulmen itself, see [GONEAT.md](GONEAT.md) and
   [development/operations.md](development/operations.md).
