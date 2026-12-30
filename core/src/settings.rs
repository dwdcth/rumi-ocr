//! settings —— `~/.config/rumi/config.toml` 设置持久化（桌面端与服务端共用）。
//!
//! 兼容策略：
//! - 桌面端写入 `http_port` / `token` / `engine` / `lang` / `theme` / `layout` /
//!   `ignore_rules` / `ignore_regions` / `formula_mode` / `[plugins.<名>.global/.local]` 等；
//! - 服务端历史写法（顶层 `port`、`[server]` 分节覆盖 `port`/`token`、插件表内直接写数值/布尔）
//!   均可在 [`load_from`] 时无损解析。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const DEFAULT_HOTKEY: &str = "alt+q";
pub const DEFAULT_PORT: u16 = 1224;
pub const DEFAULT_LANG: &str = "zh_CN";
pub const DEFAULT_THEME: &str = "light";
pub const DEFAULT_FRAMELESS: bool = false;
pub const DEFAULT_CLOSE_TO_TRAY: bool = true;
pub const DEFAULT_HIDE_ON_CAPTURE: bool = true;
pub const DEFAULT_LAUNCH_AT_LOGIN: bool = false;
pub const DEFAULT_LAUNCH_MINIMIZED: bool = false;
pub const DEFAULT_DESKTOP_SHORTCUT: bool = false;
pub const DEFAULT_PICKER_MODE: &str = "auto";
pub const DEFAULT_LAYOUT: &str = "by_line";
pub const ENGINE_NATIVE: &str = "native";
pub const MAX_IGNORE_REGIONS: usize = 16;

/// 引擎选择（config.toml 的 `engine` 字段语义）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineChoice {
    Native,
    Plugin(String),
}

impl EngineChoice {
    /// 解析 `engine` 字符串；空/未设置/未知写法一律回退 native。
    pub fn parse(s: &str) -> Self {
        let s = s.trim();
        match s.strip_prefix("plugin:") {
            Some(name) if !name.trim().is_empty() => EngineChoice::Plugin(name.trim().to_string()),
            Some(_) => EngineChoice::Native,
            None => match s {
                "native" | "" => EngineChoice::Native,
                other => {
                    eprintln!("rumi-core：未知 engine 配置 {other:?}，按 native 处理");
                    EngineChoice::Native
                }
            },
        }
    }

    pub fn label(&self) -> String {
        match self {
            EngineChoice::Native => ENGINE_NATIVE.into(),
            EngineChoice::Plugin(name) => format!("plugin:{name}"),
        }
    }
}

/// 窗口几何（物理/逻辑像素）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// 单个插件的持久化 options（键 → 字符串值）。
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PluginOptions {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub global: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub local: BTreeMap<String, String>,
}

fn is_secret_key(k: &str) -> bool {
    let lower = k.to_ascii_lowercase();
    ["key", "token", "secret", "password", "pwd", "auth", "cookie"]
        .iter()
        .any(|needle| lower.contains(needle))
}

struct RedactedMap<'a>(&'a BTreeMap<String, String>);

impl std::fmt::Debug for RedactedMap<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut m = f.debug_map();
        for (k, v) in self.0 {
            if is_secret_key(k) {
                m.entry(k, &redact_secret(v));
            } else {
                m.entry(k, v);
            }
        }
        m.finish()
    }
}

impl std::fmt::Debug for PluginOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginOptions")
            .field("global", &RedactedMap(&self.global))
            .field("local", &RedactedMap(&self.local))
            .finish()
    }
}

/// 类型别名保留供外部文档引用。
pub type AppConfigCompat = Settings;

