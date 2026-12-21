#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Cargo credential provider that releases the registry token only for one
approved publish operation.

Cargo (1.88+) queries a credential provider twice during `cargo publish`:
first `operation: read`, then `operation: publish` with `name`, `vers`, and
`cksum` (the SHA-256 of the exact `.crate` archive about to be uploaded).

This provider answers:
- `read`: a non-credential placeholder (crates.io does not require auth for
  reads, and Cargo aborts publish if `read` returns an error);
- `publish` for the exact approved `index-url`, `name`, `vers`, and `cksum`:
  the token read from `RSFULMEN_CARGO_TOKEN_FILE` (opened with `O_NOFOLLOW`,
  verified via `fstat` for regular file, current-uid ownership, owner-only
  permissions with no group or other access, and matching `token-dev`/`token-ino`
  from the approval file), with `cache: "never"` and `operation_independent: false`;
- anything else (different crate/version/checksum/registry, yank, login,
  logout, owner): an error, so Cargo transmits no credential.

The approval JSON (`RSFULMEN_CARGO_APPROVAL`) must contain exactly
`{"index-url", "name", "vers", "cksum", "token-dev", "token-ino"}`. When
`RSFULMEN_CARGO_PROVIDER_LOG` is set, every request and decision is appended
without the token.
"""

import json
import os
import re
import stat
import sys

PLACEHOLDER = "rsfulmen-read-placeholder-not-a-credential"
APPROVAL_KEYS = {"index-url", "name", "vers", "cksum", "token-dev", "token-ino"}


def respond(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


def refuse(message):
    respond({"Err": {"kind": "other", "message": message}})


def read_token_file(path, expected_dev, expected_ino):
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(path, flags)
    except OSError as exc:
        raise SystemExit(f"error: cannot open token file safely: {exc.strerror}") from exc

    try:
        st = os.fstat(fd)
        if not stat.S_ISREG(st.st_mode):
            raise SystemExit("error: token file is not a regular file")
        if hasattr(os, "getuid") and st.st_uid != os.getuid():
            raise SystemExit("error: token file is not owned by the current user")
        if (st.st_mode & 0o077) != 0:
            raise SystemExit("error: token file permissions must restrict group/other access (e.g. 0600)")
        if st.st_dev != expected_dev or st.st_ino != expected_ino:
            raise SystemExit("error: token file identity changed since preflight")
        with os.fdopen(fd, "r", encoding="utf-8") as handle:
            fd = -1
            token = handle.read().strip()
    finally:
        if fd >= 0:
            os.close(fd)

    if not token:
        raise SystemExit("error: empty token")
    return token


def main():
    with open(os.environ["RSFULMEN_CARGO_APPROVAL"], encoding="utf-8") as handle:
        approval = json.load(handle)
    if (
        set(approval) != APPROVAL_KEYS
        or not re.fullmatch(r"[0-9a-f]{64}", str(approval["cksum"]))
        or not isinstance(approval["token-dev"], int)
        or not isinstance(approval["token-ino"], int)
    ):
        raise SystemExit("error: malformed approval")

    log = os.environ.get("RSFULMEN_CARGO_PROVIDER_LOG")
    respond({"v": [1]})

    for line in sys.stdin:
        if not line.strip():
            continue
        request = json.loads(line)
        operation = request.get("operation", request.get("kind"))
        decision = "refused"
        if request.get("kind") != "get":
            refuse(f"{request.get('kind')} is not supported by the release provider")
        elif operation == "read":
            decision = "placeholder"
            respond(
                {
                    "Ok": {
                        "kind": "get",
                        "token": PLACEHOLDER,
                        "cache": "never",
                        "operation_independent": False,
                    }
                }
            )
        elif (
            operation == "publish"
            and request.get("registry", {}).get("index-url") == approval["index-url"]
            and request.get("name") == approval["name"]
            and request.get("vers") == approval["vers"]
            and request.get("cksum") == approval["cksum"]
        ):
            decision = "released"
            token = read_token_file(
                os.environ["RSFULMEN_CARGO_TOKEN_FILE"],
                approval["token-dev"],
                approval["token-ino"],
            )
            respond(
                {
                    "Ok": {
                        "kind": "get",
                        "token": token,
                        "cache": "never",
                        "operation_independent": False,
                    }
                }
            )
        else:
            refuse(
                f"{operation} of {request.get('name')} {request.get('vers')} "
                f"with checksum {request.get('cksum')} is not approved"
            )

        if log:
            record = {
                k: request.get(k) for k in ("kind", "operation", "name", "vers", "cksum")
            }
            record["index-url"] = request.get("registry", {}).get("index-url")
            record["decision"] = decision
            with open(log, "a", encoding="utf-8") as handle:
                handle.write(json.dumps(record) + "\n")


if __name__ == "__main__":
    if "--cargo-plugin" not in sys.argv[1:]:
        raise SystemExit("error: run by Cargo as a credential provider")
    main()
