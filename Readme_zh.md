# Watcher 中文说明

Watcher 是一个本地优先的 Rust CLI，用来跟踪 GitHub 仓库的 Issue 和 Pull Request 更新，并通过 OpenAI 兼容的 LLM API 生成 Markdown 日报。

它解决的问题是：当一个开源项目变化很快时，帮助你回答“从上次查看到现在，这个项目发生了什么变化”。

## 核心能力

- 初始化本地 Watcher 项目目录。
- 配置 GitHub token 和可选的 LLM provider。
- 添加 GitHub 仓库作为跟踪源。
- 抓取当天或增量时间窗口内的 Issue/PR 更新。
- 将原始 GitHub 数据保存为本地 NDJSON。
- 将规范化后的变更保存为 Markdown delta log。
- 在配置 LLM 后生成按主题组织的日报。
- 支持 `--since` 回填历史日期范围。
- 提供 `doctor` 命令检查配置、token、项目目录和 source 可访问性。

## 安装

在仓库根目录执行：

```bash
cargo install --path .
```

卸载：

```bash
cargo uninstall watcher
```

开发时也可以直接运行：

```bash
cargo run -- --help
```

## 快速开始

```bash
# 1. 初始化一个 watcher 项目
watcher init my-project

# 2. 配置 GitHub token
watcher config set github-token <your-github-token>

# 3. 进入项目目录
cd my-project

# 4. 添加 GitHub 仓库作为跟踪源
watcher source add https://github.com/sgl-project/sglang

# 5. 执行采集
watcher run
```

如果你不在项目目录内，也可以显式传入项目路径：

```bash
watcher run my-project
```

## 常用命令

### 初始化项目

```bash
watcher init <project-name-or-path>
```

该命令会创建：

```text
<project>/
  watcher.toml
  sources/
  reports/
```

### 配置 GitHub Token

```bash
watcher config set github-token <token>
```

配置会写入：

```text
~/.watcher/config.toml
```

也可以使用环境变量覆盖配置文件：

```bash
export WATCHER_GITHUB_TOKEN=<token>
```

### 配置 LLM

Watcher 使用 OpenAI 兼容的 `/v1/chat/completions` 接口。

OpenAI 示例：

```bash
watcher config set llm \
  --provider openai \
  --base-url https://api.openai.com \
  --api-key <key> \
  --model gpt-4o
```

DeepSeek 示例：

```bash
watcher config set llm \
  --provider deepseek \
  --base-url https://api.deepseek.com \
  --api-key <key> \
  --model deepseek-chat
```

也可以使用环境变量覆盖 LLM API key：

```bash
export WATCHER_LLM_API_KEY=<key>
```

### 查看配置

```bash
watcher config get github_token
watcher config get llm.provider
watcher config get llm.base_url
watcher config get llm.api_key
watcher config get llm.model
```

token 和 api key 会显示为 `[set]`，不会直接打印明文。

### 添加跟踪源

需要在 Watcher 项目目录内执行：

```bash
watcher source add https://github.com/owner/repo
```

Watcher 会把 source 保存在：

```text
sources/<owner-repo>/
  config.toml
```

当前 MVP 只支持 `github.com/owner/repo` 形式的 GitHub 仓库 URL。

### 查看跟踪源

```bash
watcher source list
```

### 删除跟踪源

```bash
watcher source remove <source-id> --yes
```

删除 source 会移除该 source 下的配置、原始数据和日志。

### 执行正常采集

```bash
watcher run
```

行为：

- 第一次运行：从项目时区当天 00:00 采集到当前运行时间。
- 后续运行：从 `state.toml` 中记录的 `last_successful_run_at` 增量采集到当前运行时间。
- 如果 LLM 未配置：仍然保存 raw 数据和 delta log，跳过日报生成，退出码为 0。
- 如果 LLM 已配置但报告生成失败：保留 delta 数据，不推进 cursor，退出码为 5。

### 回填历史数据

```bash
watcher run --since 2026-05-01
```

行为：

- 从指定日期开始按天回填。
- 每天写入对应日期的 raw/log/report 文件。
- 回填不会更新正常增量 cursor。
- 如果目标报告已存在，会追加 `Backfill` 小节。

### 重置并重跑今天的数据

```bash
watcher run --reset-today
```

该命令会先删除今天的 raw 文件、delta log 和日报，然后把每个 source 的 cursor 重置到项目时区今天 00:00，再重新执行采集和总结。

适用场景：

- 今天的 LLM 总结失败了，想重新生成。
- 今天的本地 raw/log 文件不完整。
- 修改了采集或总结逻辑后，想重新拉取今天的数据。

`--reset-today` 不能和 `--since` 一起使用。

### 检查配置和项目状态

```bash
watcher doctor
watcher doctor <project-path>
```

`doctor` 会检查：

- 全局配置是否可解析。
- GitHub token 是否存在。
- LLM 配置是否完整。
- 项目配置是否可解析。
- source 仓库是否可访问。
- `sources/` 和 `reports/` 是否可写。

LLM 未配置只是 warning，因为报告生成是可选能力。

