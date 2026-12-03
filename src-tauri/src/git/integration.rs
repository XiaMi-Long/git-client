//! 撤销当前分支上的合入，按上游是否包含所选提交选择回退或反向提交。
//!
//! 仅本地撤销依赖 reflog 识别合入前的位置，已发布提交按 Git 主线计算反向改动。
//! @changeLog
//! - 2026-11-21: Created. 校验合入来源、远程上游和工作区后撤销本地合入。
//! - 2026-11-21: Updated. 阻止回退覆盖同名或路径冲突的本地忽略文件。

use std::{path::Path, time::Duration};

use serde::{Deserialize, Serialize};

use super::{
    executor::GitExecutor,
    types::{GitError, GitResult},
    BranchUpstreamTarget,
};

/// 旧版 Git 不会向管道及时回报 prepare，不能用以下流程锁住引用再更新文件。
const MIN_UNDO_GIT_VERSION: (u32, u32) = (2, 34);
/// 只读查询上游的超时；网络或认证异常不能一直阻塞撤销。
const UPSTREAM_CHECK_TIMEOUT: Duration = Duration::from_secs(8);

/// 用户确认时绑定当前分支、选中的提交及上游，避免将确认用于新的仓库状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationUndoTarget {
    branch_ref: String,
    head_hash: String,
    commit_hash: String,
    upstream: BranchUpstreamTarget,
    upstream_hash: String,
    #[serde(flatten)]
    action: IntegrationUndoAction,
}

/// 未推送的最新合入回到 reflog 记录的位置，已发布的提交用反向提交撤销。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
enum IntegrationUndoAction {
    Local { previous_hash: String },
    Published { first_parent: String, is_merge: bool },
}

/// Git 的 reflog 可区分最新一次移动是挑拣、合并提交还是快进合并。
enum IntegrationKind {
    CherryPick,
    MergeCommit,
    FastForward,
}

impl IntegrationKind {
    /// 从 Git 记录的操作识别合入类型；普通提交标题即使写着 merge 也不会匹配。
    fn from_reflog(message: &str) -> Option<Self> {
        let (action, subject) = message.split_once(':')?;
        match action {
            "cherry-pick" | "commit (cherry-pick)" => Some(Self::CherryPick),
            "commit (merge)" => Some(Self::MergeCommit),
            _ if action == "merge" || action.starts_with("merge ") => {
                if subject.trim() == "Fast-forward" {
                    Some(Self::FastForward)
                } else {
                    Some(Self::MergeCommit)
                }
            }
            _ => None,
        }
    }
}

/// 用户确认的状态失效时，沿用分支操作的刷新提示。
pub(super) fn stale_undo_target() -> GitError {
    GitError::CommandFailed {
        stderr: "请刷新分支信息后重试".to_owned(),
        exit_code: None,
    }
}

