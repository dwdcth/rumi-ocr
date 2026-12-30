//! desktop_shortcut —— 跨平台桌面快捷方式管理（Linux & Windows；macOS 编译期隐藏）。
//!
//! - Linux：开启时同步写入 hicolor 512×512 图标（`0o644`）、
//!   `~/.local/share/applications/rumi-ocr.desktop`（`0o644`，保护 Wayland GlobalShortcuts Portal）
//!   以及 `<XDG_DESKTOP_DIR>/rumi-ocr.desktop`（`0o755`，可双击启动）；
//!   关闭时**仅删除桌面副本**，保留 `applications/rumi-ocr.desktop` 与图标。
//! - Windows：`powershell.exe` + `CREATE_NO_WINDOW` + 环境变量传参（零字符串拼接），
//!   同时清理另一种语言的旧 `.lnk` 避免桌面双份。

use std::path::Path;
#[cfg(any(target_os = "linux", test))]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
const ICON_512_PNG: &[u8] = include_bytes!("../assets/icon-512.png");

/// 创建或删除桌面快捷方式（非阻塞场景请放在后台线程调用）。
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_EXE_PATH), e))?;
    set_enabled_for_exe(&exe, enabled, crate::i18n::lang())
}

#[cfg(target_os = "linux")]
pub fn is_enabled() -> bool {
    linux_desktop_file_path().is_some_and(|p| p.is_file())
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn parse_xdg_desktop_dir(content: &str, home: &Path) -> Option<PathBuf> {
    let home_str = home.to_str()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("XDG_DESKTOP_DIR=") else {
            continue;
        };
        let unquoted = rest.trim().trim_matches('"');
        if unquoted.is_empty() {
            continue;
        }
        let expanded = unquoted
            .replace("${HOME}", home_str)
            .replace("$HOME", home_str);
        if expanded.starts_with('/') {
            return Some(PathBuf::from(expanded));
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn resolve_linux_desktop_dir(home: &Path) -> PathBuf {
    let cfg_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let user_dirs = cfg_home.join("user-dirs.dirs");
    if let Ok(content) = std::fs::read_to_string(user_dirs)
        && let Some(dir) = parse_xdg_desktop_dir(&content, home)
    {
        return dir;
    }
    for candidate in ["Desktop", "桌面"] {
        let p = home.join(candidate);
        if p.is_dir() {
            return p;
        }
    }
    home.join("Desktop")
}

#[cfg(target_os = "linux")]
fn linux_desktop_file_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    Some(
        resolve_linux_desktop_dir(&home)
            .join(format!("{}.desktop", crate::platform::APP_ID)),
    )
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn render_desktop_entry(exe: &Path) -> Result<String, String> {
    let escaped = crate::platform::escape_desktop_exec(exe)?;
    Ok(format!(
        "[Desktop Entry]\n\
         Version=1.0\n\
         Type=Application\n\
         Name={en}\n\
         Name[zh_CN]={zh}\n\
         Name[zh]={zh}\n\
         GenericName=OCR Application\n\
         GenericName[zh_CN]=截图识别应用\n\
         Comment=Cross-platform screenshot OCR\n\
         Comment[zh_CN]=跨平台截图 OCR 工具\n\
         Exec=\"{escaped}\"\n\
         Icon={id}\n\
         Terminal=false\n\
         Categories=Graphics;Utility;\n\
         StartupWMClass={id}\n",
        en = crate::platform::APP_NAME_EN,
        zh = crate::platform::APP_NAME_ZH,
        id = crate::platform::APP_ID,
    ))
}

#[cfg(target_os = "linux")]
fn sync_linux_shortcut(
    exe: &Path,
    icon_path: &Path,
    apps_path: &Path,
    desktop_path: &Path,
    enabled: bool,
) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    if !enabled {
        // 仅移除桌面副本，保留 applications/<app_id>.desktop 与图标以免破坏 Wayland 热键 Portal。
        match std::fs::remove_file(desktop_path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => {
                return Err(crate::i18n::fill(
                    crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO),
                    e,
                ));
            }
        }
    }

    let entry = render_desktop_entry(exe)?;

    if let Some(p) = icon_path.parent() {
        std::fs::create_dir_all(p).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
        })?;
    }
    std::fs::write(icon_path, ICON_512_PNG).map_err(|e| {
        crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
    })?;
    let _ = std::fs::set_permissions(icon_path, std::fs::Permissions::from_mode(0o644));

    if let Some(p) = apps_path.parent() {
        std::fs::create_dir_all(p).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
        })?;
    }
    std::fs::write(apps_path, &entry).map_err(|e| {
        crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
    })?;
    let _ = std::fs::set_permissions(apps_path, std::fs::Permissions::from_mode(0o644));

    if let Some(p) = desktop_path.parent() {
        std::fs::create_dir_all(p).map_err(|e| {
            crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
        })?;
    }
    std::fs::write(desktop_path, &entry).map_err(|e| {
        crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e)
    })?;
    std::fs::set_permissions(desktop_path, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_SHORTCUT_IO), e))
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn shortcut_lnk_name(lang: &str) -> &'static str {
    if lang.starts_with("en") {
        "Rumi OCR.lnk"
    } else {
        "如米识图.lnk"
    }
}