fn redact_secret(s: &str) -> &'static str {
    if s.is_empty() { "" } else { "***" }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hotkey: String,
    pub engine: String,
    pub http_port: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
    pub lang: String,
    pub theme: String,
    pub plugins: BTreeMap<String, PluginOptions>,
    pub window: Option<WindowState>,
    pub layout: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore_rules: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignore_regions: Vec<[f32; 4]>,
    pub notify: bool,
    pub hotkey_paused: bool,
    pub formula_mode: bool,
    pub sound: bool,
    pub frameless: bool,
    pub close_to_tray: bool,
    pub hide_on_capture: bool,
    pub launch_at_login: bool,
    pub launch_minimized: bool,
    pub desktop_shortcut: bool,
    pub picker_mode: String,
    /// 翻译配置（旧 config.toml 无 [translate] 段时整段落默认值）
    #[serde(default)]
    pub translate: TranslateSettings,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("hotkey", &self.hotkey)
            .field("engine", &self.engine)
            .field("http_port", &self.http_port)
            .field("token", &redact_secret(&self.token))
            .field("lang", &self.lang)
            .field("theme", &self.theme)
            .field("plugins", &self.plugins)
            .field("window", &self.window)
            .field("layout", &self.layout)
            .field("ignore_rules", &self.ignore_rules)
            .field("ignore_regions", &self.ignore_regions)
            .field("notify", &self.notify)
            .field("hotkey_paused", &self.hotkey_paused)
            .field("formula_mode", &self.formula_mode)
            .field("sound", &self.sound)
            .field("frameless", &self.frameless)
            .field("close_to_tray", &self.close_to_tray)
            .field("hide_on_capture", &self.hide_on_capture)
            .field("launch_at_login", &self.launch_at_login)
            .field("launch_minimized", &self.launch_minimized)
            .field("desktop_shortcut", &self.desktop_shortcut)
            .field("picker_mode", &self.picker_mode)
            .field("translate", &self.translate)
            .finish()
    }
}

/// 翻译设置（与 `rumi-translate` 解耦的纯 serde 结构）。
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TranslateSettings {
    /// 翻译引擎："offline" | "google" | "microsoft" | "deepl" | "deeplx" | "openai"
    pub engine: String,
    /// 离线计算精度："int8"（快，默认）| "float32"（稳）
    pub compute: String,
    /// 译文为中文时做保守标点润色
    pub polish: bool,
    /// OCR 完成后自动跳翻译页并翻译
    pub auto_ocr: bool,
    /// DeepL API key（空 = 下拉不可选）
    pub deepl_api_key: String,
    /// DeepL 专业版（false = 免费端点）
    pub deepl_pro: bool,
    /// 自建 DeepLX 服务地址
    pub deeplx_url: String,
    /// OpenAI 兼容服务 base_url
    pub openai_base_url: String,
    pub openai_api_key: String,
    pub openai_model: String,
    /// 记忆的源/目标语言（两位码）
    pub last_from: String,
    pub last_to: String,
    /// 文档翻译双语布局："inline" | "page" | "only"
    pub doc_layout: String,
    /// 术语表（一行一条 `原文 = 译文`，# 注释）
    pub glossary: String,
    /// Argos 源 base（空串 = 内置默认）
    pub mirror_argos: String,
    /// HF 镜像 host（空串 = 内置默认）
    pub mirror_hf: String,
    /// GitHub 镜像前缀（空串 = 内置默认）
    pub mirror_github: String,
}

impl std::fmt::Debug for TranslateSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TranslateSettings")
            .field("engine", &self.engine)
            .field("compute", &self.compute)
            .field("polish", &self.polish)
            .field("auto_ocr", &self.auto_ocr)
            .field("deepl_api_key", &redact_secret(&self.deepl_api_key))
            .field("deepl_pro", &self.deepl_pro)
            .field("deeplx_url", &self.deeplx_url)
            .field("openai_base_url", &self.openai_base_url)
            .field("openai_api_key", &redact_secret(&self.openai_api_key))
            .field("openai_model", &self.openai_model)
            .field("last_from", &self.last_from)
            .field("last_to", &self.last_to)
            .field("doc_layout", &self.doc_layout)
            .field("glossary", &self.glossary)
            .field("mirror_argos", &self.mirror_argos)
            .field("mirror_hf", &self.mirror_hf)
            .field("mirror_github", &self.mirror_github)
            .finish()
    }
}