impl GitExecutor {
    /// 读取选中提交的本地资格快照。远程服务器在用户确认后核对。
    pub async fn get_integration_undo_target(
        repo_path: &Path,
        branch_ref: &str,
        commit_hash: &str,
    ) -> GitResult<Option<IntegrationUndoTarget>> {
        // 当前检出分支与远程上游共同决定撤销方式。
        if !branch_ref.starts_with("refs/heads/") {
            return Ok(None);
        }
        let preview = Self::get_branch_info(repo_path, branch_ref).await?;
        if !preview.branch.is_current || preview.upstream_gone {
            return Ok(None);
        }
        let Some(upstream) = preview.upstream_target else {
            return Ok(None);
        };
        let head_ref = Self::run_git(repo_path, &["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]).await?;
        if head_ref.trim_end() != branch_ref
            || !Self::is_integration_undo_worktree_clean(repo_path, branch_ref).await?
        {
            return Ok(None);
        }
        let head_hash = preview.branch.commit_hash;

        // 浅克隆可能看不到共同祖先；快照中的提交必须是完整哈希。
        let shallow = Self::run_git(repo_path, &["rev-parse", "--is-shallow-repository"]).await?;
        if shallow.trim() != "false"
            || commit_hash.len() != head_hash.len()
            || !commit_hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Ok(None);
        }
        let tracking_commit = format!("{}^{{commit}}", upstream.tracking_ref);
        let tracking_hash = Self::run_git(repo_path, &["rev-parse", "--verify", &tracking_commit]).await?;
        let tracking_hash = tracking_hash.trim();
        // 普通推送应落到本次判断使用的上游。
        let push_ref = Self::run_git(repo_path, &["rev-parse", "--verify", "--symbolic-full-name", "@{push}"]).await?;
        if push_ref.trim_end() != upstream.tracking_ref {
            return Ok(None);
        }

        let action = if Self::branch_commit_is_ancestor(repo_path, commit_hash, tracking_hash).await? {
            // 仅撤销当前分支主线上的提交。合并中的侧线提交应通过合并记录整体撤销。
            if !Self::branch_commit_is_ancestor(repo_path, tracking_hash, &head_hash).await? {
                return Ok(None);
            }
            let Some(action) = Self::published_undo_action(repo_path, &head_hash, commit_hash).await? else {
                return Ok(None);
            };
            action
        } else {
            if head_hash != commit_hash {
                return Ok(None);
            }
            let Some(previous_hash) = Self::integration_undo_base(repo_path, branch_ref, &head_hash).await? else {
                return Ok(None);
            };
            let git_version = Self::detect_version().await?;
            if (git_version.major, git_version.minor) < MIN_UNDO_GIT_VERSION
                || Self::integration_changes_submodules(repo_path, &head_hash, &previous_hash).await?
                || !Self::integration_is_unpublished(repo_path, &head_hash, &previous_hash, tracking_hash).await?
            {
                return Ok(None);
            }
            IntegrationUndoAction::Local { previous_hash }
        };

        Ok(Some(IntegrationUndoTarget {
            branch_ref: branch_ref.to_owned(),
            head_hash,
            commit_hash: commit_hash.to_owned(),
            upstream,
            upstream_hash: tracking_hash.to_owned(),
            action,
        }))
    }

    /// 提取已发布提交的主线父节点，拒绝根提交、侧线提交和会移动子模块指针的反向操作。
    async fn published_undo_action(
        repo_path: &Path,
        head_hash: &str,
        commit_hash: &str,
    ) -> GitResult<Option<IntegrationUndoAction>> {
        let parents = Self::run_git(repo_path, &["rev-list", "--parents", "-n", "1", commit_hash, "--"]).await?;
        let mut parents = parents.split_whitespace().skip(1);
        let Some(first_parent) = parents.next() else {
            return Ok(None);
        };
        let is_merge = parents.next().is_some();
        let boundary = format!("^{first_parent}");
        let mainline = Self::run_git(repo_path, &["rev-list", "--first-parent", head_hash, &boundary, "--"]).await?;
        if !mainline.lines().any(|hash| hash == commit_hash)
            || Self::integration_changes_submodules(repo_path, commit_hash, first_parent).await?
        {
            return Ok(None);
        }
        Ok(Some(IntegrationUndoAction::Published {
            first_parent: first_parent.to_owned(),
            is_merge,
        }))
    }

    /// 按用户确认的对象撤销合入，写入前再次核对状态，不能将旧确认用于新提交。
    pub async fn undo_integration(repo_path: &Path, target: &IntegrationUndoTarget) -> GitResult<()> {
        // 其他客户端可能已推送或改写上游。查询时保留本机引用，返回后复核本地快照。
        let current = Self::get_integration_undo_target(repo_path, &target.branch_ref, &target.commit_hash).await?;
        if current.as_ref() != Some(target) {
            return Err(stale_undo_target());
        }
        if !Self::integration_upstream_matches_server(repo_path, &target.upstream, &target.upstream_hash).await? {
            return Err(stale_undo_target());
        }
        match &target.action {
            IntegrationUndoAction::Local { previous_hash } => {
                Self::update_head_for_integration_undo(
                    repo_path,
                    &target.branch_ref,
                    &target.head_hash,
                    previous_hash,
                    &target.upstream.tracking_ref,
                    &target.upstream_hash,
                ).await
            }
            IntegrationUndoAction::Published { first_parent, is_merge } => {
                Self::ensure_no_ignored_integration_overwrite(repo_path, &target.commit_hash, first_parent).await?;
                let latest_upstream = Self::run_git(repo_path, &["rev-parse", "--verify", &target.upstream.tracking_ref]).await?;
                let latest = Self::get_branch_info(repo_path, &target.branch_ref).await?;
                if latest_upstream.trim_end() != target.upstream_hash
                    || !latest.branch.is_current
                    || latest.branch.commit_hash != target.head_hash
                    || latest.upstream_target.as_ref() != Some(&target.upstream)
                    || !Self::is_integration_undo_worktree_clean(repo_path, &target.branch_ref).await?
                {
                    return Err(stale_undo_target());
                }
                // Git 负责三方反向应用及冲突状态。以第一父节点为主线，保留目标分支历史。
                let mut args = vec!["revert", "--no-edit"];
                if *is_merge {
                    args.extend(["--mainline", "1"]);
                }
                args.extend(["--", &target.commit_hash]);
                Self::run_git(repo_path, &args).await?;
                Ok(())
            }
        }
    }

    /// 只接受当前分支最后一条移动记录，并核对合入前哈希确实属于同一条历史。
    async fn integration_undo_base(
        repo_path: &Path,
        branch_ref: &str,
        head_hash: &str,
    ) -> GitResult<Option<String>> {
        // 1. 读取分支自己的 reflog，避免普通的分支切换记录干扰判断。
        let reflog = Self::run_git(repo_path, &[
            "reflog", "show", "--max-count=2", "--no-notes", "--no-show-signature",
            "--no-color", "--format=%H%x00%gs", branch_ref, "--",
        ])
        .await?;
        let mut entries = reflog.lines();
        let latest_entry = entries.next().and_then(|entry| entry.split_once('\0'));
        let previous_entry = entries.next().and_then(|entry| entry.split_once('\0'));
        let (Some((latest_hash, message)), Some((logged_previous, _))) = (latest_entry, previous_entry) else {
            return Ok(None);
        };
        let Some(kind) = IntegrationKind::from_reflog(message) else {
            return Ok(None);
        };
        if latest_hash != head_hash || logged_previous == head_hash {
            return Ok(None);
        }

        // 2. reflog 被清理后可能出现断档。不能把断档之前的提交误当成本次合入前的位置。
        let previous_ref = format!("{branch_ref}@{{1}}^{{commit}}");
        let previous = Self::run_git_raw(Some(repo_path), &["rev-parse", "--verify", &previous_ref]).await?;
        let is_continuous = previous.status.success()
            && previous.stderr.is_empty()
            && String::from_utf8_lossy(&previous.stdout).trim_end() == logged_previous;
        if !is_continuous {
            return Ok(None);
        }

        // 3. 非快进操作必须直接接在原提交后；快进则以 reflog 记录的祖先为准。
        let matches_history = match kind {
            IntegrationKind::FastForward => {
                Self::branch_commit_is_ancestor(repo_path, logged_previous, head_hash).await?
            }
            IntegrationKind::CherryPick | IntegrationKind::MergeCommit => {
                let parents = Self::run_git(repo_path, &["rev-list", "--parents", "-n", "1", head_hash, "--"]).await?;
                let mut hashes = parents.split_whitespace();
                let starts_at_previous = hashes.next() == Some(head_hash) && hashes.next() == Some(logged_previous);
                let has_second_parent = hashes.next().is_some();
                starts_at_previous && (has_second_parent == matches!(kind, IntegrationKind::MergeCommit))
            }
        };
        Ok(matches_history.then(|| logged_previous.to_owned()))
    }

    /// 检查进行中的 Git 操作及所有未提交改动。其他工作树共用该分支时也不能回退。
    pub(super) async fn is_integration_undo_worktree_clean(repo_path: &Path, branch_ref: &str) -> GitResult<bool> {
        // 1. 单看工作区状态会漏掉已经暂存完冲突解决结果、但还在进行中的操作。
        let git_dir = Self::run_git(repo_path, &["rev-parse", "--absolute-git-dir"]).await?;
        let git_dir = Path::new(git_dir.trim_end_matches(['\r', '\n']));
        for operation_path in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply", "sequencer"] {
            if git_dir.join(operation_path).try_exists()? {
                return Ok(false);
            }
        }

        // 2. 绕过隐藏未跟踪项或子模块的配置，不能因为用户的展示偏好就把工作区当作干净。
        let status = Self::run_git(repo_path, &[
            "--no-optional-locks", "status", "--porcelain=v1", "-z", "--untracked-files=normal", "--ignore-submodules=none",
        ])
        .await?;
        if !status.is_empty() {
            return Ok(false);
        }
        let worktrees = Self::run_git(repo_path, &["worktree", "list", "--porcelain"]).await?;
        let checked_out_count = worktrees.lines()
            .filter(|entry| entry.strip_prefix("branch ") == Some(branch_ref))
            .count();
        Ok(checked_out_count == 1)
    }