#[cfg(windows)]
fn win_set_shortcut(exe: &Path, lnk_name: &str, enabled: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps = std::env::var_os("WINDIR")
        .map(|w| std::path::PathBuf::from(w).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .unwrap_or_else(|| std::path::PathBuf::from("powershell.exe"));

    let script = if enabled {
        "$d=[Environment]::GetFolderPath('Desktop'); \
         foreach($n in '如米识图.lnk','Rumi OCR.lnk'){ \
           $old=Join-Path $d $n; \
           if($n -ne $env:RUMI_LNK_NAME -and (Test-Path -LiteralPath $old)){Remove-Item -LiteralPath $old -Force} \
         }; \
         $w=New-Object -ComObject WScript.Shell; \
         $s=$w.CreateShortcut((Join-Path $d $env:RUMI_LNK_NAME)); \
         $s.TargetPath=$env:RUMI_LNK_EXE; \
         $s.WorkingDirectory=(Split-Path -Parent $env:RUMI_LNK_EXE); \
         $s.IconLocation=($env:RUMI_LNK_EXE + ',0'); \
         $s.Save()"
    } else {
        "$d=[Environment]::GetFolderPath('Desktop'); \
         foreach($n in '如米识图.lnk','Rumi OCR.lnk'){ \
           $old=Join-Path $d $n; \
           if(Test-Path -LiteralPath $old){Remove-Item -LiteralPath $old -Force} \
         }"
    };

    let st = Command::new(ps)
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .env("RUMI_LNK_EXE", exe)
        .env("RUMI_LNK_NAME", lnk_name)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| crate::i18n::fill(crate::i18n::tt(crate::i18n::k::SYS_ERR_CMD_EXEC), e))?;
    if st.success() {
        Ok(())
    } else {
        Err(crate::i18n::fill(
            crate::i18n::tt(crate::i18n::k::SYS_ERR_CMD_STATUS),
            st,
        ))
    }
}

fn set_enabled_for_exe(exe: &Path, enabled: bool, lang: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let _ = lang;
        let home = dirs::home_dir()
            .ok_or_else(|| crate::i18n::tt(crate::i18n::k::SYS_ERR_LOCATE_DIR).to_string())?;
        let data_home = dirs::data_local_dir().unwrap_or_else(|| home.join(".local/share"));
        let icon_path = data_home
            .join("icons")
            .join("hicolor")
            .join("512x512")
            .join("apps")
            .join(format!("{}.png", crate::platform::APP_ID));
        let apps_path = data_home
            .join("applications")
            .join(format!("{}.desktop", crate::platform::APP_ID));
        let desktop_path = resolve_linux_desktop_dir(&home)
            .join(format!("{}.desktop", crate::platform::APP_ID));
        sync_linux_shortcut(exe, &icon_path, &apps_path, &desktop_path, enabled)
    }
    #[cfg(windows)]
    {
        win_set_shortcut(exe, shortcut_lnk_name(lang), enabled)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (exe, enabled, lang);
        Err(crate::i18n::tt(crate::i18n::k::SYS_ERR_UNSUPPORTED).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_xdg_desktop_dir_expands_home() {
        let home = Path::new("/home/demo");
        let content = "# comment\nXDG_DESKTOP_DIR=\"$HOME/桌面\"\n";
        assert_eq!(
            parse_xdg_desktop_dir(content, home),
            Some(PathBuf::from("/home/demo/桌面"))
        );
        let content2 = "XDG_DESKTOP_DIR=\"${HOME}/Desktop\"\n";
        assert_eq!(
            parse_xdg_desktop_dir(content2, home),
            Some(PathBuf::from("/home/demo/Desktop"))
        );
        assert_eq!(parse_xdg_desktop_dir("XDG_DOWNLOAD_DIR=\"$HOME/dl\"", home), None);
    }

    #[test]
    fn shortcut_lnk_name_matches_language() {
        assert_eq!(shortcut_lnk_name("zh_CN"), "如米识图.lnk");
        assert_eq!(shortcut_lnk_name("en_US"), "Rumi OCR.lnk");
    }

    #[test]
    fn desktop_entry_contains_localized_names() {
        let entry = render_desktop_entry(Path::new("/opt/rumi/rumi-ui")).unwrap();
        assert!(entry.contains("Name=Rumi OCR\n"));
        assert!(entry.contains("Name[zh_CN]=如米识图\n"));
        assert!(entry.contains("Name[zh]=如米识图\n"));
        assert!(entry.contains("Icon=rumi-ocr\n"));
        assert!(entry.contains("StartupWMClass=rumi-ocr\n"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_shortcut_sets_0755_and_preserves_applications_on_disable() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("rumi-shortcut-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let icon = root.join("icons/rumi-ocr.png");
        let apps = root.join("applications/rumi-ocr.desktop");
        let desktop = root.join("Desktop/rumi-ocr.desktop");

        sync_linux_shortcut(Path::new("/tmp/rumi-ui"), &icon, &apps, &desktop, true).unwrap();
        assert!(icon.is_file());
        assert!(apps.is_file());
        assert!(desktop.is_file());
        assert_eq!(std::fs::metadata(&icon).unwrap().permissions().mode() & 0o777, 0o644);
        assert_eq!(std::fs::metadata(&apps).unwrap().permissions().mode() & 0o777, 0o644);
        assert_eq!(std::fs::metadata(&desktop).unwrap().permissions().mode() & 0o777, 0o755);

        sync_linux_shortcut(Path::new("/tmp/rumi-ui"), &icon, &apps, &desktop, false).unwrap();
        assert!(!desktop.exists(), "关闭时应移除桌面副本");
        assert!(apps.is_file(), "关闭时必须保留 applications/*.desktop 以保护 Wayland Portal");
        assert!(icon.is_file());

        let _ = std::fs::remove_dir_all(&root);
    }
}
