//! Tests for the scoped Cargo credential provider (`scripts/release-cargo-provider.py`)
//! and crates.io publish wrapper (`scripts/release-publish-crate.sh`).
//!
//! All tests run locally in throwaway temp directories with throwaway GPG keys,
//! fake `cargo` shims, and synthetic tokens. Nothing is ever published to crates.io.

#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

const TEST_INDEX: &str = "https://github.com/rust-lang/crates.io-index";
const TEST_CKSUM: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEST_SECRET: &str = "cio_synthetic_test_token_do_not_leak_987654321";
const TAGGER_NAME: &str = "rsfulmen-crate-tagger";
const TAGGER_EMAIL: &str = "tagger@example.test";

const STRIP_GIT_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CEILING_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_QUARANTINE_PATH",
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn which(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(format!("/tmp/rsf-{prefix}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_token_file(path: &Path, content: &str, mode: u32) -> (u64, u64) {
    fs::write(path, content).expect("write token");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod token");
    let meta = fs::metadata(path).expect("stat token");
    (meta.dev(), meta.ino())
}

fn write_approval(path: &Path, dev: u64, ino: u64) {
    fs::write(
        path,
        format!(
            r#"{{"index-url":"{TEST_INDEX}","name":"rsfulmen","vers":"9.9.9","cksum":"{TEST_CKSUM}","token-dev":{dev},"token-ino":{ino}}}"#
        ),
    )
    .expect("write approval");
}

fn run_provider(
    approval: &Path,
    token_file: &Path,
    log: &Path,
    args: &[&str],
    stdin_lines: &[&str],
) -> Output {
    let mut cmd = Command::new("python3");
    cmd.arg("-I")
        .arg(repo_root().join("scripts/release-cargo-provider.py"))
        .args(args)
        .env("RSFULMEN_CARGO_APPROVAL", approval)
        .env("RSFULMEN_CARGO_TOKEN_FILE", token_file)
        .env("RSFULMEN_CARGO_PROVIDER_LOG", log)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn provider");
    if let Some(mut stdin) = child.stdin.take() {
        for line in stdin_lines {
            writeln!(stdin, "{line}").expect("write request");
        }
    }
    child.wait_with_output().expect("wait provider")
}

#[test]
fn provider_refuses_without_cargo_plugin_flag() {
    let tmp = TempDir::new("pf");
    let approval = tmp.path.join("approval.json");
    let token = tmp.path.join("token");
    let log = tmp.path.join("provider.log");
    let (dev, ino) = write_token_file(&token, &format!("{TEST_SECRET}\n"), 0o600);
    write_approval(&approval, dev, ino);

    let out = run_provider(&approval, &token, &log, &[], &[]);
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("credential provider"), "stderr: {stderr}");
}

#[test]
fn provider_releases_only_for_exact_approved_publish_and_never_logs_token() {
    let tmp = TempDir::new("pp");
    let approval = tmp.path.join("approval.json");
    let token = tmp.path.join("token");
    let log = tmp.path.join("provider.log");
    let (dev, ino) = write_token_file(&token, &format!("  {TEST_SECRET}\n"), 0o600);
    write_approval(&approval, dev, ino);

    let req_read = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"read"}}"#
    );
    let req_wrong_cksum = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"publish","name":"rsfulmen","vers":"9.9.9","cksum":"{}"}}"#,
        "a".repeat(64)
    );
    let req_wrong_crate = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"publish","name":"other","vers":"9.9.9","cksum":"{TEST_CKSUM}"}}"#
    );
    let req_yank = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"yank","name":"rsfulmen","vers":"9.9.9"}}"#
    );
    let req_approved = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"publish","name":"rsfulmen","vers":"9.9.9","cksum":"{TEST_CKSUM}"}}"#
    );

    let out = run_provider(
        &approval,
        &token,
        &log,
        &["--cargo-plugin"],
        &[
            &req_read,
            &req_wrong_cksum,
            &req_wrong_crate,
            &req_yank,
            &req_approved,
        ],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 6, "handshake + 5 responses: {stdout}");
    assert_eq!(lines[0], r#"{"v": [1]}"#);
    assert!(
        lines[1].contains("rsfulmen-read-placeholder-not-a-credential")
            && !lines[1].contains(TEST_SECRET),
        "read response: {}",
        lines[1]
    );
    assert!(
        lines[2].contains(r#""Err""#) && !lines[2].contains(TEST_SECRET),
        "wrong cksum: {}",
        lines[2]
    );
    assert!(
        lines[3].contains(r#""Err""#) && !lines[3].contains(TEST_SECRET),
        "wrong crate: {}",
        lines[3]
    );
    assert!(
        lines[4].contains(r#""Err""#) && !lines[4].contains(TEST_SECRET),
        "yank: {}",
        lines[4]
    );
    assert!(
        lines[5].contains(TEST_SECRET)
            && lines[5].contains(r#""cache": "never""#)
            && lines[5].contains(r#""operation_independent": false"#),
        "approved response: {}",
        lines[5]
    );

    let log_text = fs::read_to_string(&log).expect("read provider log");
    assert!(
        !log_text.contains(TEST_SECRET),
        "provider log must never contain token: {log_text}"
    );
    assert!(log_text.contains(r#""decision": "placeholder""#));
    assert!(log_text.contains(r#""decision": "refused""#));
    assert!(log_text.contains(r#""decision": "released""#));
}

#[test]
fn provider_fails_closed_on_empty_permissive_or_swapped_token_file() {
    let tmp = TempDir::new("pe");
    let approval = tmp.path.join("approval.json");
    let token = tmp.path.join("token");
    let log = tmp.path.join("provider.log");
    let req_approved = format!(
        r#"{{"v":1,"registry":{{"index-url":"{TEST_INDEX}"}},"kind":"get","operation":"publish","name":"rsfulmen","vers":"9.9.9","cksum":"{TEST_CKSUM}"}}"#
    );

    // Empty / whitespace token file.
    let (dev, ino) = write_token_file(&token, "   \n", 0o600);
    write_approval(&approval, dev, ino);
    let out = run_provider(
        &approval,
        &token,
        &log,
        &["--cargo-plugin"],
        &[&req_approved],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("empty token"));

    // Permissive (0644) token file refused.
    let (dev, ino) = write_token_file(&token, &format!("{TEST_SECRET}\n"), 0o644);
    write_approval(&approval, dev, ino);
    let out = run_provider(
        &approval,
        &token,
        &log,
        &["--cargo-plugin"],
        &[&req_approved],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("restrict group/other access"));

    // Swapped inode (TOCTOU) refused.
    let (dev, ino) = write_token_file(&token, &format!("{TEST_SECRET}\n"), 0o600);
    write_approval(&approval, dev, ino.wrapping_add(1));
    let out = run_provider(
        &approval,
        &token,
        &log,
        &["--cargo-plugin"],
        &[&req_approved],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("identity changed since preflight"));
}

struct PublishFixture {
    tmp: TempDir,
    repo: PathBuf,
    gnupg: PathBuf,
    bin: PathBuf,
    cargo_log: PathBuf,
    provider_log: PathBuf,
    key_fpr: String,
}

impl PublishFixture {
    fn new(label: &str) -> Option<Self> {
        if !which("gpg") {
            eprintln!("skipping {label}: gpg not found");
            return None;
        }
        let tmp = TempDir::new(label);
        let repo = tmp.path.join("repo");
        let gnupg = tmp.path.join("g");
        let bin = tmp.path.join("bin");
        fs::create_dir_all(repo.join("scripts/lib")).unwrap();
        fs::create_dir_all(&gnupg).unwrap();
        fs::set_permissions(&gnupg, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(&bin).unwrap();
        for rel in [
            "scripts/release-publish-crate.sh",
            "scripts/release-cargo-provider.py",
            "scripts/release-guard-tag-version.sh",
            "scripts/lib/release-tagger.sh",
        ] {
            let dst = repo.join(rel);
            fs::copy(repo_root().join(rel), &dst).expect("copy script");
            fs::set_permissions(&dst, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(repo.join("VERSION"), "9.9.9\n").unwrap();
        fs::write(repo.join("README.md"), "# test\n").unwrap();

        let cargo_log = tmp.path.join("cargo.log");
        let provider_log = tmp.path.join("provider.log");
        let mut fx = Self {
            tmp,
            repo,
            gnupg,
            bin,
            cargo_log,
            provider_log,
            key_fpr: String::new(),
        };

        fx.key_fpr = fx.gen_key(&format!("{TAGGER_NAME} <{TAGGER_EMAIL}>"));
        fx.git(&["init", "-q", "-b", "main"]);
        fx.git(&["add", "-A"]);
        fx.git(&["commit", "-q", "-m", "init"]);
        fx.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
        fx.git(&[
            "tag",
            "-s",
            "-a",
            "v9.9.9",
            "-u",
            &fx.key_fpr,
            "-m",
            "v9.9.9",
            "HEAD",
        ]);

        let fake_cargo = fx.bin.join("cargo");
        let cargo_body = format!(
            r#"#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS=%s REG=%s PROV=%s\n' "$*" "${{CARGO_REGISTRY_DEFAULT:-}}" "${{CARGO_REGISTRY_CREDENTIAL_PROVIDER:-}}" >> '{log}'
if [ -n "${{RSFULMEN_CARGO_TOKEN_FILE:-}}${{RSFULMEN_CARGO_APPROVAL:-}}${{CARGO_REGISTRY_TOKEN:-}}" ]; then
  echo "error: secret env leaked into cargo" >&2
  exit 99
fi
case "$1" in
  package)
    mkdir -p target/package
    printf 'synthetic-crate-archive-bytes\n' > target/package/rsfulmen-9.9.9.crate
    exit 0
    ;;
  publish)
    if [ "${{CARGO_REGISTRY_CREDENTIAL_PROVIDER:-}}" != "rsfulmen-release" ]; then
      echo "error: expected alias provider rsfulmen-release" >&2
      exit 97
    fi
    wrapper="$(python3 -I - "$CARGO_HOME/config.toml" <<'PY'
import sys
text = open(sys.argv[1], encoding="utf-8").read()
try:
    import tomllib
    data = tomllib.loads(text)
    print(data["credential-alias"]["rsfulmen-release"][0])
except ModuleNotFoundError:
    import json, re
    m = re.search(r'rsfulmen-release\s*=\s*\[(.*)\]', text)
    assert m, text
    print(json.loads(m.group(1)))
PY
)"
    if command -v shasum >/dev/null 2>&1; then
      cksum="$(shasum -a 256 target/package/rsfulmen-9.9.9.crate | awk '{{print $1}}')"
    else
      cksum="$(sha256sum target/package/rsfulmen-9.9.9.crate | awk '{{print $1}}')"
    fi
    resp="$(printf '{{"v":1,"registry":{{"index-url":"{index}"}},"kind":"get","operation":"publish","name":"rsfulmen","vers":"9.9.9","cksum":"%s"}}\n' "$cksum" | "$wrapper" --cargo-plugin)"
    if ! printf '%s' "$resp" | grep -q '{secret}'; then
      echo "error: provider did not release expected token" >&2
      exit 98
    fi
    exit 0
    ;;
esac
exit 0
"#,
            log = fx.cargo_log.display(),
            index = TEST_INDEX,
            secret = TEST_SECRET,
        );
        fs::write(&fake_cargo, cargo_body).unwrap();
        fs::set_permissions(&fake_cargo, fs::Permissions::from_mode(0o755)).unwrap();

        Some(fx)
    }

    fn run_tool(&self, program: &str, args: &[&str]) -> String {
        let mut cmd = Command::new(program);
        for key in STRIP_GIT_ENV {
            cmd.env_remove(key);
        }
        let out = cmd
            .current_dir(&self.repo)
            .args(args)
            .env("GNUPGHOME", &self.gnupg)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", TAGGER_NAME)
            .env("GIT_AUTHOR_EMAIL", TAGGER_EMAIL)
            .env("GIT_COMMITTER_NAME", TAGGER_NAME)
            .env("GIT_COMMITTER_EMAIL", TAGGER_EMAIL)
            .output()
            .expect("spawn tool");
        assert!(
            out.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn gen_key(&self, uid: &str) -> String {
        let before = self.list_key_fprs();
        self.run_tool(
            "gpg",
            &[
                "--batch",
                "--passphrase",
                "",
                "--quick-gen-key",
                uid,
                "ed25519",
                "sign",
                "1d",
            ],
        );
        let after = self.list_key_fprs();
        after
            .into_iter()
            .find(|fpr| !before.contains(fpr))
            .expect("newly generated key fingerprint")
    }

    fn list_key_fprs(&self) -> Vec<String> {
        let stdout = self.run_tool("gpg", &["--batch", "--with-colons", "--list-secret-keys"]);
        stdout
            .lines()
            .filter_map(|line| {
                let mut fields = line.split(':');
                if fields.next()? == "fpr" {
                    fields.nth(8).map(str::to_string)
                } else {
                    None
                }
            })
            .collect()
    }

    fn git(&self, args: &[&str]) {
        self.run_tool("git", args);
    }

    fn run(&self, extra_env: &[(&str, &str)], args: &[&str]) -> Output {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = Command::new(self.repo.join("scripts/release-publish-crate.sh"));
        for key in STRIP_GIT_ENV {
            cmd.env_remove(key);
        }
        cmd.current_dir(&self.repo)
            .args(args)
            .env("PATH", path)
            .env("GNUPGHOME", &self.gnupg)
            .env("RSFULMEN_GPG_HOMEDIR", &self.gnupg)
            .env("RSFULMEN_TAGGER_NAME", TAGGER_NAME)
            .env("RSFULMEN_TAGGER_EMAIL", TAGGER_EMAIL)
            .env("RSFULMEN_PGP_KEY_ID", &self.key_fpr)
            .env("RSFULMEN_CARGO_PROVIDER_LOG", &self.provider_log)
            .env_remove("RSFULMEN_CARGO_TOKEN_FILE")
            .env_remove("RSFULMEN_ALLOW_UNTAGGED")
            .env_remove("CARGO_REGISTRY_TOKEN")
            .env_remove("CARGO_REGISTRIES_CRATES_IO_TOKEN")
            .env_remove("CARGO_REGISTRY_DEFAULT")
            .env_remove("CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE")
            .env_remove("RSFULMEN_RELEASE_TAG");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("run release-publish-crate.sh")
    }
}

impl Drop for PublishFixture {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .args(["--kill", "gpg-agent"])
            .env("GNUPGHOME", &self.gnupg)
            .output();
    }
}

#[test]
fn publish_crate_rejects_bad_token_files_and_ambient_env() {
    let Some(fx) = PublishFixture::new("pb") else {
        return;
    };

    // Missing env var.
    let out = fx.run(&[], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RSFULMEN_CARGO_TOKEN_FILE is required"));

    // Relative path refused.
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", "relative.token")], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("must be an absolute path"));

    // Empty file refused.
    let empty = fx.tmp.path.join("empty.token");
    write_token_file(&empty, "", 0o600);
    let out = fx.run(
        &[("RSFULMEN_CARGO_TOKEN_FILE", empty.to_str().unwrap())],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is empty"));

    // Whitespace-only file refused.
    let ws = fx.tmp.path.join("ws.token");
    write_token_file(&ws, "  \t\n", 0o600);
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", ws.to_str().unwrap())], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("contains only whitespace"));

    // Group/world-readable token file refused.
    let loose = fx.tmp.path.join("loose.token");
    write_token_file(&loose, &format!("{TEST_SECRET}\n"), 0o644);
    let out = fx.run(
        &[("RSFULMEN_CARGO_TOKEN_FILE", loose.to_str().unwrap())],
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("must not grant group or other permissions")
    );

    // Symlink refused.
    let real = fx.tmp.path.join("real.token");
    let link = fx.tmp.path.join("link.token");
    write_token_file(&real, &format!("{TEST_SECRET}\n"), 0o600);
    symlink(&real, &link).unwrap();
    let out = fx.run(
        &[("RSFULMEN_CARGO_TOKEN_FILE", link.to_str().unwrap())],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a symlink"));

    // Ambient CARGO_REGISTRY_TOKEN refused.
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", real.to_str().unwrap()),
            ("CARGO_REGISTRY_TOKEN", "ambient"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unset CARGO_REGISTRY_TOKEN"));

    // Ambient CARGO_REGISTRY_DEFAULT refused.
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", real.to_str().unwrap()),
            ("CARGO_REGISTRY_DEFAULT", "other-reg"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unset CARGO_REGISTRY_DEFAULT"));

    // Ambient CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE refused.
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", real.to_str().unwrap()),
            ("CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE", "/bin/true"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr)
        .contains("unset CARGO_CREDENTIAL_ALIAS_RSFULMEN_RELEASE"));

    // RSFULMEN_ALLOW_UNTAGGED=1 refused.
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", real.to_str().unwrap()),
            ("RSFULMEN_ALLOW_UNTAGGED", "1"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RSFULMEN_ALLOW_UNTAGGED=1"));

    assert!(
        !fx.cargo_log.exists(),
        "cargo must not run when preconditions fail"
    );
}

#[test]
fn publish_crate_rejects_dirty_tree_and_unbound_or_unsigned_tags() {
    let Some(fx) = PublishFixture::new("pt") else {
        return;
    };
    let token = fx.tmp.path.join("crates.token");
    write_token_file(&token, &format!("{TEST_SECRET}\n"), 0o600);
    let token_str = token.to_str().unwrap();

    // Dirty tree refused before cargo.
    fs::write(fx.repo.join("untracked.txt"), "dirty\n").unwrap();
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", token_str)], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("working tree is not clean"));
    fs::remove_file(fx.repo.join("untracked.txt")).unwrap();

    // Mismatched RSFULMEN_RELEASE_TAG refused before cargo.
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", token_str),
            ("RSFULMEN_RELEASE_TAG", "v0.0.0"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("release tag/version mismatch"));

    // Tag pointing to HEAD~1 (not HEAD) refused even when RSFULMEN_RELEASE_TAG matches VERSION.
    fx.git(&["tag", "-d", "v9.9.9"]);
    fx.git(&["tag", "-s", "-a", "v9.9.9", "-m", "older", "HEAD~1"]);
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", token_str),
            ("RSFULMEN_RELEASE_TAG", "v9.9.9"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("target vs HEAD mismatch"));

    // Missing tag refused even when RSFULMEN_RELEASE_TAG matches VERSION.
    fx.git(&["tag", "-d", "v9.9.9"]);
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", token_str),
            ("RSFULMEN_RELEASE_TAG", "v9.9.9"),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("does not exist locally"));

    // Lightweight tag refused.
    fx.git(&["tag", "v9.9.9", "HEAD"]);
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", token_str)], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not an annotated tag"));

    // Unsigned annotated tag refused.
    fx.git(&["tag", "-d", "v9.9.9"]);
    fx.git(&["tag", "-a", "v9.9.9", "-m", "unsigned", "HEAD"]);
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", token_str)], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("has no valid signature"));

    // Missing RSFULMEN_PGP_KEY_ID refused.
    fx.git(&["tag", "-d", "v9.9.9"]);
    fx.git(&[
        "tag",
        "-s",
        "-a",
        "v9.9.9",
        "-u",
        &fx.key_fpr,
        "-m",
        "signed",
        "HEAD",
    ]);
    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", token_str),
            ("RSFULMEN_PGP_KEY_ID", ""),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("RSFULMEN_PGP_KEY_ID is required"));

    // Different signing key in the same keyring with identical tagger headers refused.
    let other_fpr = fx.gen_key("other-signer <other@example.test>");
    fx.git(&["tag", "-d", "v9.9.9"]);
    fx.git(&[
        "tag",
        "-s",
        "-a",
        "v9.9.9",
        "-u",
        &other_fpr,
        "-m",
        "other-signer",
        "HEAD",
    ]);
    let out = fx.run(&[("RSFULMEN_CARGO_TOKEN_FILE", token_str)], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr)
        .contains("tag signature fingerprint does not match authorized RSFULMEN_PGP_KEY_ID"));

    assert!(
        !fx.cargo_log.exists(),
        "cargo must not run when tag/tree guards fail"
    );
}

#[test]
fn publish_crate_succeeds_with_spaced_unicode_tmpdir_without_leaking_token() {
    let Some(fx) = PublishFixture::new("po") else {
        return;
    };
    let token = fx.tmp.path.join("crates.token");
    write_token_file(&token, &format!("{TEST_SECRET}\n"), 0o600);
    let spaced_tmp = fx.tmp.path.join("tmp with space 🚀");
    fs::create_dir_all(&spaced_tmp).unwrap();

    let out = fx.run(
        &[
            ("RSFULMEN_CARGO_TOKEN_FILE", token.to_str().unwrap()),
            ("RSFULMEN_RELEASE_TAG", "v9.9.9"),
            ("TMPDIR", spaced_tmp.to_str().unwrap()),
        ],
        &[],
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "publish failed:\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(!stdout.contains(TEST_SECRET), "token leaked to stdout");
    assert!(!stderr.contains(TEST_SECRET), "token leaked to stderr");

    let cargo_log = fs::read_to_string(&fx.cargo_log).expect("cargo log");
    assert!(
        cargo_log.contains("ARGS=package --locked REG=crates-io"),
        "{cargo_log}"
    );
    assert!(
        cargo_log.contains(
            "ARGS=publish --locked --no-verify --registry crates-io --config credential-alias.rsfulmen-release=["
        ) && cargo_log.contains("REG=crates-io PROV=rsfulmen-release"),
        "{cargo_log}"
    );

    let prov_log = fs::read_to_string(&fx.provider_log).expect("provider log");
    assert!(
        !prov_log.contains(TEST_SECRET),
        "token leaked to provider log"
    );
    assert!(prov_log.contains(r#""decision": "released""#), "{prov_log}");
}
