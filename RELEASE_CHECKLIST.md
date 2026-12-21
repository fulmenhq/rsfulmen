# Release Checklist (rsfulmen)

rsfulmen is a pure library crate: releases are primarily **signed git tags** (`vX.Y.Z`) consumed via
crates.io. We do not ship binaries.

This checklist follows the shared ecosystem pattern (gofulmen/pyfulmen/tsfulmen/rsfulmen) codified in Crucible.

## Variables (Quick Reference)

- `RSFULMEN_RELEASE_TAG`: optional override tag (recommended for manual release commands; e.g. `v0.1.30`)
  - If unset, scripts default to `v$(cat VERSION)`.
  - `make release-publish` accepts it only when `make release-guard-tag-version` passes (the tag must match `VERSION`).
- `RSFULMEN_RELEASE_DIST`: optional directory for attestation assets (default `dist/release`)
- `RSFULMEN_TAGGER_NAME`: **required** annotated-tag tagger name for `make release-tag`, `make release-verify-tag` and `make release-publish`
- `RSFULMEN_TAGGER_EMAIL`: **required** annotated-tag tagger email for those targets; must be a verified email on the GitHub account that holds the signing public key
- `RSFULMEN_GPG_HOMEDIR`: recommended dedicated signing keyring directory (separate from personal `~/.gnupg`)
- `RSFULMEN_PGP_KEY_ID`: optional key id/email/fingerprint for signing
- `RSFULMEN_MINISIGN_KEY`: optional minisign secret key path (creates a sidecar signature for the tag attestation)
- `RSFULMEN_MINISIGN_PUB`: minisign public key path. Optional for `make release-tag` / `make release-verify-tag`. Required by `make release-publish` so the attestation is verified before upload.
- `RSFULMEN_RELEASE_REMOTE`: remote whose tag `make release-publish` compares with the local tag (default `origin`)
- `RSFULMEN_RELEASE_REPO`: `owner/name` published to. Required when the remote URL is an SSH host alias that does not contain `github.com` (this repository: `export RSFULMEN_RELEASE_REPO=fulmenhq/rsfulmen`). When unset, publish derives the repository from a `github.com` remote URL and otherwise stops before upload. The value must match that remote. `GH_REPO`/`GH_HOST` must not select anything else. Push the tag to the remote before `make release-publish`.
- `RSFULMEN_CARGO_TOKEN_FILE`: **required** for `make release-publish-crate`; absolute path to a readable, owner-only (`chmod 0600`), non-empty regular file (not a symlink) holding the crates.io publish token. `CARGO_REGISTRY_TOKEN`, `CARGO_REGISTRIES_CRATES_IO_TOKEN`, `CARGO_REGISTRY_DEFAULT`, and `CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE` must be unset so publication is pinned to `crates-io` and the token reaches Cargo only through the scoped credential provider. `make release-publish-crate` also verifies the signed tag at `HEAD` and its authorized signing key (`RSFULMEN_TAGGER_NAME` / `RSFULMEN_TAGGER_EMAIL`, `RSFULMEN_PGP_KEY_ID`, `RSFULMEN_GPG_HOMEDIR`).
- `RSFULMEN_ALLOW_NON_MAIN=1`: optional override to tag from a non-`main` branch (not recommended)
- `RSFULMEN_ALLOW_UNTAGGED=1`: skip tag requirement in guard check (for local dry-runs only). Both `make release-publish` and `make release-publish-crate` reject this override.

Note: `RSFULMEN_RELEASE_TAG` is not a secret and typically isn't stored in encrypted env bundles.

## Pre-Release

- [ ] Optional: start from a clean slate (removes `dist/release`):
  ```bash
  make release-clean
  ```
- [ ] `git status` is clean
- [ ] `make sync` completed and provenance reviewed:
  - [ ] `.goneat/ssot/provenance.json` is present/current
  - [ ] `.crucible/metadata/metadata.yaml` is present/current
  - [ ] Run `make release-provenance-check`
- [ ] Quality gates pass: `make check-all`
- [ ] `CHANGELOG.md` updated (Unreleased → new section)
- [ ] Create/update `docs/releases/vX.Y.Z.md` release document
- [ ] Update `RELEASE_NOTES.md` (add new release, rotate oldest per 3-release policy)
- [ ] Set version and propagate to `Cargo.toml`:
  ```bash
  make version-set VERSION=X.Y.Z
  ```
- [ ] Verify version sync:
  ```bash
  make version
  grep '^version = ' Cargo.toml | head -1
  ```
- [ ] Guard: ensure tag/version match:
  ```bash
  make release-guard-tag-version
  ```

## Tagging (Signed Tag Required)

- [ ] Export the required tagger identity (scripts refuse to tag or verify without both):
  ```bash
  export RSFULMEN_TAGGER_NAME
  export RSFULMEN_TAGGER_EMAIL
  ```
