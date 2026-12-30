//! autostart —— 三平台开机自启（Linux XDG autostart / macOS LaunchAgents / Windows Run）。
//!
//! 约束：
//! - 渲染期仅限 `#[cfg(unix)]` 使用纯 `Path::is_file()` 检测状态，严禁在 UI 帧内调用外部进程；
//! - Windows `reg.exe` 参数走数组并加 `CREATE_NO_WINDOW`，值带双引号防路径空格解析错误；
//! - 静默启动参数统一使用 `--background`。

use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::PathBuf;

/// 开启或关闭开机自启；`minimized == true` 时追加 `--background` 静默驻留托盘。
pub fn set_enabled(enabled: bool, minimized: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_EXE_PATH), e))?;
    set_enabled_for_exe(&exe, enabled, minimized)
}

#[cfg(unix)]
pub fn is_enabled() -> bool {
    autostart_path().is_some_and(|p| p.is_file())
}

#[cfg(target_os = "linux")]
fn autostart_path() -> Option<PathBuf> {
    dirs::config_dir()
        .map(|d| d.join("autostart").join(format!("{}.desktop", crate::platform::APP_ID)))
}

#[cfg(target_os = "macos")]
fn autostart_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| {
        h.join("Library")
            .join("LaunchAgents")
            .join(format!("{}.plist", crate::platform::APP_BUNDLE_ID))
    })
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn render_linux_desktop(exe: &Path, minimized: bool) -> Result<String, String> {
    let escaped = crate::platform::escape_desktop_exec(exe)?;
    let arg = if minimized { " --background" } else { "" };
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name={en}\n\
         Name[zh_CN]={zh}\n\
         Name[zh]={zh}\n\
         Exec=\"{escaped}\"{arg}\n\
         Icon={id}\n\
         Terminal=false\n\
         Categories=Graphics;Utility;\n\
         StartupWMClass={id}\n\
         X-GNOME-Autostart-enabled=true\n",
        en = crate::platform::APP_NAME_EN,
        zh = crate::platform::APP_NAME_ZH,
        id = crate::platform::APP_ID,
    ))
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn render_macos_plist(exe: &Path, minimized: bool) -> Result<String, String> {
    let raw = exe
        .to_str()
        .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string())?;
    if raw.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string());
    }
    let bg_arg = if minimized {
        "\n        <string>--background</string>"
    } else {
        ""
    };
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>Label</key>\n\
             <string>{label}</string>\n\
             <key>ProgramArguments</key>\n\
             <array>\n\
                 <string>{exe}</string>{bg_arg}\n\
             </array>\n\
             <key>RunAtLoad</key>\n\
             <true/>\n\
             <key>LimitLoadToSessionType</key>\n\
             <string>Aqua</string>\n\
         </dict>\n\
         </plist>\n",
        label = crate::platform::APP_BUNDLE_ID,
        exe = escape_xml(raw),
    ))
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn format_windows_run_value(exe: &Path, minimized: bool) -> Result<String, String> {
    let raw = exe
        .to_str()
        .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string())?;
    if raw.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err(crate::i18n::tt(crate::i18n::k::SYS_ERR_INVALID_PATH).to_string());
    }
    if minimized {
        Ok(format!("\"{raw}\" --background"))
    } else {
        Ok(format!("\"{raw}\""))
    }
}

#[cfg(target_os = "linux")]
fn write_linux_autostart_at(path: &Path, exe: &Path, enabled: bool, minimized: bool) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    if !enabled {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(crate::i18n::fill(
                    crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO),
                    e,
                ));
            }
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e)
        })?;
    }
    let content = render_linux_desktop(exe, minimized)?;
    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, content).map_err(|e| {
        crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e)
    })?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
    std::fs::rename(&tmp, path)
        .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e))
}

