# Watcher MVP v0.1：开源项目增量情报 CLI

## Summary

Watcher 是一个本地优先的开源项目增量情报工具。用户为项目配置 GitHub source 和关注 topic 后，Watcher 拉取新增 PR/Issue，保存 Markdown/TOML 本地知识库，并调用 OpenAI-compatible LLM 生成日报，帮助用户维护“相比之前认知，项目发生了什么变化”。

MVP 目标是跑通闭环：`init project -> add GitHub source -> run today/bootstrap delta -> LLM summary -> Markdown report -> README 安装使用说明`。

## Key Decisions

- 第一次 `watcher run` 不把 `last_successful_run_at` 设为 `0`，也不拉全历史。
- 当 source 没有运行状态时，进入 bootstrap 模式：只拉取项目时区“今天 00:00 到当前运行开始时间”的 PR/Issue 更新。
- 第一次成功运行后写入 `last_successful_run_at = run_started_at`；后续默认从该 cursor 增量拉取，避免漏跑。
- 如果用户想补历史，使用显式参数：`watcher run --since 2026-05-01`。
- LLM provider 第一版只实现 OpenAI-compatible API，支持 DeepSeek/OpenAI 这类 base URL + api key + model 配置。

## README 文案

**一句话：** Watcher helps you maintain a living mental model of fast-moving open source projects.

**中文介绍：** Watcher 是一个本地优先的开源动态追踪 CLI。你可以为一个项目配置 GitHub 仓库和关注 topic。第一次运行时，Watcher 会拉取今天的 PR/Issue 更新；之后每次运行会基于上次成功运行时间继续拉取增量更新，并用 LLM 生成 Markdown 日报。它关注的不是泛泛的新闻流，而是“这个项目相比我之前的理解，发生了哪些值得更新认知的变化”。

## Implementation Changes

- 使用 Rust 实现 CLI：`clap`、`serde`、`toml`、`reqwest`、`tokio`、`anyhow/thiserror`、`directories`。
- CLI 命令：
  - `watcher init <project-name>`：创建项目目录、`watcher.toml`、`sources/`、`reports/`。
  - `watcher config set github-token <token>`：写入 `~/.watcher/config.toml`。
  - `watcher config set llm --provider deepseek --base-url <url> --api-key <key> --model <model>`：配置 LLM。
  - `watcher source add <github-url>`：在当前项目添加 GitHub source。
  - `watcher run [project-path]`：第一次拉今天，后续从 `last_successful_run_at` 增量拉取并生成报告。
  - `watcher run --since <YYYY-MM-DD>`：手动指定历史补拉起点。
  - `watcher doctor [project-path]`：检查全局配置、项目配置、GitHub token、LLM 配置。
- 目录结构：
  - `~/.watcher/config.toml`：GitHub token、Hugging Face token 预留字段、LLM 配置。
  - `<project>/watcher.toml`：项目名、schema、timezone、sources、topics、summary 配置。
  - `<project>/sources/<source-id>/config.toml`：source 名称、类型、URL。
  - `<project>/sources/<source-id>/state.toml`：第一次成功运行后创建，保存 `last_successful_run_at`。
  - `<project>/sources/<source-id>/raw/YYYY-MM-DD.json`：GitHub API 返回摘要。
  - `<project>/sources/<source-id>/logs/YYYY-MM.md`：按天追加 delta。
  - `<project>/reports/YYYY-MM-DD.md`：LLM 生成的项目日报。
- 默认 topic：
  - `project_updates`：项目今天有什么重要变化？
  - `architecture_changes`：是否出现架构、模块边界、核心代码路径变化？
  - `community_signals`：哪些 PR/Issue 体现社区关注方向？

## First Run Rules

- 如果 `state.toml` 不存在：计算项目 timezone 下今天 00:00 到 `run_started_at` 的窗口，只抓这个窗口。
- 如果 `state.toml` 存在：从 `last_successful_run_at` 到 `run_started_at` 抓增量。
- 如果传入 `--since`：优先使用用户指定起点。
- 只有 GitHub delta 和 report 都成功写入后，才更新 `last_successful_run_at`。
- 如果没有配置 LLM，仍然保存 delta log，但跳过 report summary，并提示用户运行 `watcher config set llm ...`。

## Test Plan

- 单元测试：GitHub URL 解析、TOML 配置读写、source id 生成、bootstrap 今日窗口计算、cursor 窗口计算。
- Mock API 测试：模拟 GitHub PR/Issue 返回，验证 raw/log/report 文件生成。
- CLI 集成测试：`init -> config set -> source add -> run` 能在临时目录完成。
- 手动验收：添加 `sgl-project/sglang` 或 `sglang-omni`，第一次运行只生成今天的更新；第二次运行从上次成功时间继续增量拉取。

## Assumptions

- 安装第一版使用 `cargo install --path .`；卸载使用 `cargo uninstall watcher`。
- Homebrew、Hugging Face、blog、可视化规划、模块热力图和网页导出只保留后续扩展接口，不进入 MVP。
- Token 第一版明文保存在 `~/.watcher/config.toml`，README 明确这是 MVP 行为，后续再接系统 keychain。
