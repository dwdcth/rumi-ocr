//! plugins_ui —— 引擎切换页（worker 单例管理 + Umi schema 解析 + CPUI 动态表单）。
//!
//! 迁移到 CPUI 0.4.3 后，移除 `dioxus::prelude::*`，保留全部 worker 管理与 schema 纯函数及 4 个单测。

use std::collections::BTreeMap;
use std::path::PathBuf;

use cpui::{IconName, Ui};
use rumi_core::RumiBackend;

use crate::bus::{AppMsg, UiBus};
use crate::i18n::{self, k};
use crate::settings;

pub use rumi_core::plugins::{FieldKind, FieldView, PluginInfoView, parse_schema};
#[cfg(test)]
pub use rumi_core::plugins::{merge_coerce, merge_form};

fn rt() -> &'static rumi_core::plugins::PluginRuntime {
    RumiBackend::global().plugins()
}

/// 插件目录：`RUMI_PLUGINS_DIR` 优先，回退工作区布局（开发期）。
#[allow(dead_code)]
pub fn plugins_dir() -> PathBuf {
    rt().plugins_dir().to_path_buf()
}

/// venv 存在则用 venv 解释器，否则系统 python3。
#[allow(dead_code)]
pub fn python_for_plugins() -> PathBuf {
    rt().python().to_path_buf()
}

pub fn active_worker_pid() -> Option<u32> {
    rt().active_worker_pid()
}

pub fn drop_worker() {
    rt().drop_worker();
}

pub fn ensure_engine_running(
    name: &str,
    global_schema: &serde_json::Value,
    local_schema: &serde_json::Value,
) -> Result<(), String> {
    let st = settings::get();
    rt().ensure_engine_running(name, &st, global_schema, local_schema)
}

#[allow(dead_code)]
pub fn run_bytes_recognize(
    name: &str,
    png: &[u8],
) -> Result<Vec<plugins_worker::OcrLine>, String> {
    let st = settings::get();
    rt().run_bytes_recognize(name, &st, png)
}

pub fn plugin_dir_of(name: &str) -> PathBuf {
    rt().plugin_dir_of(name)
        .unwrap_or_else(|_| rt().plugins_dir().join(name))
}

pub fn respawn_for_lang(new_lang: &str) -> Result<(), String> {
    let st = settings::get();
    rt().respawn_for_lang(new_lang, &st)
}

pub fn cache_schema(info: PluginInfoView) {
    rt().cache_schema(info);
}

pub fn cached_schema() -> Option<PluginInfoView> {
    rt().cached_schema()
}

pub fn fetch_info_blocking(dir: &std::path::Path) -> Result<PluginInfoView, String> {
    let lang = settings::get().lang;
    rt().fetch_info(dir, &lang)
}

// ── CPUI 状态与界面 ──────────────────────────────────────────────────────────

pub struct PluginsState {
    pub names: Vec<String>,
    pub selected: usize,
    pub loaded: String,
    pub loading: Option<String>,
    pub fields_g: Vec<FieldView>,
    pub fields_l: Vec<FieldView>,
    pub form_g: BTreeMap<String, String>,
    pub form_l: BTreeMap<String, String>,
}

impl PluginsState {
    pub fn new() -> Self {
        Self {
            names: scan_plugin_names(),
            selected: 0,
            loaded: String::new(),
            loading: None,
            fields_g: Vec::new(),
            fields_l: Vec::new(),
            form_g: BTreeMap::new(),
            form_l: BTreeMap::new(),
        }
    }

    pub fn refresh_list(&mut self) {
        self.names = scan_plugin_names();
        if self.selected >= self.names.len() {
            self.selected = 0;
        }
    }

    /// 若选中了尚未加载且非加载中的插件，异步读取其 info / schema。
    pub fn request_load_if_needed(&mut self, bus: &UiBus, page_status: &mut String) {
        let Some(want) = self.names.get(self.selected).cloned() else {
            return;
        };
        if self.loaded == want || self.loading.as_deref() == Some(want.as_str()) {
            return;
        }
        self.loading = Some(want.clone());
        *page_status = i18n::fill(i18n::tt(k::PLUGINS_LOADING), &want);
        let dir = plugin_dir_of(&want);
        bus.spawn(move |bus| {
            let result = fetch_info_blocking(&dir);
            bus.send(AppMsg::PluginInfoLoaded { name: want, result });
        });
    }