fn set_enabled_for_exe(exe: &Path, enabled: bool, minimized: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let path = autostart_path()
            .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_LOCATE_DIR).to_string())?;
        write_linux_autostart_at(&path, exe, enabled, minimized)
    }
    #[cfg(target_os = "macos")]
    {
        let path = autostart_path()
            .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_LOCATE_DIR).to_string())?;
        if !enabled {
            match std::fs::remove_file(&path) {
                Ok(()) => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => {
                    return Err(crate::i18n::fill(
                        crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO),
                        e,
                    ));
                }
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e)
            })?;
        }
        let content = render_macos_plist(exe, minimized)?;
        let tmp = path.with_extension("plist.tmp");
        std::fs::write(&tmp, content).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e)
        })?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_AUTOSTART_IO), e)
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut cmd = Command::new("reg.exe");
        if enabled {
            let val = format_windows_run_value(exe, minimized)?;
            cmd.args([
                "add",
                RUN_KEY,
                "/v",
                crate::platform::APP_AUTOSTART_REG_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &val,
                "/f",
            ]);
        } else {
            cmd.args([
                "delete",
                RUN_KEY,
                "/v",
                crate::platform::APP_AUTOSTART_REG_NAME,
                "/f",
            ]);
        }
        let st = cmd
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_CMD_EXEC), e))?;
        if st.success() || !enabled {
            Ok(())
        } else {
            Err(crate::i18n::fill(
                crate::i18n::tt(crate::i18n::k::SYS_ERR_CMD_STATUS),
                st,
            ))
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = (exe, enabled, minimized);
        Err(crate::i18n::tt(crate::i18n::k::SYS_ERR_UNSUPPORTED).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_desktop_entry_contains_localized_names_and_flag() {
        let normal = render_linux_desktop(Path::new("/opt/Rumi OCR/rumi-ui"), false).unwrap();
        assert!(normal.contains("Name=Rumi OCR\n"));
        assert!(normal.contains("Name[zh_CN]=如米识图\n"));
        assert!(normal.contains("Name[zh]=如米识图\n"));
        assert!(normal.contains("Exec=\"/opt/Rumi OCR/rumi-ui\"\n"));
        assert!(normal.contains("Icon=rumi-ocr\n"));
        assert!(!normal.contains("--background"));

        let bg = render_linux_desktop(Path::new("/opt/rumi-ui"), true).unwrap();
        assert!(bg.contains("Exec=\"/opt/rumi-ui\" --background\n"));
    }

    #[test]
    fn macos_plist_has_aqua_session_and_xml_escaping() {
        let plist = render_macos_plist(Path::new("/Applications/R&D<App>/rumi-ui"), true).unwrap();
        assert!(plist.contains("<string>io.github.dwdcth.rumi-ocr</string>"));
        assert!(plist.contains("<key>LimitLoadToSessionType</key>"));
        assert!(plist.contains("<string>Aqua</string>"));
        assert!(plist.contains("/Applications/R&amp;D&lt;App&gt;/rumi-ui"));
        assert!(plist.contains("<string>--background</string>"));

        let fg = render_macos_plist(Path::new("/Applications/Rumi OCR.app/Contents/MacOS/rumi-ui"), false).unwrap();
        assert!(!fg.contains("--background"));
    }

    #[test]
    fn windows_run_value_is_quoted_with_optional_flag() {
        assert_eq!(
            format_windows_run_value(Path::new(r"C:\Program Files\Rumi\rumi-ui.exe"), false).unwrap(),
            r#""C:\Program Files\Rumi\rumi-ui.exe""#
        );
        assert_eq!(
            format_windows_run_value(Path::new(r"C:\Rumi\rumi-ui.exe"), true).unwrap(),
            r#""C:\Rumi\rumi-ui.exe" --background"#
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_autostart_writes_0644_and_removes_cleanly() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rumi-autostart-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("autostart").join("rumi-ocr.desktop");
        write_linux_autostart_at(&path, Path::new("/tmp/rumi-ui"), true, true).unwrap();
        assert!(path.is_file());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
        write_linux_autostart_at(&path, Path::new("/tmp/rumi-ui"), false, true).unwrap();
        assert!(!path.exists());
        write_linux_autostart_at(&path, Path::new("/tmp/rumi-ui"), false, true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