- [ ] Ensure interactive GPG signing can prompt for passphrase (recommended):
  ```bash
  export GPG_TTY="$(tty)"
  gpg-connect-agent updatestartuptty /bye
  ```
- [ ] Sanity checks (CI-friendly):
  ```bash
  make release-guard-tag-version
  make release-provenance-check
  ```
- [ ] Create the signed tag (this is _release process_ surface, not app code surface):
  - Signs an annotated git tag for the crate version.
  - Does not upload release assets by default.
  - Does not publish public keys (GitHub verifies signatures using public keys attached to the signer account).
  ```bash
  make release-tag
  ```
- [ ] Verify the signed tag locally:
  ```bash
  make release-verify-tag
  # or:
  git tag -v v$(cat VERSION)
  ```
- [ ] Push:
  ```bash
  git push origin main
  git push origin v$(cat VERSION)
  ```

## Post-Release

- [ ] Publish to crates.io (after tag is pushed):
  ```bash
  export RSFULMEN_CARGO_TOKEN_FILE=/path/to/crates-io.token
  make release-publish-crate
  ```
  **Note:** `make release-publish-crate` packages with `cargo package --locked`, computes the `.crate` archive SHA-256, and invokes `cargo publish --locked --no-verify` with a scoped Cargo credential provider (`scripts/release-cargo-provider.py`) that releases the token only for that exact crate, version, and checksum without echoing it or mutating `~/.cargo/credentials.toml`. Unset `CARGO_REGISTRY_TOKEN` before running. For a pre-flight check without uploading, run `./scripts/release-publish-crate.sh --dry-run`.
- [ ] Spot-check downstream consumption:
  ```bash
  cargo search rsfulmen
  ```
- [ ] Optional: remove local release artifacts:
  ```bash
  make release-clean
  ```
- [ ] Optional: show consumers how to verify the tag signature:
  - [ ] **Local git** (most reliable):
    ```bash
    git fetch --tags origin
    git tag -v v$(cat VERSION)
    ```
  - [ ] **GitHub API (CI-friendly)**:
    ```bash
    TAG_SHA=$(gh api repos/fulmenhq/rsfulmen/git/ref/tags/v$(cat VERSION) --jq .object.sha)
    gh api repos/fulmenhq/rsfulmen/git/tags/$TAG_SHA --jq .verification
    ```
  - [ ] **GitHub Web UI (note)**: a green "Verified" badge only appears if the signing public key is uploaded to the GitHub account and `RSFULMEN_TAGGER_EMAIL` matches a verified email on that account. Otherwise GitHub may show "Unverified" even though `git tag -v` succeeds.
- [ ] Publish the GitHub release with the minisign attestation:
  - `make release-tag` writes `dist/release/vX.Y.Z.tag.txt` and `.minisig` when `RSFULMEN_MINISIGN_KEY` and `RSFULMEN_MINISIGN_PUB` are set.
  - `make release-publish` runs `make release-guard-tag-version`, then refuses to call `gh` unless all of these hold:
    - the tag is annotated and its target is `HEAD` (also when `RSFULMEN_RELEASE_TAG` is set)
    - `git verify-tag` passes (`RSFULMEN_GPG_HOMEDIR` selects the keyring) and the tagger matches `RSFULMEN_TAGGER_NAME` / `RSFULMEN_TAGGER_EMAIL`
    - the minisign attestation verifies with `RSFULMEN_MINISIGN_PUB`, and its `tag`, `tag_object` and `tag_target` equal the tag name, tag object and target commit
    - the tag on `RSFULMEN_RELEASE_REMOTE` (default `origin`) has the same tag object and commit, so push the tag first
    - the tag on the GitHub repository being published to (read with `gh api`) is that same tag object; `gh` then runs pinned to github.com with `--repo github.com/<owner>/<name> --verify-tag`
  - It also fails before `gh` if any required asset is missing or empty:
    - `docs/releases/<tag>.md` (per-version release notes)
    - `dist/release/<tag>.tag.txt`
    - `dist/release/<tag>.tag.txt.minisig`
    ```bash
    # Required when origin is an SSH host alias. Push the tag first.
    export RSFULMEN_RELEASE_REPO=fulmenhq/rsfulmen
    make release-publish
    ```
    Equivalent upload, once those checks have passed:
    ```bash
    gh release create v$(cat VERSION) --repo github.com/fulmenhq/rsfulmen --verify-tag --title v$(cat VERSION) --notes-file docs/releases/v$(cat VERSION).md dist/release/v$(cat VERSION).tag.txt dist/release/v$(cat VERSION).tag.txt.minisig
    ```
- [ ] Announce / coordinate downstream upgrades as needed.
