# Release Notes

This document tracks release notes for rsfulmen releases.

> **Convention**: Keep only the latest 3 releases here to prevent file bloat. Older releases are archived in `docs/releases/`.

## [0.5.0] - 2026-12-21

### Memory-safe YAML (`yamlprims`), Fulmen default signal policy helper, and release tooling

**Release Type**: Minor Release (Breaking)

#### Overview

Minor release. MSRV remains 1.88. Embedded Crucible remains v0.5.1. Retires
`serde_yaml_ng` and `unsafe-libyaml` completely in favor of memory-safe
`yamlprims =0.5.0` (`#![forbid(unsafe_code)]`), adds
`fulmen_default_policy()` / `fulmen_default_manager()` helpers, and hardens
GitHub and crates.io release publishing.

#### Highlights

- **Zero `libyaml` / zero `unsafe` YAML.** All YAML parsing, merging, and
  JSON projection uses `yamlprims =0.5.0`, with public YAML types and
  helpers exposed through `rsfulmen::yaml`. `serde_yaml`, `serde_yaml_ng`,
  and `unsafe-libyaml` are removed and banned in `deny.toml`.
- **Direct JSON projection.** `rsfulmen::yaml::value_to_json` (requires
  `json` feature) projects YAML trees iteratively with depth cap 128,
  decimal-string integer keys (with collision detection), and typed
  `JsonProjectionError`. `config::three_layer` validates merged trees
  directly without a YAML emit/re-parse round-trip.
- **Fulmen default signal policy helper.**
  `rsfulmen::signals::fulmen_default_policy()` and
  `fulmen_default_manager()` restore pre-0.4.0 force-exit grace defaults
  (`5_000ms` `SIGINT` → exit `130`, `30_000ms` `SIGTERM` → exit `143`,
  `SIGHUP` on Unix) with catalog `SIGINT` double-tap enabled.
- **Release tooling hardening.** `scripts/release-publish.sh` publishes from
  `docs/releases/<tag>.md` with `--title <tag>`; `make release-publish-crate`
  delivers crates.io credentials through a scoped provider bound to the
  signed tag at `HEAD` and `.crate` SHA-256.

#### Breaking Changes

- Public YAML types migrated from `serde_yaml` (`serde_yaml_ng`) to
  `rsfulmen::yaml` (`yamlprims =0.5.0`) in `config::{merge,env,three_layer}`,
  `appidentity`, and `docscribe`.
- `rsfulmen::yaml::Value` / `Node` compare source spans under `==`; use
  `rsfulmen::yaml::key_eq` for span-insensitive equality.
- YAML 1.2 Core parsing applies (quote leading-zero strings like `"0644"`
  and numeric/boolean values targeting `String` fields such as
  `version: "1.10"`). See `docs/releases/v0.5.0.md` for full details.

#### Requirements

- **Rust**: 1.88+ (MSRV, unchanged)
- **Crucible**: v0.5.1 (embedded)
- **sysprims**: `sysprims-catalog` `0.7.0`, `sysprims-signal` `0.7.0`
- **yamlprims**: `=0.5.0`

---

## [0.4.0] - 2026-12-19

### Process catalogs and signal manager on sysprims 0.7.0

**Release Type**: Minor Release (Breaking)

#### Overview

Minor release. MSRV remains 1.88. Embedded Crucible remains v0.5.1.
Process reference catalogs (`foundry::signals`, `foundry::exit_codes`) and
runtime signal management (`signals`) now delegate directly to
`sysprims-catalog` and `sysprims-signal` (`0.7.0`).

#### Highlights

- **Static process catalogs.** `foundry::exit_codes` and `foundry::signals`
  use compiled-in static tables from `sysprims-catalog` (no runtime YAML
  parsing) and target-ABI-verified signal constants from `sysprims-signal`.
- **Direct `sysprims-signal` manager.** `rsfulmen::signals` re-exports
  `SignalManager`, `Policy`, `DoubleTap`, `GraceMs`, `ExitAdapter`,
  `Diagnostic`, `reduce`, and `guard` directly from `sysprims-signal`.
- **Leaner dependency graph.** Drops `signal-hook` and `ctrlc`. `foundry-core`
  remains free of `serde_yaml_ng` and `unsafe-libyaml`.
- **Admin endpoint adapter.** `POST /admin/signal` validation, logging, and
  HTTP framing now live in `rsfulmen::signals::AdminSignalEndpoint` with an
  explicit dispatcher callback and UTF-8-safe signal token parsing.
- **Lockfile refresh.** Updates `serde` (`1.0.230`), `serde_json`
  (`1.0.157`), and `pin-project-lite` (`0.2.19`).

#### Breaking Changes

- `foundry::exit_codes` and `foundry::signals` re-export `sysprims-catalog`
  types (`ExitCode::category` is `&'static str`, platform helpers accept
  `Platform`, BSD helpers return `Option<&'static MappedCode>`).
- `signals::SignalManager` is now `sysprims_signal::manager::SignalManager`
  (`Policy`-configured, `start()`/`wait()`/`stop()`, explicit
  `ExitAdapter::Process` required for `std::process::exit`).
- `POST /admin/signal` moved from `SignalManager` to `AdminSignalEndpoint`.
- `signals::testing::SignalInjector` removed (use `signals::reduce`).

#### Requirements

- **Rust**: 1.88+ (MSRV, unchanged)
- **Crucible**: v0.5.1 (embedded)
- **sysprims**: `sysprims-catalog` `0.7.0`, `sysprims-signal` `0.7.0`

---

## [0.3.1] - 2026-11-23

### foundry-core on yamlprims, Crucible v0.5.1, hardening

**Release Type**: Patch Release

#### Overview

Patch release. MSRV remains 1.88. The embedded Crucible catalog is now
v0.5.1. 0.3.1 is the first 0.3 release on crates.io.

#### Highlights

- **foundry-core without libyaml.** The embedded catalogs load with
  `yamlprims`. Builds that enable only `foundry-core` no longer depend on
  `serde_yaml_ng` or `unsafe-libyaml`. Default and `full` feature sets and
  the public API are unchanged.
- **Crucible v0.5.1.** SSOT assets and `CRUCIBLE_VERSION` report v0.5.1.
  The foundry catalogs are unchanged.
- **Signals.** A second SIGINT inside the double-tap window now calls the
  `set_force_exit` hook with the double-tap exit code. Without a hook it
  still calls `process::exit`.
- **fulpack.** Extract and verify reject entry names with a drive letter in
  any segment as absolute paths on every platform, and extract rejects any
  joined path outside the destination.
- **Redaction.** `Authorization`, `Proxy-Authorization`, and `Cookie` /
  `Set-Cookie` values are redacted to the end of the line. Long secret keys
  also match as field-name suffixes. Route normalization maps email-shaped
  and token-shaped segments.
- **Config and logging.** Boolean env parse errors omit the raw input.
  Simple-profile lines escape control characters and Unicode line
  separators.

#### Behavior Change

- Double-tap force exit goes through `set_force_exit` when a hook is set
  (0.3.0 always called `process::exit`).

#### Requirements

- **Rust**: 1.88+ (MSRV, unchanged)
- **Crucible**: v0.5.1 (embedded)

---