    /// 更新工作区和索引前保护本地忽略项；Git 的 read-tree 可能覆盖这些未跟踪的文件。
    pub(super) async fn update_integration_undo_tree(
        repo_path: &Path,
        from_hash: &str,
        to_hash: &str,
    ) -> GitResult<()> {
        Self::ensure_no_ignored_integration_overwrite(repo_path, from_hash, to_hash).await?;
        // 两棵树交给 Git 处理，保留 Git 自身对未提交改动和非忽略文件的检查。
        Self::run_git(repo_path, &["read-tree", "-m", "-u", "--no-recurse-submodules", from_hash, to_hash]).await?;
        Ok(())
    }

    /// 保护反向应用会重新写入的路径，避免覆盖用户本地忽略的文件。
    async fn ensure_no_ignored_integration_overwrite(repo_path: &Path, from_hash: &str, to_hash: &str) -> GitResult<()> {
        // 仓库可从子目录打开；忽略项必须从仓库根目录读取，才能覆盖工作树中的所有写入路径。
        let repo_root = Self::get_repo_root(repo_path).await?;
        let repo_path = repo_root.as_path();

        // 1. 只检查将被写入的新路径。删除或修改两边都已跟踪的路径不会占用忽略项的位置。
        let restored_paths = Self::run_git(repo_path, &[
            "diff-tree", "-r", "--no-commit-id", "--no-renames", "--diff-filter=A",
            "--name-only", "-z", from_hash, to_hash, "--",
        ])
        .await?;
        if !restored_paths.is_empty() {
            // 2. Git 可以折叠整个忽略目录；既拦截同名文件，也拦截文件和目录互相替换。
            let ignored_paths = Self::run_git(repo_path, &[
                "ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z", "--",
            ])
            .await?;
            let restored_paths: Vec<String> = restored_paths.split_terminator('\0').map(str::to_uppercase).collect();
            for ignored_path in ignored_paths.split_terminator('\0') {
                // 在大小写不敏感的工作区，大小写不同的 Git 路径仍可能落到同一个文件。
                let protected_path = ignored_path.trim_end_matches('/').to_uppercase();
                let conflicts_with_restored_path = restored_paths.iter().any(|restored_path| {
                    restored_path == &protected_path
                        || restored_path.strip_prefix(protected_path.as_str()).is_some_and(|suffix| suffix.starts_with('/'))
                        || protected_path.strip_prefix(restored_path.as_str()).is_some_and(|suffix| suffix.starts_with('/'))
                });
                if conflicts_with_restored_path {
                    return Err(GitError::CommandFailed {
                        stderr: format!("The following untracked working tree files would be overwritten by checkout:\n\t{ignored_path}"),
                        exit_code: None,
                    });
                }
            }
        }

        Ok(())
    }