    pub fn on_info_loaded(
        &mut self,
        name: String,
        result: Result<PluginInfoView, String>,
        page_status: &mut String,
    ) {
        if self.loading.as_deref() == Some(name.as_str()) {
            self.loading = None;
        }
        match result {
            Ok(info) => {
                *page_status = i18n::filln(i18n::tt(k::PLUGINS_LOADED), &[&info.name, &info.group]);
                cache_schema(info.clone());
                let saved = settings::get()
                    .plugins
                    .get(&info.name)
                    .cloned()
                    .unwrap_or_default();
                self.fields_g = parse_schema(&info.global_options);
                self.fields_l = parse_schema(&info.local_options);
                self.form_g = saved.global;
                self.form_l = saved.local;
                self.loaded = info.name;
            }
            Err(e) => {
                self.loaded.clear();
                *page_status = format!("❌ {e}");
            }
        }
    }
}

fn scan_plugin_names() -> Vec<String> {
    rt().list_plugins()
}

fn draw_field_list(
    ui: &mut Ui<'_>,
    scope: &str,
    lang: &str,
    fields: &[FieldView],
    values: &mut BTreeMap<String, String>,
    submit_save: &mut bool,
) {
    if fields.is_empty() {
        let key = if scope == "global" {
            k::PLUGINS_GLOBAL_EMPTY
        } else {
            k::PLUGINS_LOCAL_EMPTY
        };
        ui.text(i18n::ts(lang, key)).text_sm().muted();
        return;
    }
    for field in fields {
        ui.key((scope, field.key.as_str()), |ui| {
            let default = match &field.kind {
                FieldKind::Text { default } => default.clone(),
                FieldKind::Select { default, .. } => default.clone(),
            };
            let mut val = values.get(&field.key).cloned().unwrap_or(default);
            ui.row().w_fill().gap(12).items_center().children(|ui| {
                let lbl = ui.text(&field.title).text_sm().w(180);
                if !field.tool_tip.is_empty() {
                    let _ = lbl.tooltip(&field.tool_tip);
                } else {
                    drop(lbl);
                }
                let changed = match &field.kind {
                    FieldKind::Select { options, .. } => {
                        ui.select(&mut val, options).w(240).changed()
                    }
                    FieldKind::Text { .. } => {
                        let resp = ui
                            .text_input(&mut val)
                            .placeholder(&field.key)
                            .w(240)
                            .response();
                        if resp.submitted() {
                            *submit_save = true;
                        }
                        resp.changed()
                    }
                };
                if changed {
                    values.insert(field.key.clone(), val);
                }
            });
        });
    }
}

