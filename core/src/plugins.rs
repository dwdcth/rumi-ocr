//! plugins —— 可实例化的 Umi 插件进程运行时与 schema 解析/回调（桌面端与服务端共用）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use plugins_worker::{BlockingPluginProcess, Error as PwError, OcrLine as PwOcrLine, PluginEntry, plugin_result_to_lines, scan_plugins};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::settings::{self, Settings};

/// 默认插件目录：`RUMI_PLUGINS_DIR` 优先，回退工作区 `<repo>/plugins`。
pub fn default_plugins_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RUMI_PLUGINS_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plugins")
}

/// 托管 venv 目录（存在时优先用其解释器，否则回退系统 `python3`）。
pub fn default_python() -> PathBuf {
    let venv_dir = if let Some(d) = std::env::var_os("RUMI_VENV_DIR") {
        PathBuf::from(d)
    } else {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from(".local/share"))
            .join("rumi")
            .join("venv")
    };
    let venv = plugins_worker::venv::python_path(&venv_dir);
    if venv.is_file() {
        return venv;
    }
    PathBuf::from("python3")
}

/// 校验插件目录名，防止路径穿越（拒绝空串、`.`、`..`、`/`、`\`、`\0`）。
pub fn validate_plugin_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(format!("非法插件名：{name:?}"));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldView {
    pub key: String,
    pub title: String,
    pub tool_tip: String,
    pub kind: FieldKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldKind {
    Text {
        default: String,
    },
    Select {
        options: Vec<(String, String)>,
        default: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfoView {
    pub name: String,
    pub group: String,
    pub global_options: Value,
    pub local_options: Value,
}

/// 解析 Umi schema 对象（跳过 `title`/`type` 元信息）。
pub fn parse_schema(schema: &Value) -> Vec<FieldView> {
    let Some(map) = schema.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, leaf) in map {
        if key == "title" || key == "type" {
            continue;
        }
        let Some(leaf) = leaf.as_object() else {
            continue;
        };
        let title = leaf
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_string();
        let tool_tip = leaf
            .get("toolTip")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let kind = if let Some(list) = leaf.get("optionsList").and_then(Value::as_array) {
            let options = list
                .iter()
                .filter_map(|pair| {
                    let p = pair.as_array()?;
                    Some((
                        p.first()?.as_str()?.to_string(),
                        p.get(1).and_then(Value::as_str).unwrap_or("").to_string(),
                    ))
                })
                .collect::<Vec<_>>();
            if options.is_empty() {
                continue;
            }
            let default = leaf
                .get("default")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| options[0].0.clone());
            FieldKind::Select { options, default }
        } else {
            let default = match leaf.get("default") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                Some(Value::Bool(b)) => b.to_string(),
                _ => String::new(),
            };
            FieldKind::Text { default }
        };
        out.push(FieldView {
            key: key.clone(),
            title,
            tool_tip,
            kind,
        });
    }
    out
}

/// 合并表单展示值（用户已保存值优先于 schema 默认值）。
pub fn merge_form(
    fields: &[FieldView],
    saved: &BTreeMap<String, String>,
) -> Vec<(FieldView, String)> {
    fields
        .iter()
        .map(|f| {
            let default = match &f.kind {
                FieldKind::Text { default } => default.clone(),
                FieldKind::Select { default, .. } => default.clone(),
            };
            let val = saved.get(&f.key).cloned().unwrap_or(default);
            (f.clone(), val)
        })
        .collect()
}

/// 把字符串表单按 schema 叶子类型回调为发送给 worker init/start 的 JSON 对象。
pub fn merge_coerce(values: &BTreeMap<String, String>, schema: &Value) -> Value {
    let mut out = Map::new();
    if let Some(map) = schema.as_object() {
        for (key, leaf) in map {
            if key == "title" || key == "type" {
                continue;
            }
            let stored = values.get(key).map(String::as_str).unwrap_or("");
            out.insert(key.clone(), settings::coerce(stored, leaf));
        }
    }
    Value::Object(out)
}

/// 供 `rumi-ui` / `rumi-server` 共用的插件子进程管理器。
struct WorkerBox {
    name: String,
    proc: BlockingPluginProcess,
}

pub struct PluginRuntime {
    plugins_dir: PathBuf,
    python: PathBuf,
    worker: Mutex<Option<WorkerBox>>,
    worker_pid: std::sync::atomic::AtomicU32,
    schema_cache: Mutex<Option<PluginInfoView>>,
}

impl PluginRuntime {
    pub fn new(plugins_dir: PathBuf, python: PathBuf) -> Self {
        Self {
            plugins_dir,
            python,
            worker: Mutex::new(None),
            worker_pid: std::sync::atomic::AtomicU32::new(0),
            schema_cache: Mutex::new(None),
        }
    }

    pub fn plugins_dir(&self) -> &Path {
        &self.plugins_dir
    }

    pub fn python(&self) -> &Path {
        &self.python
    }

