#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Publish rsfulmen to crates.io using a scoped Cargo credential provider backed
# by RSFULMEN_CARGO_TOKEN_FILE (never logging the token, never mutating
# ~/.cargo/credentials.toml, and never exposing the token in Cargo's env).
#
# Before invoking cargo, it requires:
#   - clean working tree
#   - release-guard-tag-version (tag name matches VERSION)
#   - the tag exists, is annotated, and targets HEAD
#   - a valid tag signature (git verify-tag) matching RSFULMEN_TAGGER_NAME/EMAIL
#   - RSFULMEN_CARGO_TOKEN_FILE is an absolute path to a regular, owner-only
#     (no group/other permissions), non-empty file (not a symlink)
#   - no ambient CARGO_REGISTRY_TOKEN, CARGO_REGISTRIES_CRATES_IO_TOKEN, or
#     CARGO_REGISTRY_DEFAULT overrides
#
# Usage: release-publish-crate.sh [--dry-run]
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=lib/release-tagger.sh
. "${script_dir}/lib/release-tagger.sh"

scratch=""

cleanup() {
	if [ -n "${scratch}" ]; then
		rm -rf "${scratch}"
	fi
}
trap cleanup EXIT

die() {
	echo "error: $*" >&2
	exit 1
}

repo_root() {
	git rev-parse --show-toplevel
}

read_version() {
	if [ ! -f VERSION ]; then
		die "VERSION file not found"
	fi
	tr -d ' \t\r\n' <VERSION
}

require_equal() {
	local what="$1" expected="$2" actual="$3"
	if [ -z "${actual}" ] || [ "${expected}" != "${actual}" ]; then
		echo "error: ${what} mismatch" >&2
		echo "  expected: ${expected}" >&2
		echo "  actual:   ${actual:-<missing>}" >&2
		exit 1
	fi
}

sha256_file() {
	local path="$1"
	if command -v shasum >/dev/null 2>&1; then
		shasum -a 256 "${path}" | awk '{print $1}'
	elif command -v sha256sum >/dev/null 2>&1; then
		sha256sum "${path}" | awk '{print $1}'
	else
		die "shasum or sha256sum is required"
	fi
}