    /// 识别 Git 记录的子模块指针变化，不读取或移动子模块仓库的本地引用。
    async fn integration_changes_submodules(repo_path: &Path, head_hash: &str, previous_hash: &str) -> GitResult<bool> {
        const GITLINK_MODE: &str = "160000";
        let changes = Self::run_git(repo_path, &[
            "diff-tree", "--raw", "--no-commit-id", "--no-renames", "--ignore-submodules=none", "-r", head_hash, previous_hash, "--",
        ])
        .await?;
        Ok(changes.lines().filter_map(|line| line.strip_prefix(':')).any(|change| {
            change.split_whitespace().take(2).any(|mode| mode == GITLINK_MODE)
        }))
    }

    /// 检查合入引入的提交是否有部分已经出现在上游。
    async fn integration_is_unpublished(
        repo_path: &Path,
        head_hash: &str,
        previous_hash: &str,
        tracking_hash: &str,
    ) -> GitResult<bool> {
        // 快进后只推送其中一部分的情况同样不能回退。
        let bases = Self::run_git_raw(Some(repo_path), &["merge-base", "--all", head_hash, tracking_hash]).await?;
        if !matches!(bases.status.code(), Some(0) | Some(1)) {
            return Ok(false);
        }
        for base in String::from_utf8_lossy(&bases.stdout).lines() {
            if !Self::branch_commit_is_ancestor(repo_path, base, previous_hash).await? {
                return Ok(false);
            }
        }

        Ok(true)
    }

    /// 核对实际跟踪的远端分支。上游移动时应刷新后重新确认。
    async fn integration_upstream_matches_server(repo_path: &Path, upstream: &BranchUpstreamTarget, tracking_hash: &str) -> GitResult<bool> {
        let advertised_ref = Self::run_git_with_timeout(repo_path, &[
            "-c", "credential.interactive=false", "ls-remote", "--exit-code", "--refs", "--",
            upstream.remote.as_str(), upstream.remote_ref.as_str(),
        ], UPSTREAM_CHECK_TIMEOUT)
        .await?;
        Ok(advertised_ref.trim_end().split_once('\t') == Some((tracking_hash, upstream.remote_ref.as_str())))
    }
}