    fn worker_lock(&self) -> MutexGuard<'_, Option<WorkerBox>> {
        self.worker.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn schema_lock(&self) -> MutexGuard<'_, Option<PluginInfoView>> {
        self.schema_cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn plugin_dir_of(&self, name: &str) -> Result<PathBuf, String> {
        validate_plugin_name(name)?;
        Ok(self.plugins_dir.join(name))
    }

    pub fn find_plugin_dir(&self, name: &str) -> Option<PathBuf> {
        validate_plugin_name(name).ok()?;
        scan_plugins(&self.plugins_dir)
            .into_iter()
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name))
    }

    pub fn list_plugins(&self) -> Vec<String> {
        let mut list: Vec<String> = scan_plugins(&self.plugins_dir)
            .into_iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        list.sort();
        list
    }

    pub fn active_worker_pid(&self) -> Option<u32> {
        let pid = self.worker_pid.load(std::sync::atomic::Ordering::Relaxed);
        (pid != 0).then_some(pid)
    }

    pub fn drop_worker(&self) {
        let mut guard = self.worker_lock();
        *guard = None;
        self.worker_pid
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn cache_schema(&self, info: PluginInfoView) {
        *self.schema_lock() = Some(info);
    }

    pub fn cached_schema(&self) -> Option<PluginInfoView> {
        self.schema_lock().as_ref().cloned()
    }

    pub fn fetch_info(&self, dir: &Path, lang: &str) -> Result<PluginInfoView, String> {
        let mut proc = BlockingPluginProcess::spawn(&self.python, dir, lang)
            .map_err(|e| format!("启动 worker：{e}"))?;
        let info = proc.info().map_err(|e| format!("读取插件 info：{e}"))?;
        let entry = PluginEntry::from_info(&info);
        drop(proc);
        if entry.name.is_empty() {
            return Err("插件 info 未返回 name（__init__.py 的 PluginInfo 缺 name？）".into());
        }
        Ok(PluginInfoView {
            name: entry.name,
            group: entry.group,
            global_options: entry.global_options,
            local_options: entry.local_options,
        })
    }

    fn ensure_spawned(&self, name: &str, dir: &Path, lang: &str) -> Result<(), String> {
        let mut guard = self.worker_lock();
        if let Some(w) = guard.as_ref()
            && w.name == name
        {
            return Ok(());
        }
        let proc = BlockingPluginProcess::spawn(&self.python, dir, lang)
            .map_err(|e| format!("启动 worker：{e}"))?;
        let pid = proc.id().unwrap_or(0);
        *guard = Some(WorkerBox {
            name: name.to_string(),
            proc,
        });
        self.worker_pid
            .store(pid, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    fn init_and_start(
        &self,
        name: &str,
        settings: &Settings,
        global_schema: &Value,
        local_schema: &Value,
    ) -> Result<(), String> {
        let saved = settings.plugins.get(name).cloned().unwrap_or_default();
        let global = merge_coerce(&saved.global, global_schema);
        let local = merge_coerce(&saved.local, local_schema);

        let mut guard = self.worker_lock();
        let w = guard
            .as_mut()
            .filter(|w| w.name == name)
            .ok_or("worker 未就绪（应先 ensure_spawned）")?;
        w.proc.init(global).map_err(|e| format!("init(Api)：{e}"))?;
        let start = w.proc.start(local).map_err(|e| format!("start 引擎：{e}"))?;
        let ok = start.get("ok").and_then(Value::as_bool).unwrap_or(false);
        if !ok {
            let err = start
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("插件未回报错误信息");
            return Err(format!("引擎启动失败：{err}"));
        }
        Ok(())
    }

    pub fn ensure_engine_running(
        &self,
        name: &str,
        settings: &Settings,
        global_schema: &Value,
        local_schema: &Value,
    ) -> Result<(), String> {
        let dir = self.find_plugin_dir(name).ok_or_else(|| {
            format!(
                "找不到插件：{name}（扫描目录 {}）",
                self.plugins_dir.display()
            )
        })?;
        self.ensure_spawned(name, &dir, &settings.lang)?;
        self.init_and_start(name, settings, global_schema, local_schema)
    }

    fn ensure_schema(&self, name: &str, lang: &str) -> Result<PluginInfoView, String> {
        if let Some(c) = self.cached_schema()
            && c.name == name
        {
            return Ok(c);
        }
        let dir = self.find_plugin_dir(name).ok_or_else(|| {
            format!(
                "找不到插件：{name}（扫描目录 {}）",
                self.plugins_dir.display()
            )
        })?;
        let info = self.fetch_info(&dir, lang)?;
        self.cache_schema(info.clone());
        Ok(info)
    }

    /// 通过插件 worker 识别 PNG/图像字节（死亡自动重启一次）。
    pub fn run_bytes_recognize(
        &self,
        name: &str,
        settings: &Settings,
        png: &[u8],
    ) -> Result<Vec<PwOcrLine>, String> {
        self.run_with_retry(name, settings, |proc| proc.run_bytes(png))
    }

    /// 通过插件 worker 识别文件路径（死亡自动重启一次）。
    pub fn run_path_recognize(
        &self,
        name: &str,
        settings: &Settings,
        path: &str,
    ) -> Result<Vec<PwOcrLine>, String> {
        self.run_with_retry(name, settings, |proc| proc.run_path(path))
    }

    /// 通过插件 worker 识别 Base64 字符串（死亡自动重启一次）。
    pub fn run_base64_recognize(
        &self,
        name: &str,
        settings: &Settings,
        b64: &str,
    ) -> Result<Vec<PwOcrLine>, String> {
        self.run_with_retry(name, settings, |proc| proc.run_base64(b64))
    }

    fn run_with_retry(
        &self,
        name: &str,
        settings: &Settings,
        call: impl Fn(&mut BlockingPluginProcess) -> Result<Value, PwError>,
    ) -> Result<Vec<PwOcrLine>, String> {
        let cached = self.ensure_schema(name, &settings.lang)?;
        let mut attempt = 0;
        loop {
            let need_init = self
                .worker_lock()
                .as_ref()
                .is_none_or(|w| w.name != name);
            if need_init {
                self.ensure_engine_running(
                    name,
                    settings,
                    &cached.global_options,
                    &cached.local_options,
                )?;
            }
            let result = {
                let mut guard = self.worker_lock();
                match guard.as_mut().filter(|w| w.name == name) {
                    Some(w) => Some(call(&mut w.proc)),
                    None => return Err("worker 意外丢失".into()),
                }
            };
            match result {
                Some(Ok(v)) => {
                    return plugin_result_to_lines(&v).map_err(|e| format!("插件识别：{e}"));
                }
                Some(Err(PwError::WorkerDied)) if attempt == 0 => {
                    attempt += 1;
                    self.drop_worker();
                }
                Some(Err(e)) => {
                    if matches!(e, PwError::WorkerDied) {
                        self.drop_worker();
                    }
                    return Err(e.to_string());
                }
                None => return Err("插件识别失败：未知错误".into()),
            }
        }
    }

    pub fn respawn_for_lang(&self, new_lang: &str, settings: &Settings) -> Result<(), String> {
        let cached = self.cached_schema();
        let name = {
            let guard = self.worker_lock();
            let Some(w) = guard.as_ref() else {
                return Ok(());
            };
            w.name.clone()
        };
        let dir = self.plugin_dir_of(&name)?;
        {
            let mut guard = self.worker_lock();
            if guard.as_ref().map(|w| w.name.as_str()) != Some(name.as_str()) {
                return Ok(());
            }
            let proc = BlockingPluginProcess::spawn(&self.python, &dir, new_lang)
                .map_err(|e| format!("按新语言重启 worker：{e}"))?;
            let pid = proc.id().unwrap_or(0);
            *guard = Some(WorkerBox {
                name: name.clone(),
                proc,
            });
            self.worker_pid
                .store(pid, std::sync::atomic::Ordering::Relaxed);
        }
        if let Some(c) = cached
            && c.name == name
        {
            self.init_and_start(&name, settings, &c.global_options, &c.local_options)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_plugin_name_blocks_traversal() {
        assert!(validate_plugin_name("demo_AbaOCR").is_ok());
        assert!(validate_plugin_name("wechat_ocr").is_ok());
        for bad in ["", ".", "..", "../evil", "a/b", "a\\b", "x\0y"] {
            assert!(validate_plugin_name(bad).is_err(), "{bad:?} 应被拒绝");
        }
    }

    #[test]
    fn parse_and_merge_schema() {
        let schema = json!({
            "title": "Demo",
            "type": "group",
            "api_key": {"title": "Key", "default": "", "toolTip": "tip"},
            "threshold": {"title": "Threshold", "default": 0.6},
            "language": {"title": "Lang", "optionsList": [["zh_CN", "中文"], ["en_US", "EN"]]},
        });
        let fields = parse_schema(&schema);
        assert_eq!(fields.len(), 3);
        let mut saved = BTreeMap::new();
        saved.insert("threshold".into(), "0.8".into());
        let merged = merge_form(&fields, &saved);
        assert_eq!(
            merged.iter().find(|(f, _)| f.key == "threshold").unwrap().1,
            "0.8"
        );
        let coerced = merge_coerce(&saved, &schema);
        assert_eq!(coerced["threshold"], json!(0.8));
        assert_eq!(coerced["language"], json!("zh_CN"));
        assert_eq!(coerced["api_key"], json!(""));
    }

    #[test]
    fn active_worker_pid_starts_none_without_locking_worker_mutex() {
        let rt = PluginRuntime::new(PathBuf::from("/tmp"), PathBuf::from("python3"));
        let _guard = rt.worker_lock();
        // worker Mutex 被占用期间，active_worker_pid 仍应无阻塞返回 None。
        assert_eq!(rt.active_worker_pid(), None);
    }
}
