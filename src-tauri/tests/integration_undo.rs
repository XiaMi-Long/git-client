use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use git_client_lib::git::{BranchSyncAction, GitExecutor, IntegrationUndoTarget, OperationState};

const BRANCH_REF: &str = "refs/heads/beta";

/// Each test owns a working repository and a local bare upstream.
struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    remote: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("gittrail-undo-{name}-{}-{timestamp}", std::process::id()));
        let repo = root.join("work");
        let remote = root.join("upstream.git");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir(&remote).unwrap();
        let fixture = Self { root, repo, remote };
        git(&fixture.remote, &["init", "--bare"]);
        fixture.git(&["init", "-b", "beta"]);
        for (key, value) in [
            ("user.name", "Fixture"),
            ("user.email", "fixture@example.invalid"),
            ("commit.gpgSign", "false"),
            ("core.autocrlf", "false"),
            ("push.default", "simple"),
            ("core.hooksPath", fixture.root.to_str().unwrap()),
        ] {
            fixture.git(&["config", key, value]);
        }
        fixture.git(&["remote", "add", "origin", fixture.remote.to_str().unwrap()]);
        fixture.commit("base.txt", "base\n", "base");
        fixture.git(&["push", "-u", "origin", "beta"]);
        fixture
    }

    /// Read the actual Git state and fail the test on any unexpected process error.
    fn git(&self, args: &[&str]) -> String {
        git(&self.repo, args)
    }

    fn commit(&self, file: &str, contents: &str, subject: &str) -> String {
        fs::write(self.repo.join(file), contents).unwrap();
        self.git(&["add", "--", file]);
        self.git(&["commit", "-m", subject]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// Resolve the same snapshot requested by the desktop commit menu.
    async fn target(&self, hash: &str) -> Option<IntegrationUndoTarget> {
        GitExecutor::get_integration_undo_target(&self.repo, BRANCH_REF, hash).await.unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join(".missing-gitconfig"))
        .env("GIT_DEFAULT_REF_FORMAT", "files")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[tokio::test]
async fn forced_upstream_update_leaves_diverged_local_branch_protected() {
    let fixture = Fixture::new("diverged");
    let base = fixture.git(&["rev-parse", "HEAD"]);
    let old_head = fixture.commit("topic.txt", "same patch\n", "original topic");
    fixture.git(&["push"]);
    fixture.git(&["switch", "-c", "rewrite", &base]);
    fixture.commit("topic.txt", "same patch\n", "recreated topic");
    for index in 1..15 {
        fixture.commit("later.txt", &format!("{index}\n"), &format!("remote update {index}"));
    }
    fixture.git(&["push", "--force", "origin", "refs/heads/rewrite:refs/heads/beta"]);
    let tracking = GitExecutor::get_branch_info(&fixture.repo, BRANCH_REF).await.unwrap();
    assert_eq!((tracking.branch.ahead, tracking.branch.behind), (1, 15));

    let target = tracking.upstream_target.unwrap();
    for action in [BranchSyncAction::Pull, BranchSyncAction::Push] {
        assert!(GitExecutor::sync_branch_upstream(&fixture.repo, BRANCH_REF, &target, action).await.is_err());
    }
    assert_eq!(fixture.git(&["rev-parse", BRANCH_REF]), old_head);
    let remote_head = git(&fixture.remote, &["rev-parse", BRANCH_REF]);
    assert_eq!(fixture.git(&["rev-parse", "rewrite"]), remote_head);
}

#[tokio::test]
async fn undo_local_merge_preserves_earlier_commits_and_rejects_dirty_worktree() {
    let fixture = Fixture::new("local");
    let before_merge = fixture.commit("main.txt", "keep\n", "unpublished mainline work");
    fixture.git(&["switch", "-c", "topic", "origin/beta"]);
    fixture.commit("topic.txt", "topic\n", "topic work");
    fixture.git(&["switch", "beta"]);
    fixture.git(&["merge", "--no-ff", "--no-edit", "topic"]);
    let merge = fixture.git(&["rev-parse", "HEAD"]);
    let target = fixture.target(&merge).await.unwrap();

    // A confirmation made before local edits must not write to the repository.
    fs::write(fixture.repo.join("dirty.txt"), "keep me").unwrap();
    assert!(GitExecutor::undo_integration(&fixture.repo, &target).await.is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), merge);
    assert_eq!(fs::read_to_string(fixture.repo.join("dirty.txt")).unwrap(), "keep me");
    fs::remove_file(fixture.repo.join("dirty.txt")).unwrap();

    GitExecutor::undo_integration(&fixture.repo, &target).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), before_merge);
    assert_eq!(fixture.git(&["rev-list", "--count", "origin/beta..HEAD"]), "1");
    assert!(!fixture.repo.join("topic.txt").exists());
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}