pub fn draw_plugins_page(
    ui: &mut Ui<'_>,
    state: &mut PluginsState,
    page_status: &mut String,
    engine_text: &mut String,
    bus: &UiBus,
    lang: &str,
) {
    let t = |key: &'static str| i18n::ts(lang, key);
    let pid = active_worker_pid();
    let mut picked_idx: Option<usize> = None;

    ui.column().w_fill().gap(12).children(|ui| {
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.title(t(k::PLUGINS_TITLE));
            ui.badge(i18n::fill(t(k::PLUGINS_CURRENT_ENGINE), engine_text.as_str()));
            if let Some(p) = pid {
                ui.text(i18n::fill(t(k::PLUGINS_WORKER_PID), p))
                    .text_sm()
                    .muted();
            }
            ui.spacer();
            if ui
                .button(t(k::PLUGINS_REFRESH))
                .icon(IconName::Refresh)
                .small()
                .outline()
                .clicked()
            {
                state.refresh_list();
                *page_status = t(k::PLUGINS_REFRESHED).into();
                state.request_load_if_needed(bus, page_status);
            }
        });

        crate::draw_page_status_line(ui, page_status);

        if state.names.is_empty() {
            ui.card().w_fill().p(32).gap(6).children(|ui| {
                ui.empty(t(k::PLUGINS_EMPTY_TITLE))
                    .icon(IconName::Package)
                    .description(t(k::PLUGINS_EMPTY_DESC));
            });
        } else {
            ui.flow().w_fill().gap(8).children(|ui| {
                for (idx, name) in state.names.iter().enumerate() {
                    ui.key(name.as_str(), |ui| {
                        let active = idx == state.selected;
                        let btn = ui.button(name).small();
                        let clicked = if active {
                            btn.primary().clicked()
                        } else {
                            btn.outline().clicked()
                        };
                        if clicked {
                            picked_idx = Some(idx);
                        }
                    });
                }
            });
        }

        if !state.loaded.is_empty() {
            let mut save_plugin_cfg = false;
            ui.card().w_fill().p(14).gap(10).children(|ui| {
                ui.heading(i18n::fill(t(k::PLUGINS_GLOBAL_HEAD), &state.loaded));
                draw_field_list(
                    ui,
                    "global",
                    lang,
                    &state.fields_g,
                    &mut state.form_g,
                    &mut save_plugin_cfg,
                );

                ui.separator();
                ui.heading(i18n::fill(t(k::PLUGINS_LOCAL_HEAD), &state.loaded));
                draw_field_list(
                    ui,
                    "local",
                    lang,
                    &state.fields_l,
                    &mut state.form_l,
                    &mut save_plugin_cfg,
                );

                ui.separator();
                ui.row().w_fill().gap(8).children(|ui| {
                    if ui
                        .button(t(k::PLUGINS_SAVE_CFG))
                        .icon(IconName::Save)
                        .outline()
                        .tooltip(crate::shortcut_label("S"))
                        .clicked()
                    {
                        save_plugin_cfg = true;
                    }

                    if ui.button(t(k::PLUGINS_SWITCH_TO)).primary().clicked() {
                        let name = state.loaded.clone();
                        let g = state.form_g.clone();
                        let l = state.form_l.clone();
                        let cached = cached_schema();
                        *page_status = i18n::fill(t(k::PLUGINS_SWITCHING), &name);
                        bus.spawn(move |bus| {
                            let result = (|| {
                                settings::update(|st| {
                                    let po = st.plugins.entry(name.clone()).or_default();
                                    po.global = g.clone();
                                    po.local = l.clone();
                                    Ok::<(), String>(())
                                })?;
                                let (gs, ls) = match &cached {
                                    Some(c) if c.name == name => {
                                        (c.global_options.clone(), c.local_options.clone())
                                    }
                                    _ => (serde_json::Value::Null, serde_json::Value::Null),
                                };
                                ensure_engine_running(&name, &gs, &ls)?;
                                settings::update(|st| {
                                    st.engine = format!("plugin:{name}");
                                    Ok::<(), String>(())
                                })?;
                                Ok(())
                            })();
                            bus.send(AppMsg::PluginSwitched { name, result });
                        });
                    }

                    if ui
                        .button(t(k::PLUGINS_SWITCH_NATIVE))
                        .outline()
                        .disabled(engine_text.as_str() == settings::ENGINE_NATIVE)
                        .clicked()
                    {
                        match settings::update(|st| {
                            st.engine = settings::ENGINE_NATIVE.into();
                            Ok(())
                        }) {
                            Ok(()) => {
                                drop_worker();
                                *engine_text = settings::ENGINE_NATIVE.into();
                                *page_status = t(k::PLUGINS_NATIVE_OK).into();
                            }
                            Err(e) => *page_status = format!("❌ {e}"),
                        }
                    }
                });
            });

            if save_plugin_cfg || ui.shortcut_pressed(cpui::Shortcut::command('s')) {
                let name = state.loaded.clone();
                let g = state.form_g.clone();
                let l = state.form_l.clone();
                match settings::update(|st| {
                    let po = st.plugins.entry(name.clone()).or_default();
                    po.global = g;
                    po.local = l;
                    Ok(())
                }) {
                    Ok(()) => {
                        *page_status = i18n::fill(t(k::PLUGINS_SAVED), &name);
                        ui.toast(i18n::fill(t(k::PLUGINS_SAVED_TOAST), &name)).success();
                    }
                    Err(e) => *page_status = format!("❌ {e}"),
                }
            }
        }
    });

    if let Some(idx) = picked_idx {
        state.selected = idx;
        state.request_load_if_needed(bus, page_status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_schema_fields() {
        let schema = json!({
            "title": "阿巴阿巴OCR",
            "type": "group",
            "api_key": {"title": "Api密钥", "default": "", "toolTip": "密钥提示"},
            "threshold": {"title": "阈值", "default": 0.6},
            "language": {"title": "语言", "optionsList": [["zh_CN", "简体中文"], ["en_US", "English"]]},
            "weird": "不是对象的叶子应跳过"
        });
        let fields = parse_schema(&schema);
        assert_eq!(fields.len(), 3);
        let by_key = |k: &str| {
            fields
                .iter()
                .find(|f| f.key == k)
                .unwrap_or_else(|| panic!("字段 {k} 缺失"))
                .clone()
        };
        let api = by_key("api_key");
        assert_eq!(api.title, "Api密钥");
        assert_eq!(api.tool_tip, "密钥提示");
        assert_eq!(
            api.kind,
            FieldKind::Text {
                default: String::new()
            }
        );

        let threshold = by_key("threshold");
        assert_eq!(
            threshold.kind,
            FieldKind::Text {
                default: "0.6".into()
            }
        );

        match by_key("language").kind {
            FieldKind::Select { options, default } => {
                assert_eq!(options.len(), 2);
                assert_eq!(options[0], ("zh_CN".into(), "简体中文".into()));
                assert_eq!(default, "zh_CN");
            }
            other => panic!("预期下拉，实际 {other:?}"),
        }
    }

    #[test]
    fn merge_form_saved_overrides_default() {
        let fields = vec![FieldView {
            key: "api_key".into(),
            title: "密钥".into(),
            tool_tip: String::new(),
            kind: FieldKind::Text {
                default: String::new(),
            },
        }];
        let mut saved = BTreeMap::new();
        saved.insert("api_key".to_string(), "sk-9".to_string());
        let merged = merge_form(&fields, &saved);
        assert_eq!(merged[0].1, "sk-9");
        let merged2 = merge_form(&fields, &BTreeMap::new());
        assert_eq!(merged2[0].1, "");
    }

    #[test]
    fn merge_coerce_types() {
        let schema = json!({
            "type": "group",
            "threshold": {"default": 0.6},
            "api_key": {"default": ""},
        });
        let mut vals = BTreeMap::new();
        vals.insert("threshold".to_string(), "0.8".to_string());
        let v = merge_coerce(&vals, &schema);
        assert_eq!(v["threshold"], json!(0.8));
        assert_eq!(v["api_key"], json!(""));
        assert!(v.get("missing").is_none());

        let v2 = merge_coerce(&BTreeMap::new(), &schema);
        assert_eq!(v2["threshold"], json!(0.6));

        let mut vals3 = BTreeMap::new();
        vals3.insert("api_key".to_string(), "12345".to_string());
        let v3 = merge_coerce(&vals3, &schema);
        assert_eq!(v3["api_key"], json!("12345"));

        let schema_b = json!({"flag": {"default": true}});
        let mut vals_b = BTreeMap::new();
        vals_b.insert("flag".to_string(), "false".to_string());
        assert_eq!(merge_coerce(&vals_b, &schema_b)["flag"], json!(false));
    }

    #[test]
    #[ignore = "需 python3 环境；手动冒烟运行：cargo test -p rumi-ui -- --ignored"]
    fn worker_smoke_demo_plugin() {
        let dir = plugin_dir_of("demo_AbaOCR");
        assert!(
            dir.join("__init__.py").is_file(),
            "plugins/demo_AbaOCR 不存在（{}）",
            dir.display()
        );

        let info = fetch_info_blocking(&dir).expect("fetch_info_blocking");
        assert_eq!(info.name, "demo_AbaOCR");
        assert_eq!(info.group, "ocr");
        cache_schema(info);

        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        let lines = run_bytes_recognize("demo_AbaOCR", &png).expect("run_bytes_recognize");
        assert!(!lines.is_empty());
        assert!(lines[0].text.contains("阿巴阿巴"));

        respawn_for_lang("en_US").expect("respawn_for_lang");
        let lines2 = run_bytes_recognize("demo_AbaOCR", &png).expect("run after respawn");
        assert!(!lines2.is_empty());

        drop_worker();
    }
}