impl Default for TranslateSettings {
    fn default() -> Self {
        Self {
            engine: "offline".into(),
            compute: "int8".into(),
            polish: true,
            auto_ocr: false,
            deepl_api_key: String::new(),
            deepl_pro: false,
            deeplx_url: "http://127.0.0.1:1188/translate".into(),
            openai_base_url: String::new(),
            openai_api_key: String::new(),
            openai_model: "gpt-4o-mini".into(),
            last_from: "en".into(),
            last_to: "zh".into(),
            doc_layout: "inline".into(),
            glossary: String::new(),
            mirror_argos: String::new(),
            mirror_hf: String::new(),
            mirror_github: String::new(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.into(),
            engine: ENGINE_NATIVE.into(),
            http_port: DEFAULT_PORT,
            token: String::new(),
            lang: DEFAULT_LANG.into(),
            theme: DEFAULT_THEME.into(),
            plugins: BTreeMap::new(),
            window: None,
            layout: DEFAULT_LAYOUT.into(),
            ignore_rules: Vec::new(),
            ignore_regions: Vec::new(),
            notify: false,
            hotkey_paused: false,
            formula_mode: false,
            sound: false,
            frameless: DEFAULT_FRAMELESS,
            close_to_tray: DEFAULT_CLOSE_TO_TRAY,
            hide_on_capture: DEFAULT_HIDE_ON_CAPTURE,
            launch_at_login: DEFAULT_LAUNCH_AT_LOGIN,
            launch_minimized: DEFAULT_LAUNCH_MINIMIZED,
            desktop_shortcut: DEFAULT_DESKTOP_SHORTCUT,
            picker_mode: DEFAULT_PICKER_MODE.into(),
            translate: TranslateSettings::default(),
        }
    }
}

impl Settings {
    /// engine == "plugin:<名字>" 时返回 Some(名字)。
    pub fn engine_plugin(&self) -> Option<&str> {
        self.engine.strip_prefix("plugin:").filter(|s| !s.is_empty())
    }

    pub fn engine_choice(&self) -> EngineChoice {
        EngineChoice::parse(&self.engine)
    }

    /// 鉴权 token（空串 = 关闭鉴权）。
    pub fn token_opt(&self) -> Option<&str> {
        let t = self.token.trim();
        if t.is_empty() { None } else { Some(t) }
    }
}

/// 选区方式三档枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    Auto,
    Native,
    Builtin,
}

pub fn parse_picker_mode(s: &str) -> PickerMode {
    match s {
        "native" => PickerMode::Native,
        "builtin" => PickerMode::Builtin,
        _ => PickerMode::Auto,
    }
}

// ── TOML 兼容反序列化中间结构（支持 port / [server] / 插件非字符串叶子）────

#[derive(Debug, Default, Deserialize)]
struct CompatServer {
    port: Option<u16>,
    token: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CompatPluginOpts {
    #[serde(default)]
    global: BTreeMap<String, toml::Value>,
    #[serde(default)]
    local: BTreeMap<String, toml::Value>,
}

#[derive(Debug, Default, Deserialize)]
struct CompatSettings {
    hotkey: Option<String>,
    engine: Option<String>,
    http_port: Option<u16>,
    port: Option<u16>,
    token: Option<String>,
    server: Option<CompatServer>,
    lang: Option<String>,
    theme: Option<String>,
    plugins: Option<BTreeMap<String, CompatPluginOpts>>,
    window: Option<WindowState>,
    layout: Option<String>,
    ignore_rules: Option<Vec<String>>,
    ignore_regions: Option<Vec<[f32; 4]>>,
    notify: Option<bool>,
    hotkey_paused: Option<bool>,
    formula_mode: Option<bool>,
    sound: Option<bool>,
    frameless: Option<bool>,
    close_to_tray: Option<bool>,
    hide_on_capture: Option<bool>,
    launch_at_login: Option<bool>,
    launch_minimized: Option<bool>,
    desktop_shortcut: Option<bool>,
    picker_mode: Option<String>,
    translate: Option<TranslateSettings>,
}

fn toml_leaf_to_string(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => s.clone(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => f.to_string(),
        toml::Value::Boolean(b) => b.to_string(),
        other => other.to_string(),
    }
}

impl From<CompatSettings> for Settings {
    fn from(c: CompatSettings) -> Self {
        let mut s = Settings::default();
        if let Some(v) = c.hotkey {
            s.hotkey = v;
        }
        if let Some(v) = c.engine {
            s.engine = v;
        }
        if let Some(v) = c.port {
            s.http_port = v;
        }
        if let Some(v) = c.http_port {
            s.http_port = v;
        }
        if let Some(v) = c.token {
            s.token = v;
        }
        if let Some(srv) = c.server {
            if let Some(p) = srv.port {
                s.http_port = p;
            }
            if let Some(t) = srv.token {
                s.token = t;
            }
        }
        if let Some(v) = c.lang {
            s.lang = v;
        }
        if let Some(v) = c.theme {
            s.theme = v;
        }
        if let Some(map) = c.plugins {
            s.plugins = map
                .into_iter()
                .map(|(name, po)| {
                    (
                        name,
                        PluginOptions {
                            global: po
                                .global
                                .into_iter()
                                .map(|(k, v)| (k, toml_leaf_to_string(&v)))
                                .collect(),
                            local: po
                                .local
                                .into_iter()
                                .map(|(k, v)| (k, toml_leaf_to_string(&v)))
                                .collect(),
                        },
                    )
                })
                .collect();
        }
        if let Some(v) = c.window {
            s.window = Some(v);
        }
        if let Some(v) = c.layout {
            s.layout = v;
        }
        if let Some(v) = c.ignore_rules {
            s.ignore_rules = v;
        }
        if let Some(v) = c.ignore_regions {
            s.ignore_regions = v;
        }
        if let Some(v) = c.notify {
            s.notify = v;
        }
        if let Some(v) = c.hotkey_paused {
            s.hotkey_paused = v;
        }
        if let Some(v) = c.formula_mode {
            s.formula_mode = v;
        }
        if let Some(v) = c.sound {
            s.sound = v;
        }
        if let Some(v) = c.frameless {
            s.frameless = v;
        }
        if let Some(v) = c.close_to_tray {
            s.close_to_tray = v;
        }
        if let Some(v) = c.hide_on_capture {
            s.hide_on_capture = v;
        }
        if let Some(v) = c.launch_at_login {
            s.launch_at_login = v;
        }
        if let Some(v) = c.launch_minimized {
            s.launch_minimized = v;
        }
        if let Some(v) = c.desktop_shortcut {
            s.desktop_shortcut = v;
        }
        if let Some(v) = c.picker_mode {
            s.picker_mode = v;
        }
        if let Some(v) = c.translate {
            s.translate = v;
        }
        s
    }
}

/// 配置文件路径。`RUMI_CONFIG_DIR` 优先（测试/打包），否则系统配置目录。
pub fn config_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("RUMI_CONFIG_DIR") {
        return PathBuf::from(dir).join("config.toml");
    }
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("rumi")
        .join("config.toml")
}

