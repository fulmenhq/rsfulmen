//! `release-publish.sh` must bind the attested, signed tag to what it
//! publishes: tag signature and tagger, tag target == HEAD, attestation
//! fields == live tag, and the remote tag == local tag. Every case runs the
//! real script in a throwaway repository with a throwaway GPG key in a
//! temporary GNUPGHOME, a local bare "origin", and fake `gh` / `minisign`
//! shims. Nothing real is signed, pushed or published.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static FIXTURE_SEQ: AtomicUsize = AtomicUsize::new(0);

const TAGGER_NAME: &str = "rsfulmen-test-tagger";
const TAGGER_EMAIL: &str = "tagger@example.test";
const VERSION: &str = "9.9.9";
const REPO: &str = "example/rsf";
const TAG: &str = "v9.9.9";

// Repository locators and config sources that must not leak in from a hook
// or the developer's environment.
const STRIP: &[&str] = &[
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
    "GNUPGHOME",
    "RSFULMEN_RELEASE_TAG",
    "RSFULMEN_ALLOW_UNTAGGED",
    "RSFULMEN_GPG_HOMEDIR",
    "RSFULMEN_TAGGER_NAME",
    "RSFULMEN_TAGGER_EMAIL",
    "RSFULMEN_MINISIGN_PUB",
    "RSFULMEN_RELEASE_REMOTE",
    "RSFULMEN_RELEASE_DIST",
    "RSFULMEN_RELEASE_REPO",
    "RSFULMEN_GPG_HOME",
    "GH_REPO",
    "GH_HOST",
    "RSFULMEN_PGP_KEY_ID",
    "RSFULMEN_MINISIGN_KEY",
];

fn which(tool: &str) -> bool {
    Command::new("sh")
        .args(["-c", &format!("command -v {tool}")])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
    gnupg: PathBuf,
    bin: PathBuf,
    gh_log: PathBuf,
}

impl Fixture {
    /// None when gpg is unavailable (the case is then skipped with a note).
    fn new(label: &str) -> Option<Self> {
        if !which("gpg") {
            eprintln!("skipping {label}: gpg not found");
            return None;
        }
        // Short path: the gpg-agent socket lives under GNUPGHOME. The counter
        // keeps parallel fixtures apart; create_dir fails on any collision
        // rather than letting one fixture's Drop remove another's tree.
        let seq = FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed);
        let base = PathBuf::from(format!("/tmp/rsf-rp-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir(&base).expect("create unique fixture dir");
        let repo = base.join("repo");
        let gnupg = base.join("g");
        let bin = base.join("bin");
        for d in [&repo, &gnupg, &bin] {
            fs::create_dir_all(d).expect("mkdir");
        }
        fs::set_permissions(&gnupg, fs::Permissions::from_mode(0o700)).expect("chmod gnupg");
        let gh_log = base.join("gh.log");
        let fx = Self {
            base,
            repo,
            gnupg,
            bin,
            gh_log,
        };
        fx.write_shims();
        fx.gen_key();
        fx.init_repo();
        Some(fx)
    }

    fn write_exec(&self, name: &str, body: &str) {
        let path = self.bin.join(name);
        fs::write(&path, body).expect("write shim");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod shim");
    }

    fn write_shims(&self) {
        // Every gh call is logged. `release view` reports "no such release".
        // `api .../git/ref/tags/<t>` answers from the bare origin (the
        // destination repo in these tests) unless `dest_ref` overrides it
        // ("missing" = 404).
        let origin = self.base.join("origin.git");
        let dest = self.base.join("dest_ref");
        self.write_exec(
            "gh",
            &format!(
                r#"#!/bin/sh
printf '%s\n' "GH_HOST=${{GH_HOST:-}} GH_REPO=${{GH_REPO:-}} $*" >> '{log}'
case "$1" in
release) [ "$2" = view ] && exit 1; exit 0 ;;
api)
  if [ -f '{dest}' ]; then
    c=$(cat '{dest}'); [ "$c" = missing ] && exit 1; echo "$c"; exit 0
  fi
  [ "$2" = --hostname ] && shift 2
  ref=${{2#repos/*/git/ref/}}
  o=$(git --git-dir='{origin}' rev-parse -q --verify "refs/$ref") || exit 1
  echo "$(git --git-dir='{origin}' cat-file -t "$o") $o"; exit 0 ;;
esac
exit 0
"#,
                log = self.gh_log.display(),
                dest = dest.display(),
                origin = origin.display(),
            ),
        );
        // minisign's own check is not under test; `minisign.rc` makes it fail.
        let rc = self.base.join("minisign.rc");
        self.write_exec(
            "minisign",
            &format!(
                "#!/bin/sh\n[ -f '{0}' ] && exit \"$(cat '{0}')\"\nexit 0\n",
                rc.display()
            ),
        );
    }

    fn cmd(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        for key in STRIP {
            cmd.env_remove(key);
        }
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        cmd.current_dir(&self.repo)
            .env("PATH", path)
            .env("GNUPGHOME", &self.gnupg)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", TAGGER_NAME)
            .env("GIT_AUTHOR_EMAIL", TAGGER_EMAIL)
            .env("GIT_COMMITTER_NAME", TAGGER_NAME)
            .env("GIT_COMMITTER_EMAIL", TAGGER_EMAIL);
        cmd
    }

    fn run(&self, program: &str, args: &[&str]) -> String {
        let out = self.cmd(program).args(args).output().expect("spawn");
        assert!(
            out.status.success(),
            "{program} {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.run("git", args)
    }

    fn gen_key(&self) {
        self.run(
            "gpg",
            &[
                "--batch",
                "--passphrase",
                "",
                "--quick-gen-key",
                &format!("{TAGGER_NAME} <{TAGGER_EMAIL}>"),
                "ed25519",
                "sign",
                "1d",
            ],
        );
    }

    fn init_repo(&self) {
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let scripts = self.repo.join("scripts");
        fs::create_dir_all(scripts.join("lib")).expect("mkdir scripts");
        for rel in [
            "scripts/release-publish.sh",
            "scripts/release-guard-tag-version.sh",
            "scripts/lib/release-tagger.sh",
        ] {
            fs::copy(src.join(rel), self.repo.join(rel)).expect("copy script");
        }
        fs::write(self.repo.join("VERSION"), format!("{VERSION}\n")).expect("VERSION");
        fs::create_dir_all(self.repo.join("docs/releases")).expect("mkdir docs/releases");
        fs::write(
            self.repo.join(format!("docs/releases/{TAG}.md")),
            format!("# Release {TAG}\n"),
        )
        .expect("release notes");
        fs::write(self.repo.join("pub.key"), "test minisign pubkey\n").expect("pub");
        let origin = self.base.join("origin.git");
        self.run("git", &["init", "-q", "--bare", origin.to_str().unwrap()]);
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "first"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "second"]);
        self.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
        self.git(&["push", "-q", "origin", "main"]);
    }

