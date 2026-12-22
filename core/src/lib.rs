//! rumi-core —— `rumi-ui`（CPUI 桌面端）与 `rumi-server`（HTTP API / Web UI）共用的后端核心。
//!
//! 零 UI、零截屏、零 tokio/axum 依赖：
//! - [`settings`]：`config.toml` 持久化、兼容 `[server]`/`port`/`token` 与全局快照
//! - [`logger`]：本地时区落盘日志 + 启动轮转 + stderr 双写
//! - [`plugins`]：可实例化的 Umi 插件进程管理与 schema 解析/类型回调
//! - [`pipeline`]：图像掩码、后处理、双层 PDF 与二维码纯/阻塞管线
//! - [`backend`]：统一门面 [`RumiBackend`]

pub mod backend;
pub mod logger;
pub mod pipeline;
pub mod plugins;
pub mod settings;

pub use backend::RumiBackend;
pub use pipeline::{OcrOutcome, OcrRequestOpts, PageResult, PageSource, ProcKind, UmiLine};
pub use settings::{AppConfigCompat, EngineChoice, PickerMode, PluginOptions, Settings, WindowState};
