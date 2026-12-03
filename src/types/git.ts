/**
 * Git 数据类型定义
 * 与后端 src-tauri/src/git/ 的 serde 序列化结构对齐（snake_case，枚举 lowercase）
 */

/** 文件变更类型（对应后端 FileChangeType） */
export type FileChangeType =
  | "added"
  | "modified"
  | "deleted"
  | "renamed"
  | "copied"
  | "typechanged"
  | "untracked"
  | "conflicted";

/** 暂存状态（对应后端 StageStatus） */
export type StageStatus = "staged" | "unstaged" | "both";

/** 单个文件的 git 状态 */
export interface FileStatus {
  path: string;
  old_path: string | null;
  change_type: FileChangeType;
  stage_status: StageStatus;
  is_conflicted: boolean;
}

/** 工作区完整状态 */
export interface WorkingAreaStatus {
  staged: FileStatus[];
  unstaged: FileStatus[];
  untracked: FileStatus[];
  conflicted: FileStatus[];
  current_branch: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
}

/** 分支对应的实际远程、远端分支和本地跟踪引用。 */
export interface BranchUpstreamTarget {
  remote: string;
  remote_ref: string;
  tracking_ref: string;
}

/** 分支信息 */
export interface BranchInfo {
  name: string;
  full_name: string;
  commit_hash: string;
  subject: string;
  is_current: boolean;
  is_remote: boolean;
  upstream: string | null;
  ahead: number;
  behind: number;
}

/** 预览额外读取上游操作所需的完整引用，分支列表仍使用 BranchInfo。 */
export interface BranchPreviewInfo extends BranchInfo {
  /** 供手动同步校验的远程目标，未配置远程上游时为空。 */
  upstream_target: BranchUpstreamTarget | null;
  /** 本机缺少配置的上游引用，领先和落后数量未知。 */
  upstream_gone: boolean;
}

/** 用户二次确认绑定的合入操作。前端仅回传此快照，实际状态由 Git 重新校验。 */
export type IntegrationUndoTarget = {
  /** 当前本地分支完整引用。 */
  branch_ref: string;
  /** 确认时的分支顶端提交。 */
  head_hash: string;
  /** 右键选中的提交，已发布的提交可以早于分支顶端。 */
  commit_hash: string;
  /** 确认期间不得改变的上游同步目标。 */
  upstream: BranchUpstreamTarget;
  /** 本机记录的上游提交，执行前与服务器核对。 */
  upstream_hash: string;
} & (
  /** 未推送的最新合入回到 reflog 记录的合入前提交。 */
  | { mode: "local"; previous_hash: string }
  /** 已发布的提交反向应用相对第一父节点的改动。 */
  | { mode: "published"; first_parent: string; is_merge: boolean }
);

/** 存储（stash）条目 */
export interface StashInfo {
  /** stash 引用名，如 stash@{0} */
  index: string;
  /** 存储消息（已去掉 On branch: 前缀） */
  message: string;
  /** 来源分支 */
  branch: string;
  /** 提交哈希 */
  hash: string;
}

/** 标签信息 */
export interface TagInfo {
  name: string;
  commit_hash: string;
  subject: string;
  is_annotated: boolean;
  /** 标签时间；轻量标签使用目标提交时间 */
  date: string | null;
}

/** 提交信息（对应后端 CommitInfo） */
export interface CommitInfo {
  hash: string;
  short_hash: string;
  subject: string;
  body: string | null;
  author_name: string;
  author_email: string;
  /** ISO 8601 作者时间 */
  author_date: string;
  /** 相对时间描述，如 "2 hours ago" */
  relative_date: string;
  committer_name: string;
  commit_date: string;
  /** 父提交哈希列表 */
  parents: string[];
  is_merge: boolean;
  /** 关联的 ref 名称，如 "HEAD -> main" */
  refs: string[];
}

/** Git 提交作者的原始身份，姓名与邮箱共同用于精确筛选。 */
export interface CommitAuthor {
  name: string;
  email: string;
  /** 代表提交用于复用 Git 对作者关键词的匹配。 */
  sample_hash: string;
}

/** 日志查询参数（对应后端 LogQuery） */
export interface LogQuery {
  skip: number;
  limit: number;
  branch: string | null;
  search: string | null;
  /** 将关键词按字面匹配提交信息，查询结果支持分页。 */
  search_message_only?: boolean;
  /** 选中的精确作者，空数组表示不限制作者；多个作者按 OR 匹配。 */
  authors?: CommitAuthor[];
  /** 是否查询所有分支（--all），为 true 时忽略 branch */
  all_branches: boolean;
  /** 可选的仓库相对路径或目录 pathspec */
  path?: string | null;
  /** 是否使用拓扑顺序排列提交 */
  topo_order?: boolean;
  /** 遇到合并提交时，只沿第一个父提交继续查询。 */
  first_parent?: boolean;
  /** 可选的起始时间表达式 */
  since?: string | null;
  /** 可选的结束时间表达式 */
  until?: string | null;
}

/** 某一天的提交活动聚合数量 */
export interface CommitActivityDay {
  /** 日期（YYYY-MM-DD） */
  date: string;
  /** 当日提交数量 */
  count: number;
}

/** 分支操作结果（对应后端 BranchOperationResult） */
export interface BranchOperationResult {
  success: boolean;
  message: string;
  current_branch: string | null;
}

/** 两分支对比结果（对应后端 CompareResult） */
export interface CompareResult {
  ahead: number;
  behind: number;
}

/** 远程操作结果（对应后端 RemoteResult） */
export interface RemoteResult {
  success: boolean;
  message: string;
  has_conflict: boolean;
  status: WorkingAreaStatus | null;
}

/** 当前 git 操作状态（对应后端 OperationState） */
export type OperationState = "normal" | "merging" | "rebasing" | "cherrypicking" | "reverting" | "conflict";

/** diff 行类型（对应后端 DiffLineType） */
export type DiffLineType =
  | "context"
  | "added"
  | "deleted"
  | "hunkheader"
  | "fileheader"
  | "diffheader"
  | "meta";

/** 单行 diff 内容 */
export interface DiffLine {
  line_type: DiffLineType;
  content: string;
  old_line_no: number | null;
  new_line_no: number | null;
}

/** 一个 hunk（连续变更块） */
export interface DiffHunk {
  header: string;
  old_start: number;
  old_count: number;
  new_start: number;
  new_count: number;
  lines: DiffLine[];
}

/** 单条提交及其文件改动（多选提交逐条审查，对应后端 CommitDiff） */
export interface CommitDiff {
  hash: string;
  files: FileDiff[];
}

/** 单个文件的完整 diff */
export interface FileDiff {
  old_path: string;
  new_path: string;
  is_new: boolean;
  is_deleted: boolean;
  is_renamed: boolean;
  old_mode: string | null;
  new_mode: string | null;
  hunks: DiffHunk[];
  additions: number;
  deletions: number;
}

/** 单行 blame 作者信息（对应后端 BlameLine） */
export interface BlameLine {
  /** 文件中的最终行号，从 1 开始 */
  line: number;
  author_name: string;
  author_email: string;
  commit_hash: string;
  short_hash: string;
  /** 最后修改该行的提交时间（Unix 秒） */
  author_time: number;
  /** 最后修改该行的提交标题 */
  summary: string;
}