main() {
	local dry_run=0
	while [ $# -gt 0 ]; do
		case "$1" in
		--dry-run) dry_run=1 ;;
		*) die "unknown option: $1" ;;
		esac
		shift
	done

	local root
	root="$(repo_root)"
	cd "${root}"

	if [ "${RSFULMEN_ALLOW_UNTAGGED:-}" = "1" ]; then
		die "RSFULMEN_ALLOW_UNTAGGED=1 is not valid for release-publish-crate"
	fi

	if [ -n "${CARGO_REGISTRY_TOKEN+x}${CARGO_REGISTRIES_CRATES_IO_TOKEN+x}" ]; then
		die "unset CARGO_REGISTRY_TOKEN and CARGO_REGISTRIES_CRATES_IO_TOKEN; use RSFULMEN_CARGO_TOKEN_FILE"
	fi

	if [ -n "${CARGO_REGISTRY_DEFAULT+x}" ]; then
		die "unset CARGO_REGISTRY_DEFAULT; release-publish-crate is pinned to crates-io"
	fi

	if [ -n "${CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE+x}" ]; then
		die "unset CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE; release-publish-crate owns the release credential alias"
	fi

	local token_file="${RSFULMEN_CARGO_TOKEN_FILE:-}"
	if [ -z "${token_file}" ]; then
		die "RSFULMEN_CARGO_TOKEN_FILE is required (absolute path to a non-empty owner-only regular file holding the crates.io token)"
	fi
	case "${token_file}" in
	/*) ;;
	*) die "RSFULMEN_CARGO_TOKEN_FILE must be an absolute path to an existing readable regular file (not a symlink)" ;;
	esac

	for tool in cargo python3 git; do
		command -v "${tool}" >/dev/null 2>&1 || die "${tool} not found in PATH"
	done
	local python_bin
	python_bin="$(command -v python3)"
	case "${python_bin}" in
	/*) ;;
	*) die "python3 must resolve to an absolute path" ;;
	esac

	# Validate token file safely via O_NOFOLLOW + fstat without printing it,
	# and capture (st_dev, st_ino) so the credential provider rejects swaps.
	local token_identity token_dev token_ino
	if ! token_identity="$("${python_bin}" -I - "${token_file}" <<'PY'
import os
import stat
import sys

path = sys.argv[1]
flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
try:
    fd = os.open(path, flags)
except OSError as exc:
    sys.stderr.write(f"error: RSFULMEN_CARGO_TOKEN_FILE must be an existing readable regular file (not a symlink): {exc.strerror}\n")
    sys.exit(1)

try:
    st = os.fstat(fd)
    if not stat.S_ISREG(st.st_mode):
        sys.stderr.write("error: RSFULMEN_CARGO_TOKEN_FILE must be a regular file\n")
        sys.exit(1)
    if hasattr(os, "getuid") and st.st_uid != os.getuid():
        sys.stderr.write("error: RSFULMEN_CARGO_TOKEN_FILE must be owned by the current user\n")
        sys.exit(1)
    if (st.st_mode & 0o077) != 0:
        sys.stderr.write("error: RSFULMEN_CARGO_TOKEN_FILE must not grant group or other permissions (use chmod 0600)\n")
        sys.exit(1)
    with os.fdopen(fd, "r", encoding="utf-8") as handle:
        fd = -1
        raw = handle.read()
finally:
    if fd >= 0:
        os.close(fd)

if not raw:
    sys.stderr.write("error: RSFULMEN_CARGO_TOKEN_FILE is empty\n")
    sys.exit(1)
if not raw.strip():
    sys.stderr.write("error: RSFULMEN_CARGO_TOKEN_FILE contains only whitespace\n")
    sys.exit(1)

sys.stdout.write(f"{st.st_dev} {st.st_ino}\n")
PY
	)"; then
		exit 1
	fi
	read -r token_dev token_ino <<<"${token_identity}"

	if [ -n "$(git status --porcelain --untracked-files=all)" ]; then
		die "working tree is not clean (commit or clean changes before publishing)"
	fi

	"${script_dir}/release-guard-tag-version.sh"

	local crate="rsfulmen"
	local version tag
	version="$(read_version)"
	tag="${RSFULMEN_RELEASE_TAG:-v${version}}"

	if ! git rev-parse -q --verify "refs/tags/${tag}" >/dev/null; then
		die "tag ${tag} does not exist locally (create it with make release-tag first)"
	fi
	if [ "$(git cat-file -t "refs/tags/${tag}")" != "tag" ]; then
		die "tag ${tag} is not an annotated tag"
	fi

	local tag_target head
	tag_target="$(git rev-parse "refs/tags/${tag}^{commit}")"
	head="$(git rev-parse HEAD)"
	require_equal "tag ${tag} target vs HEAD" "${head}" "${tag_target}"

	local gpg_homedir="${RSFULMEN_GPG_HOMEDIR:-${RSFULMEN_GPG_HOME:-}}"
	if [ -n "${RSFULMEN_GPG_HOME:-}" ] && [ -z "${RSFULMEN_GPG_HOMEDIR:-}" ]; then
		echo "warning: RSFULMEN_GPG_HOME is deprecated; use RSFULMEN_GPG_HOMEDIR" >&2
	fi
	if [ -n "${gpg_homedir}" ]; then
		if [ ! -d "${gpg_homedir}" ]; then
			die "RSFULMEN_GPG_HOMEDIR=${gpg_homedir} is not a directory"
		fi
		export GNUPGHOME="${gpg_homedir}"
	fi
	require_tagger_env
	local expected_key_id="${RSFULMEN_PGP_KEY_ID:-}"
	if [ -z "${expected_key_id}" ]; then
		die "RSFULMEN_PGP_KEY_ID is required to authorize the signing key fingerprint"
	fi
	echo "→ Verifying tag signature and signer key: ${tag}"
	local verify_raw
	if ! verify_raw="$(git verify-tag --raw "refs/tags/${tag}" 2>&1)"; then
		die "tag ${tag} has no valid signature (git verify-tag failed; check RSFULMEN_GPG_HOMEDIR)"
	fi
	if ! "${python_bin}" -I - "${expected_key_id}" "${verify_raw}" <<'PY'
import subprocess
import sys

key_id, verify_raw = sys.argv[1], sys.argv[2]
sig_fps = set()
for line in verify_raw.splitlines():
    parts = line.split()
    # [GNUPG:] VALIDSIG <sig_fpr> <date> <ts> <exp> <sig_ver> <res> <pubkey_alg> <hash_alg> <sig_class> [<primary_fpr>]
    if len(parts) >= 3 and parts[0] == "[GNUPG:]" and parts[1] == "VALIDSIG":
        sig_fps.add(parts[2].upper())
        if len(parts) >= 12:
            sig_fps.add(parts[11].upper())

if not sig_fps:
    sys.stderr.write("error: git verify-tag --raw did not report VALIDSIG\n")
    sys.exit(1)

proc = subprocess.run(
    ["gpg", "--batch", "--with-colons", "--fingerprint", key_id],
    capture_output=True,
    text=True,
    check=False,
)
if proc.returncode != 0:
    sys.stderr.write(f"error: could not resolve RSFULMEN_PGP_KEY_ID={key_id} in keyring\n")
    sys.exit(1)

allowed_fps = set()
for line in proc.stdout.splitlines():
    fields = line.split(":")
    if len(fields) >= 10 and fields[0] == "fpr" and fields[9]:
        allowed_fps.add(fields[9].upper())

if not allowed_fps:
    sys.stderr.write(f"error: no key fingerprint found for RSFULMEN_PGP_KEY_ID={key_id}\n")
    sys.exit(1)

if not (sig_fps & allowed_fps):
    sys.stderr.write(
        "error: tag signature fingerprint does not match authorized RSFULMEN_PGP_KEY_ID\n"
    )
    sys.exit(1)
PY
	then
		exit 1
	fi
	verify_tag_identity "${tag}"
	echo "✅ Tag signature, signer key, and tagger verified: ${tag}"

	local index_url="${RSFULMEN_CARGO_INDEX_URL:-https://github.com/rust-lang/crates.io-index}"

	echo "→ Packaging ${crate} ${version} (--locked)..."
	(
		unset RSFULMEN_CARGO_TOKEN_FILE
		unset RSFULMEN_CARGO_APPROVAL
		unset RSFULMEN_CARGO_PROVIDER_LOG
		unset CARGO_REGISTRY_TOKEN
		unset CARGO_REGISTRIES_CRATES_IO_TOKEN
		CARGO_REGISTRY_DEFAULT="crates-io" \
			cargo package --locked
	)

	local archive="${root}/target/package/${crate}-${version}.crate"
	if [ ! -s "${archive}" ]; then
		die "expected packaged archive not found: ${archive}"
	fi

	local cksum
	cksum="$(sha256_file "${archive}")"
	echo "→ Packaged ${crate}-${version}.crate (sha256: ${cksum})"

	if [ "${dry_run}" -eq 1 ]; then
		echo "→ Running cargo publish --locked --dry-run..."
		(
			unset RSFULMEN_CARGO_TOKEN_FILE
			unset RSFULMEN_CARGO_APPROVAL
			unset RSFULMEN_CARGO_PROVIDER_LOG
			unset CARGO_REGISTRY_TOKEN
			unset CARGO_REGISTRIES_CRATES_IO_TOKEN
			CARGO_REGISTRY_DEFAULT="crates-io" \
				cargo publish --locked --dry-run --registry crates-io
		)
		echo "✅ Dry-run complete for ${crate} ${version} (${cksum})"
		return 0
	fi

	scratch="$(mktemp -d "${TMPDIR:-/tmp}/rsfulmen-cargo-publish.XXXXXX")"

	local approval="${scratch}/approval.json"
	local provider_wrapper="${scratch}/provider"
	local provider_log="${RSFULMEN_CARGO_PROVIDER_LOG:-${scratch}/provider.log}"
	local cargo_home="${scratch}/cargo-home"
	mkdir -p "${cargo_home}"

	"${python_bin}" -I - "${approval}" "${index_url}" "${crate}" "${version}" "${cksum}" "${token_dev}" "${token_ino}" <<'PY'
import json
import sys

with open(sys.argv[1], "w", encoding="utf-8") as handle:
    json.dump(
        {
            "index-url": sys.argv[2],
            "name": sys.argv[3],
            "vers": sys.argv[4],
            "cksum": sys.argv[5],
            "token-dev": int(sys.argv[6]),
            "token-ino": int(sys.argv[7]),
        },
        handle,
    )
PY

	printf '#!/usr/bin/env bash\nexport RSFULMEN_CARGO_APPROVAL=%q\nexport RSFULMEN_CARGO_TOKEN_FILE=%q\nexport RSFULMEN_CARGO_PROVIDER_LOG=%q\nexec %q -I %q "$@"\n' \
		"${approval}" "${token_file}" "${provider_log}" "${python_bin}" "${script_dir}/release-cargo-provider.py" >"${provider_wrapper}"
	chmod 0700 "${provider_wrapper}"

	# Use a properly encoded TOML array alias (UTF-8 basic string, no surrogate
	# escapes) so TMPDIR paths containing spaces or Unicode are never word-split.
	local toml_wrapper
	toml_wrapper="$("${python_bin}" -I - "${cargo_home}/config.toml" "${provider_wrapper}" <<'PY'
import json
import sys

config_path, wrapper_path = sys.argv[1], sys.argv[2]
encoded = json.dumps(wrapper_path, ensure_ascii=False)
with open(config_path, "w", encoding="utf-8") as handle:
    handle.write("[credential-alias]\n")
    handle.write(f"rsfulmen-release = [{encoded}]\n\n")
    handle.write("[registry]\n")
    handle.write('default = "crates-io"\n')
    handle.write('global-credential-providers = ["rsfulmen-release"]\n')
sys.stdout.write(encoded)
PY
	)"

	echo "→ Publishing ${crate} ${version} to crates.io via scoped credential provider..."
	(
		unset RSFULMEN_CARGO_TOKEN_FILE
		unset RSFULMEN_CARGO_APPROVAL
		unset RSFULMEN_CARGO_PROVIDER_LOG
		unset CARGO_REGISTRY_TOKEN
		unset CARGO_REGISTRIES_CRATES_IO_TOKEN
		unset CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE
		CARGO_HOME="${cargo_home}" \
			CARGO_REGISTRY_DEFAULT="crates-io" \
			CARGO_REGISTRY_CREDENTIAL_PROVIDER="rsfulmen-release" \
			cargo publish --locked --no-verify --registry crates-io \
				--config "credential-alias.rsfulmen-release=[${toml_wrapper}]"
	)
	echo "✅ Published ${crate} ${version} (sha256: ${cksum})"
}

main "$@"