    fn signed_tag(&self, target: &str) {
        self.git(&["tag", "-s", "-a", TAG, "-m", "Release", target]);
    }

    fn write_attestation(&self, tag: &str, object: &str, target: &str) {
        let dist = self.repo.join("dist/release");
        fs::create_dir_all(&dist).expect("dist");
        let payload = dist.join(format!("{TAG}.tag.txt"));
        // Same layout release-tag.sh writes (tab-indented lines).
        fs::write(
            &payload,
            format!("\ttag: {tag}\n\ttag_object: {object}\n\ttag_target: {target}\n"),
        )
        .expect("payload");
        fs::write(dist.join(format!("{TAG}.tag.txt.minisig")), "sig\n").expect("sig");
    }

    fn attest_live_tag(&self) {
        let object = self.git(&["rev-parse", &format!("refs/tags/{TAG}")]);
        let target = self.git(&["rev-parse", &format!("refs/tags/{TAG}^{{commit}}")]);
        self.write_attestation(TAG, &object, &target);
    }

    fn push_tag(&self) {
        self.git(&["push", "-q", "origin", &format!("refs/tags/{TAG}")]);
    }

    fn publish(&self) -> Output {
        self.publish_with(&[])
    }

    fn publish_with(&self, extra: &[(&str, &str)]) -> Output {
        let script = self.repo.join("scripts/release-publish.sh");
        let mut cmd = self.cmd(script.to_str().unwrap());
        cmd.env("RSFULMEN_TAGGER_NAME", TAGGER_NAME)
            .env("RSFULMEN_TAGGER_EMAIL", TAGGER_EMAIL)
            .env("RSFULMEN_MINISIGN_PUB", self.repo.join("pub.key"))
            .env("RSFULMEN_RELEASE_REPO", REPO);
        for (k, v) in extra {
            cmd.env(k, v);
        }
        cmd.output().expect("run release-publish.sh")
    }

    fn gh_created(&self) -> bool {
        self.gh_create_line().is_some()
    }

    fn gh_create_line(&self) -> Option<String> {
        fs::read_to_string(&self.gh_log).ok().and_then(|log| {
            log.lines()
                .find(|l| l.contains(" release create "))
                .map(str::to_owned)
        })
    }