#[tokio::test]
async fn undo_unpublished_fast_forward_removes_the_whole_integration() {
    let fixture = Fixture::new("fast-forward");
    let base = fixture.git(&["rev-parse", "HEAD"]);
    fixture.git(&["switch", "-c", "topic"]);
    fixture.commit("first.txt", "first\n", "first topic commit");
    let tip = fixture.commit("second.txt", "second\n", "second topic commit");
    fixture.git(&["switch", "beta"]);
    fixture.git(&["merge", "--ff-only", "topic"]);
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), tip);

    let target = fixture.target(&tip).await.unwrap();
    GitExecutor::undo_integration(&fixture.repo, &target).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(fixture.git(&["rev-parse", "topic"]), tip);
    assert_eq!(fixture.git(&["rev-list", "--count", "origin/beta..HEAD"]), "0");
    assert!(!fixture.repo.join("first.txt").exists());
    assert!(!fixture.repo.join("second.txt").exists());
}

#[tokio::test]
async fn undo_published_merge_keeps_mainline_and_pushes_normally() {
    let fixture = Fixture::new("published");
    fixture.git(&["switch", "-c", "topic"]);
    let side_commit = fixture.commit("topic.txt", "topic\n", "topic work");
    fixture.git(&["switch", "beta"]);
    fixture.commit("main.txt", "keep\n", "mainline work");
    fixture.git(&["merge", "--no-ff", "--no-edit", "topic"]);
    let merge = fixture.git(&["rev-parse", "HEAD"]);
    let later = fixture.commit("later.txt", "keep\n", "later work");
    fixture.git(&["push"]);

    assert!(fixture.target(&side_commit).await.is_none());
    let target = fixture.target(&merge).await.unwrap();
    GitExecutor::undo_integration(&fixture.repo, &target).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), later);
    assert_eq!(fixture.git(&["diff", "--name-status", "HEAD^", "HEAD"]), "D\ttopic.txt");
    assert_eq!(git(&fixture.remote, &["rev-parse", BRANCH_REF]), later);
    fixture.git(&["push"]);
    assert_eq!(git(&fixture.remote, &["rev-parse", BRANCH_REF]), fixture.git(&["rev-parse", "HEAD"]));
}

#[tokio::test]
async fn undo_published_conflict_can_abort_and_continue() {
    let fixture = Fixture::new("conflict");
    let selected = fixture.commit("base.txt", "selected\n", "selected change");
    let later = fixture.commit("base.txt", "later\n", "later change");
    fixture.git(&["push"]);
    let target = fixture.target(&selected).await.unwrap();

    assert!(GitExecutor::undo_integration(&fixture.repo, &target).await.is_err());
    assert_eq!(GitExecutor::get_operation_state(&fixture.repo).await.unwrap(), OperationState::Reverting);
    GitExecutor::abort_operation(&fixture.repo).await.unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), later);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");

    assert!(GitExecutor::undo_integration(&fixture.repo, &target).await.is_err());
    fs::write(fixture.repo.join("base.txt"), "resolved\n").unwrap();
    GitExecutor::mark_resolved(&fixture.repo, "base.txt").await.unwrap();
    assert_eq!(GitExecutor::get_operation_state(&fixture.repo).await.unwrap(), OperationState::Reverting);
    GitExecutor::revert_continue(&fixture.repo).await.unwrap();
    assert_eq!(GitExecutor::get_operation_state(&fixture.repo).await.unwrap(), OperationState::Normal);
    assert_eq!(fixture.git(&["rev-parse", "HEAD^"]), later);
    assert_eq!(fixture.git(&["show", "HEAD:base.txt"]), "resolved");
}

#[tokio::test]
async fn undo_local_merge_rejects_upstream_updated_by_another_client() {
    let fixture = Fixture::new("stale");
    let upstream = fixture.git(&["rev-parse", "origin/beta"]);
    fixture.git(&["switch", "-c", "topic"]);
    fixture.commit("topic.txt", "topic\n", "topic work");
    fixture.git(&["switch", "beta"]);
    fixture.git(&["merge", "--no-ff", "--no-edit", "topic"]);
    let merge = fixture.git(&["rev-parse", "HEAD"]);
    let target = fixture.target(&merge).await.unwrap();

    // Simulate a push from a second client without refreshing the working repository's tracking ref.
    fixture.git(&["push", "origin", "HEAD:refs/heads/other"]);
    git(&fixture.remote, &["update-ref", BRANCH_REF, &merge, &upstream]);
    assert_eq!(fixture.git(&["rev-parse", "origin/beta"]), upstream);
    assert!(GitExecutor::undo_integration(&fixture.repo, &target).await.is_err());
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), merge);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}