/// 从磁盘读配置；文件缺失 → 默认值；解析失败 → 默认值 + 警告。
pub fn load() -> (Settings, Option<String>) {
    load_from(&config_path())
}

/// [`load`] 的路径显式版。
pub fn load_from(path: &Path) -> (Settings, Option<String>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return (Settings::default(), None);
    };
    match toml::from_str::<CompatSettings>(&text) {
        Ok(c) => (Settings::from(c), None),
        Err(e) => (
            Settings::default(),
            Some(format!("配置解析失败（已回退默认值）：{e}")),
        ),
    }
}

/// 写盘（先建父目录）。原子性：写临时文件后 rename。
pub fn save(s: &Settings) -> Result<(), String> {
    save_to(&config_path(), s)
}

/// [`save`] 的路径显式版。
pub fn save_to(path: &Path, s: &Settings) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("建目录 {}：{e}", parent.display()))?;
    }
    let body = toml::to_string_pretty(s).map_err(|e| format!("配置序列化：{e}"))?;
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, body).map_err(|e| format!("写 {}：{e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename 配置文件：{e}"))
}

static SETTINGS: OnceLock<RwLock<Settings>> = OnceLock::new();
static LOAD_WARNING: OnceLock<Option<String>> = OnceLock::new();

fn cell() -> &'static RwLock<Settings> {
    SETTINGS.get_or_init(|| RwLock::new(Settings::default()))
}

pub fn init() -> Option<String> {
    let (s, warn) = load();
    *cell().write().unwrap_or_else(|p| p.into_inner()) = s;
    LOAD_WARNING.get_or_init(|| warn).clone()
}

pub fn load_warning() -> Option<String> {
    LOAD_WARNING.get().cloned().flatten()
}

pub fn get() -> Settings {
    cell().read().unwrap_or_else(|p| p.into_inner()).clone()
}

