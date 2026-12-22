//! config —— 委托 [`rumi_core::settings`] 的薄包装（保留既有 `AppConfig` API 兼容）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use rumi_core::settings::{EngineChoice, Settings};

#[derive(Debug, Clone, Default)]
pub struct AppConfig {
    inner: Settings,
    plugins_json: BTreeMap<String, (Option<serde_json::Value>, Option<serde_json::Value>)>,
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        let (inner, _) = rumi_core::settings::load_from(path);
        let plugins_json = inner
            .plugins
            .iter()
            .map(|(name, po)| {
                let g = (!po.global.is_empty())
                    .then(|| serde_json::to_value(&po.global).ok())
                    .flatten();
                let l = (!po.local.is_empty())
                    .then(|| serde_json::to_value(&po.local).ok())
                    .flatten();
                (name.clone(), (g, l))
            })
            .collect();
        Self {
            inner,
            plugins_json,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.inner
    }

    pub fn engine(&self) -> EngineChoice {
        self.inner.engine_choice()
    }

    pub fn port(&self) -> u16 {
        self.inner.http_port
    }

    pub fn token(&self) -> Option<&str> {
        self.inner.token_opt()
    }

    pub fn plugin_global(&self, name: &str) -> Option<&serde_json::Value> {
        self.plugins_json.get(name).and_then(|(g, _)| g.as_ref())
    }

    pub fn plugin_local(&self, name: &str) -> Option<&serde_json::Value> {
        self.plugins_json.get(name).and_then(|(_, l)| l.as_ref())
    }
}

pub fn default_config_path() -> Option<PathBuf> {
    Some(rumi_core::settings::config_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_choice_parsing() {
        assert_eq!(EngineChoice::parse("native"), EngineChoice::Native);
        assert_eq!(EngineChoice::parse(""), EngineChoice::Native);
        assert_eq!(
            EngineChoice::parse("plugin:demo_AbaOCR"),
            EngineChoice::Plugin("demo_AbaOCR".into())
        );
        assert_eq!(EngineChoice::parse(" plugin:x "), EngineChoice::Plugin("x".into()));
        assert_eq!(EngineChoice::parse("plugin:"), EngineChoice::Native);
        assert_eq!(EngineChoice::parse("bogus"), EngineChoice::Native);
        assert_eq!(EngineChoice::Native.label(), "native");
        assert_eq!(EngineChoice::Plugin("p".into()).label(), "plugin:p");
    }

    #[test]
    fn load_missing_file_defaults_to_native() {
        let cfg = AppConfig::load(Path::new("/nonexistent/rumi/config.toml"));
        assert_eq!(cfg.engine(), EngineChoice::Native);
        assert_eq!(cfg.port(), 1224);
        assert_eq!(cfg.token(), None);
    }

    #[test]
    fn load_flat_and_nested_sections() {
        let dir = std::env::temp_dir().join(format!("rumi-cfgtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let flat = dir.join("flat.toml");
        std::fs::write(&flat, "engine = \"plugin:demo_AbaOCR\"\nport = 1225\n").unwrap();
        let cfg = AppConfig::load(&flat);
        assert_eq!(cfg.engine(), EngineChoice::Plugin("demo_AbaOCR".into()));
        assert_eq!(cfg.port(), 1225);

        let nested = dir.join("nested.toml");
        std::fs::write(
            &nested,
            "engine = \"native\"\nport = 9\n\n[server]\nport = 12345\ntoken = \"abc\"\n",
        )
        .unwrap();
        let cfg = AppConfig::load(&nested);
        assert_eq!(cfg.engine(), EngineChoice::Native);
        assert_eq!(cfg.port(), 12345);
        assert_eq!(cfg.token(), Some("abc"));

        let broken = dir.join("broken.toml");
        std::fs::write(&broken, "???not toml[[[").unwrap();
        let cfg = AppConfig::load(&broken);
        assert_eq!(cfg.port(), 1224);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