    fn set_dest_ref(&self, value: &str) {
        fs::write(self.base.join("dest_ref"), value).expect("dest_ref");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .args(["--kill", "gpg-agent"])
            .env("GNUPGHOME", &self.gnupg)
            .output();
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn assert_refused(fx: &Fixture, out: &Output, needle: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "publish must fail; stderr: {stderr}");
    assert!(stderr.contains(needle), "expected {needle:?} in: {stderr}");
    assert!(!fx.gh_created(), "gh release create must not run");
}

#[test]
fn publishes_when_tag_attestation_and_remote_agree() {
    let Some(fx) = Fixture::new("happy path") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    fx.push_tag();
    for extra in [&[][..], &[("RSFULMEN_RELEASE_TAG", TAG)][..]] {
        let _ = fs::remove_file(&fx.gh_log);
        let out = fx.publish_with(extra);
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let create = fx.gh_create_line().expect("gh release create should run");
        assert!(
            create.starts_with(&format!(
                "GH_HOST=github.com GH_REPO= release create {TAG} --repo github.com/{REPO} --verify-tag --title {TAG} --notes-file docs/releases/{TAG}.md "
            )),
            "create must be pinned to the checked repo, tag, title, and per-version notes: {create}"
        );
        let log = fs::read_to_string(&fx.gh_log).unwrap();
        assert!(
            log.contains(&format!(
                "GH_HOST=github.com GH_REPO= release view {TAG} --repo github.com/{REPO}"
            )) && log.contains(&format!(
                "GH_HOST=github.com GH_REPO= api --hostname github.com repos/{REPO}/git/ref/tags/{TAG} "
            )),
            "{log}"
        );
    }
}

#[test]
fn rejects_attestation_with_mismatched_target() {
    let Some(fx) = Fixture::new("payload target") else {
        return;
    };
    fx.signed_tag("HEAD");
    let object = fx.git(&["rev-parse", &format!("refs/tags/{TAG}")]);
    let other = fx.git(&["rev-parse", "HEAD~1"]);
    fx.write_attestation(TAG, &object, &other);
    fx.push_tag();
    assert_refused(&fx, &fx.publish(), "attestation tag_target mismatch");
}

#[test]
fn rejects_attestation_for_a_different_tag_object() {
    let Some(fx) = Fixture::new("payload object") else {
        return;
    };
    fx.signed_tag("HEAD");
    let target = fx.git(&["rev-parse", "HEAD"]);
    fx.write_attestation(TAG, &"0".repeat(40), &target);
    fx.push_tag();
    assert_refused(&fx, &fx.publish(), "attestation tag_object mismatch");
}

#[test]
fn rejects_unsigned_annotated_tag() {
    let Some(fx) = Fixture::new("unsigned tag") else {
        return;
    };
    fx.git(&["tag", "-a", TAG, "-m", "Release", "HEAD"]);
    fx.attest_live_tag();
    fx.push_tag();
    assert_refused(&fx, &fx.publish(), "has no valid signature");
}

#[test]
fn rejects_tag_that_does_not_target_head() {
    let Some(fx) = Fixture::new("wrong-target tag") else {
        return;
    };
    fx.signed_tag("HEAD~1");
    fx.attest_live_tag();
    fx.push_tag();
    // Without the override the existing guard already refuses (no exact tag
    // at HEAD); the override path is the one that needs the target check.
    assert_refused(&fx, &fx.publish(), "no exact tag found for HEAD");
    assert_refused(
        &fx,
        &fx.publish_with(&[("RSFULMEN_RELEASE_TAG", TAG)]),
        "target vs HEAD mismatch",
    );
}

#[test]
fn rejects_wrong_tagger_identity() {
    let Some(fx) = Fixture::new("wrong tagger") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    fx.push_tag();
    let out = fx.publish_with(&[("RSFULMEN_TAGGER_NAME", "someone-else")]);
    assert_refused(&fx, &out, "tagger does not match");
    let out = fx.publish_with(&[("RSFULMEN_TAGGER_NAME", "")]);
    assert_refused(&fx, &out, "RSFULMEN_TAGGER_NAME is required");
    let out = fx.publish_with(&[("RSFULMEN_TAGGER_EMAIL", "")]);
    assert_refused(&fx, &out, "RSFULMEN_TAGGER_EMAIL is required");
}

#[test]
fn rejects_when_remote_tag_differs_or_is_missing() {
    let Some(fx) = Fixture::new("remote tag") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    // Not pushed: remote has no such tag.
    assert_refused(&fx, &fx.publish(), "tag v9.9.9 object mismatch");

    // Remote holds a different tag object (same name, older commit).
    fx.git(&["tag", "-d", TAG]);
    fx.signed_tag("HEAD~1");
    fx.push_tag();
    fx.git(&["tag", "-d", TAG]);
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    assert_refused(&fx, &fx.publish(), "tag v9.9.9 object mismatch");
}

#[test]
fn rejects_lightweight_tag() {
    let Some(fx) = Fixture::new("lightweight tag") else {
        return;
    };
    fx.git(&["tag", TAG, "HEAD"]);
    let head = fx.git(&["rev-parse", "HEAD"]);
    fx.write_attestation(TAG, &head, &head);
    assert_refused(&fx, &fx.publish(), "is not an annotated tag");
}

#[test]
fn rejects_when_github_destination_tag_differs_or_is_missing() {
    let Some(fx) = Fixture::new("destination tag") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    fx.push_tag();
    let object = fx.git(&["rev-parse", &format!("refs/tags/{TAG}")]);
    let target = fx.git(&["rev-parse", "HEAD"]);
    // Same name on the publish repo but another tag object.
    fx.set_dest_ref(&format!("tag {}", "1".repeat(40)));
    assert_refused(&fx, &fx.publish(), "GitHub example/rsf tag v9.9.9 mismatch");
    // A lightweight tag on the commit itself is not the verified tag.
    fx.set_dest_ref(&format!("commit {target}"));
    assert_refused(&fx, &fx.publish(), "GitHub example/rsf tag v9.9.9 mismatch");
    fx.set_dest_ref("missing");
    assert_refused(
        &fx,
        &fx.publish(),
        "not found in GitHub repository example/rsf",
    );
    fx.set_dest_ref(&format!("tag {object}"));
    let out = fx.publish();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rejects_conflicting_release_destination() {
    let Some(fx) = Fixture::new("destination selectors") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    fx.push_tag();
    let out = fx.publish_with(&[("GH_REPO", "other/repo")]);
    assert_refused(
        &fx,
        &out,
        "GH_REPO=other/repo differs from release repository example/rsf",
    );
    let out = fx.publish_with(&[("GH_HOST", "ghe.example.test")]);
    assert_refused(&fx, &out, "GH_HOST=ghe.example.test is not github.com");
    let out = fx.publish_with(&[("RSFULMEN_RELEASE_REPO", "")]);
    assert_refused(
        &fx,
        &out,
        "cannot derive a github.com repository from remote origin",
    );
    let out = fx.publish_with(&[("RSFULMEN_RELEASE_REPO", "not a repo")]);
    assert_refused(&fx, &out, "release repository must be owner/name");
    // The checked remote names a different GitHub repository.
    fx.git(&[
        "remote",
        "add",
        "canon",
        "https://github.com/fulmenhq/rsfulmen.git",
    ]);
    let out = fx.publish_with(&[("RSFULMEN_RELEASE_REMOTE", "canon")]);
    assert_refused(&fx, &out, "differs from remote canon (fulmenhq/rsfulmen)");
    let out = fx.publish_with(&[("RSFULMEN_RELEASE_REMOTE", "nope")]);
    assert_refused(&fx, &out, "remote nope not configured");
    // GH_REPO naming the same repo is accepted.
    let out = fx.publish_with(&[("GH_REPO", REPO)]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rejects_malformed_attestation_and_failed_minisign() {
    let Some(fx) = Fixture::new("attestation parsing") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.push_tag();
    let object = fx.git(&["rev-parse", &format!("refs/tags/{TAG}")]);
    let target = fx.git(&["rev-parse", "HEAD"]);
    let payload = fx.repo.join(format!("dist/release/{TAG}.tag.txt"));
    fx.attest_live_tag();
    let good = fs::read_to_string(&payload).unwrap();

    fs::write(&payload, format!("{good}\ttag_target: {target}\n")).unwrap();
    assert_refused(&fx, &fx.publish(), "exactly one tag_target: line");
    fs::write(&payload, format!("\ttag: {TAG}\n\ttag_target: {target}\n")).unwrap();
    assert_refused(&fx, &fx.publish(), "exactly one tag_object: line");
    fs::write(
        &payload,
        format!("\ttag: {TAG}\n\ttag_object: {object} extra\n\ttag_target: {target}\n"),
    )
    .unwrap();
    assert_refused(&fx, &fx.publish(), "attestation tag_object mismatch");

    fs::write(&payload, &good).unwrap();
    fs::write(fx.base.join("minisign.rc"), "1").unwrap();
    assert_refused(&fx, &fx.publish(), "minisign verification failed");
}

#[test]
fn rejects_missing_or_empty_release_notes() {
    let Some(fx) = Fixture::new("release notes") else {
        return;
    };
    fx.signed_tag("HEAD");
    fx.attest_live_tag();
    fx.push_tag();

    let notes = fx.repo.join(format!("docs/releases/{TAG}.md"));
    fs::remove_file(&notes).expect("remove notes");
    assert_refused(
        &fx,
        &fx.publish(),
        &format!("required release asset missing or empty: docs/releases/{TAG}.md"),
    );

    fs::write(&notes, "").expect("empty notes");
    assert_refused(
        &fx,
        &fx.publish(),
        &format!("required release asset missing or empty: docs/releases/{TAG}.md"),
    );
}