pub fn update(f: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<(), String> {
    let mut guard = cell().write().unwrap_or_else(|p| p.into_inner());
    f(&mut guard)?;
    save(&guard)
}

pub fn parse_ignore_textarea(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn bad_ignore_rules(rules: &[String]) -> Vec<String> {
    rules
        .iter()
        .filter(|r| regex::Regex::new(r.as_str()).is_err())
        .cloned()
        .collect()
}

pub fn push_ignore_region(
    regions: Vec<[f32; 4]>,
    region: [f32; 4],
) -> Result<Vec<[f32; 4]>, String> {
    if regions.len() >= MAX_IGNORE_REGIONS {
        return Err(format!("忽略区域最多 {} 个，请先删除再添加", MAX_IGNORE_REGIONS));
    }
    let mut out = regions;
    out.push(region);
    Ok(out)
}

pub fn coerce(stored: &str, schema_leaf: &serde_json::Value) -> serde_json::Value {
    let default = schema_leaf.get("default");
    if stored.is_empty() {
        if let Some(d) = default {
            return d.clone();
        }
        if let Some(first) = schema_leaf
            .get("optionsList")
            .and_then(|v| v.as_array())
            .and_then(|pairs| pairs.first())
            .and_then(|pair| pair.as_array())
            .and_then(|items| items.first())
            .cloned()
        {
            return first;
        }
        return serde_json::json!("");
    }
    if stored.trim().parse::<f64>().is_ok()
        && let Some(d) = default.filter(|d| d.is_number())
    {
        if (d.is_i64() || d.is_u64())
            && let Ok(i) = stored.trim().parse::<i64>()
        {
            return serde_json::json!(i);
        }
        if let Ok(f) = stored.trim().parse::<f64>() {
            return serde_json::json!(f);
        }
    }
    if (stored == "true" || stored == "false")
        && matches!(default, Some(d) if d.is_boolean())
    {
        return serde_json::json!(stored == "true");
    }
    serde_json::json!(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(tag: &str) -> PathBuf {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("{tag}-{}-{n}", std::process::id()))
    }

    #[test]
    fn engine_choice_parsing() {
        assert_eq!(EngineChoice::parse("native"), EngineChoice::Native);
        assert_eq!(EngineChoice::parse(""), EngineChoice::Native);
        assert_eq!(
            EngineChoice::parse("plugin:demo_AbaOCR"),
            EngineChoice::Plugin("demo_AbaOCR".into())
        );
        assert_eq!(
            EngineChoice::parse(" plugin:x "),
            EngineChoice::Plugin("x".into())
        );
        assert_eq!(EngineChoice::parse("plugin:"), EngineChoice::Native);
        assert_eq!(EngineChoice::parse("bogus"), EngineChoice::Native);
        assert_eq!(EngineChoice::Native.label(), "native");
        assert_eq!(EngineChoice::Plugin("p".into()).label(), "plugin:p");
    }

    #[test]
    fn default_roundtrip() {
        let dir = test_dir("rumi-core-cfg-rt");
        let path = dir.join("config.toml");

        let (s, warn) = load_from(&path);
        assert!(warn.is_none());
        assert_eq!(s, Settings::default());
        assert_eq!(s.hotkey, DEFAULT_HOTKEY);
        assert_eq!(s.http_port, DEFAULT_PORT);

        let mut s2 = s.clone();
        s2.engine = "plugin:demo_AbaOCR".into();
        let mut po = PluginOptions::default();
        po.global.insert("api_key".into(), "sk-1".into());
        po.local.insert("language".into(), "en_US".into());
        s2.plugins.insert("demo_AbaOCR".into(), po);
        save_to(&path, &s2).unwrap();

        let (s3, w3) = load_from(&path);
        assert!(w3.is_none());
        assert_eq!(s3.engine, "plugin:demo_AbaOCR");
        assert_eq!(s3.engine_plugin(), Some("demo_AbaOCR"));
        assert_eq!(s3.plugins["demo_AbaOCR"].global["api_key"], "sk-1");
        assert_eq!(s3.plugins["demo_AbaOCR"].local["language"], "en_US");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn server_compat_port_token_and_non_string_plugin_opts() {
        let dir = test_dir("rumi-core-cfg-compat");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(
            &path,
            r#"
engine = "plugin:demo_AbaOCR"
port = 1225
token = "top"

[server]
port = 12345
token = "nested"

[plugins.demo_AbaOCR.global]
retries = 3
enabled = true
ratio = 0.75
key = "abc"
"#,
        )
        .unwrap();
        let (s, warn) = load_from(&path);
        assert!(warn.is_none());
        assert_eq!(s.http_port, 12345);
        assert_eq!(s.token_opt(), Some("nested"));
        let g = &s.plugins["demo_AbaOCR"].global;
        assert_eq!(g["retries"], "3");
        assert_eq!(g["enabled"], "true");
        assert_eq!(g["ratio"], "0.75");
        assert_eq!(g["key"], "abc");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn broken_file_falls_back() {
        let dir = test_dir("rumi-core-cfg-bad");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "hotkey = 12345\nhttp_port = \"x\"").unwrap();
        let (_s, warn) = load_from(&path);
        assert!(warn.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn coerce_by_schema_leaf() {
        let leaf = serde_json::json!({"title": "阈值", "default": 0.6});
        assert_eq!(coerce("0.8", &leaf), serde_json::json!(0.8));
        let leaf = serde_json::json!({"title": "密钥", "default": ""});
        assert_eq!(coerce("12345", &leaf), serde_json::json!("12345"));
        let leaf = serde_json::json!({"default": true});
        assert_eq!(coerce("false", &leaf), serde_json::json!(false));
    }

    #[test]
    fn ignore_rules_and_regions() {
        let rules = parse_ignore_textarea("([unclosed\nSECRET\\d+");
        assert_eq!(bad_ignore_rules(&rules), vec!["([unclosed"]);
        let mut v: Vec<[f32; 4]> = Vec::new();
        for i in 0..MAX_IGNORE_REGIONS {
            v = push_ignore_region(v, [i as f32 / 100.0, 0.0, 0.5, 0.5]).unwrap();
        }
        assert!(push_ignore_region(v, [0.9, 0.9, 1.0, 1.0]).is_err());
    }

    #[test]
    fn debug_redacts_secrets_and_keeps_empty() {
        let mut s = Settings::default();
        let empty_dbg = format!("{s:?}");
        assert!(empty_dbg.contains("token: \"\""), "{empty_dbg}");
        assert!(empty_dbg.contains("deepl_api_key: \"\""), "{empty_dbg}");
        assert!(empty_dbg.contains("openai_api_key: \"\""), "{empty_dbg}");

        s.token = "tok-super-secret".into();
        s.translate.deepl_api_key = "deepl-secret".into();
        s.translate.openai_api_key = "sk-openai-secret".into();
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("tok-super-secret"), "{dbg}");
        assert!(!dbg.contains("deepl-secret"), "{dbg}");
        assert!(!dbg.contains("sk-openai-secret"), "{dbg}");
        assert!(dbg.contains("token: \"***\""), "{dbg}");
        assert!(dbg.contains("deepl_api_key: \"***\""), "{dbg}");
        assert!(dbg.contains("openai_api_key: \"***\""), "{dbg}");
    }

    #[test]
    fn plugin_options_debug_redacts_secret_keys() {
        let mut po = PluginOptions::default();
        po.global.insert("api_key".into(), "sk-1".into());
        po.global.insert("auth_token".into(), "tok-xyz".into());
        po.global.insert("empty_secret".into(), String::new());
        po.local.insert("password".into(), "pw-123".into());
        po.local.insert("lang".into(), "ch".into());

        let mut s = Settings::default();
        s.plugins.insert("demo".into(), po);

        let dbg = format!("{s:?}");
        assert!(!dbg.contains("sk-1"), "{dbg}");
        assert!(!dbg.contains("tok-xyz"), "{dbg}");
        assert!(!dbg.contains("pw-123"), "{dbg}");
        assert!(dbg.contains("\"api_key\": \"***\""), "{dbg}");
        assert!(dbg.contains("\"auth_token\": \"***\""), "{dbg}");
        assert!(dbg.contains("\"empty_secret\": \"\""), "{dbg}");
        assert!(dbg.contains("\"password\": \"***\""), "{dbg}");
        assert!(dbg.contains("\"lang\": \"ch\""), "{dbg}");
    }

    #[test]
    fn startup_flags_default_false_and_compat_with_legacy_toml() {
        let d = Settings::default();
        assert!(!d.launch_at_login);
        assert!(!d.launch_minimized);
        assert!(!d.desktop_shortcut);

        let dir = test_dir("rumi-core-cfg-startup");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "hotkey = \"alt+q\"\nhttp_port = 1224\n").unwrap();
        let (legacy, warn) = load_from(&path);
        assert!(warn.is_none());
        assert!(!legacy.launch_at_login);
        assert!(!legacy.launch_minimized);
        assert!(!legacy.desktop_shortcut);

        let mut updated = legacy;
        updated.launch_at_login = true;
        updated.launch_minimized = true;
        updated.desktop_shortcut = true;
        save_to(&path, &updated).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let (rt, warn2) = load_from(&path);
        assert!(warn2.is_none());
        assert!(rt.launch_at_login && rt.launch_minimized && rt.desktop_shortcut);
        std::fs::remove_dir_all(&dir).ok();
    }
}