## GitHub 限流策略

Watcher 使用带 token 的 GitHub REST 请求。按 GitHub 当前 REST API 规则，personal token 的 primary limit 是每小时 5,000 次请求；多数 REST `GET` 请求按 1 point 计入 secondary limit，secondary REST 限额是每分钟 900 points。

当前实现的策略：

- 每页最多请求 100 条，按 `Link` header 继续分页。
- 使用 ETag / `If-None-Match`，未变化时接受 `304 Not Modified`，避免重复拉取。
- 对 `403` / `429` 限流响应最多重试 3 次。
- 优先遵守 `Retry-After`。
- 如果 `x-ratelimit-remaining = 0`，按 `x-ratelimit-reset` 计算等待时间。
- 如果没有明确 reset 时间，则按 secondary limit 使用指数退避，起始等待 60 秒。

## 运行后的项目数据结构

一个典型 Watcher 项目运行后会长这样：

```text
<project>/
  watcher.toml
  .watcher.lock
  sources/
    <source-id>/
      config.toml
      state.toml
      raw/
        YYYY-MM-DD.json
      logs/
        YYYY-MM-DD.md
  reports/
    YYYY-MM-DD.md
```

字段含义：

- `watcher.toml`：项目级配置，包括项目名、schema 版本、时区和日报主题。
- `.watcher.lock`：运行中的锁文件，用来避免同一个项目并发执行多个 `watcher run`。
- `sources/<source-id>/config.toml`：单个 GitHub 仓库的 source 配置。
- `sources/<source-id>/state.toml`：单个 source 的增量 cursor，包括最后成功运行时间和 ETag。
- `sources/<source-id>/raw/YYYY-MM-DD.json`：GitHub API 原始数据，NDJSON 格式，一行一个 Issue 或 PR。
- `sources/<source-id>/logs/YYYY-MM-DD.md`：规范化后的本地变更日志。
- `reports/YYYY-MM-DD.md`：LLM 生成的项目级日报。

## 运行流程

`watcher run` 的主流程如下：

1. 检查目标目录是否是 Watcher 项目。
2. 获取 `.watcher.lock`，避免并发运行。
3. 读取 `watcher.toml`、全局配置和 GitHub token。
4. 遍历 `sources/` 下的每个 source。
5. 根据是否存在 `state.toml` 计算时间窗口。
6. 调用 GitHub Issues 和 Pulls API。
7. 过滤不在窗口内的数据，并从 Issues 结果中排除 PR。
8. 保存 raw NDJSON 和 Markdown delta log。
9. 如果配置了 LLM，生成 `reports/YYYY-MM-DD.md`。
10. 根据采集和报告结果决定是否推进每个 source 的 cursor。
11. 释放 lock 并返回退出码。

## Cursor 推进规则

Watcher 的 cursor 是 per-source 的，不是项目全局的。

| GitHub 采集 | LLM 配置 | 报告生成 | Cursor |
| --- | --- | --- | --- |
| 成功 | 已配置 | 成功 | 推进 |
| 成功 | 未配置 | 跳过 | 推进 |
| 成功 | 已配置 | 失败 | 不推进 |
| 失败 | 任意 | 任意 | 不推进 |

这样可以保证：如果 GitHub 数据已经保存但 LLM 报告失败，下次运行仍会覆盖这个时间窗口，并依靠 `node_id` 去重避免重复日志。

## 退出码

| 退出码 | 含义 |
| --- | --- |
| 0 | 成功 |
| 1 | 用法或输入错误 |
| 2 | 配置错误 |
| 3 | GitHub 鉴权错误 |
| 4 | 网络或 GitHub API 错误 |
| 5 | 部分成功，例如已采集但 LLM 报告失败 |

## 安全说明

### Token 存储

当前 MVP 会把 GitHub token 和 LLM API key 保存在 `~/.watcher/config.toml`。在 Unix 系统上，配置文件权限会设置为 `600`。

如果不想写入配置文件，可以使用环境变量：

```bash
export WATCHER_GITHUB_TOKEN=<token>
export WATCHER_LLM_API_KEY=<key>
```

环境变量优先级高于配置文件。

### LLM 隐私边界

Watcher 发给 LLM 的内容只包含：

- Issue/PR 标题
- 编号
- labels
- state
- 更新时间

完整正文、评论和原始 API 响应会保存在本地 raw 文件中，但不会进入 LLM prompt。

## 开发与验证

构建：

```bash
cargo build
```

运行测试：

```bash
cargo test
```

查看 CLI 帮助：

```bash
cargo run -- --help
cargo run -- source --help
cargo run -- config --help
```

格式检查：

```bash
cargo fmt --check
```

## 适用范围和限制

当前版本是 MVP：

- 只支持 GitHub 仓库 URL，不支持 org feed、saved search 或 GitHub Enterprise。
- 本地文件是主要存储方式，不使用数据库。
- LLM 报告是可选功能；没有配置 LLM 时仍可以完成采集和本地日志生成。
- Token 还没有接入系统 keychain，生产环境使用时建议优先考虑环境变量或后续 keychain 集成。

## License

MIT
