//! logger —— 运行日志：文件落盘 + stderr 双写（桌面端与服务端共用）。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

pub const ROTATE_BYTES: u64 = 1024 * 1024;

static ACTIVE_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
static HANDLE: RwLock<Option<Mutex<std::fs::File>>> = RwLock::new(None);

pub fn log_dir() -> PathBuf {
    if let Some(dir) = ACTIVE_DIR.read().unwrap_or_else(|p| p.into_inner()).clone() {
        return dir;
    }
    if let Some(d) = std::env::var_os("RUMI_DATA_DIR") {
        return PathBuf::from(d).join("rumi").join("logs");
    }
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rumi")
        .join("logs")
}

pub fn log_path() -> PathBuf {
    log_dir().join("rumi.log")
}

pub fn init() {
    let base = std::env::var_os("RUMI_DATA_DIR")
        .map(PathBuf::from)
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    init_at(&base);
}

pub fn init_at(data_dir: &Path) {
    let dir = data_dir.join("rumi").join("logs");
    let _ = std::fs::create_dir_all(&dir);
    *ACTIVE_DIR.write().unwrap_or_else(|p| p.into_inner()) = Some(dir.clone());
    let path = dir.join("rumi.log");
    if let Ok(meta) = std::fs::metadata(&path)
        && meta.len() > ROTATE_BYTES
    {
        let old = dir.join("rumi.log.old");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(&path, &old);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    *HANDLE.write().unwrap_or_else(|p| p.into_inner()) = file.map(Mutex::new);
    let line = format!(
        "===== Rumi OCR 启动 v{} os={} =====",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS
    );
    write_line(&line);
}

pub fn info(module: &str, msg: String) {
    write_line(&format!("{} [{module}] {msg}", now_ts()));
}

pub fn err(module: &str, msg: String) {
    info(module, msg);
}

fn write_line(line: &str) {
    let guard = HANDLE.read().unwrap_or_else(|p| p.into_inner());
    if let Some(f) = guard.as_ref()
        && let Ok(mut f) = f.lock()
    {
        let _ = writeln!(f, "{line}");
    }
    drop(guard);
    eprintln!("{line}");
}

fn now_ts() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn read_all() -> String {
    std::fs::read_to_string(log_path()).unwrap_or_default()
}

pub fn tail(max_bytes: usize) -> String {
    let all = read_all();
    if all.len() <= max_bytes {
        return all;
    }
    let mut start = all.len() - max_bytes;
    while start < all.len() && !all.is_char_boundary(start) {
        start += 1;
    }
    format!("…（仅显示末尾 {max_bytes} 字节）\n{}", &all[start..])
}

pub fn export_to(dest: &Path) -> Result<(), String> {
    let src = log_path();
    if !src.exists() {
        return Err("暂无日志文件".into());
    }
    std::fs::copy(&src, dest)
        .map(|_| ())
        .map_err(|e| format!("复制日志到 {}：{e}", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SERIAL: Mutex<()> = Mutex::new(());

    fn tmp_dir() -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("rumi-core-log-{}-{n}", std::process::id()))
    }

    #[test]
    fn init_info_read_and_tail_truncates() {
        let _g = SERIAL.lock().unwrap();
        let dir = tmp_dir();
        init_at(&dir);
        info("ocr", "中文测试第一行".into());
        info("net", "second line ok".into());
        let all = read_all();
        assert!(all.contains("[ocr] 中文测试第一行"));
        assert!(all.contains("[net] second line ok"));
        let t = tail(24);
        assert!(t.starts_with("…（仅显示末尾 24 字节）"));
        let dest = dir.join("exported.txt");
        export_to(&dest).unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), all);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn init_rotates_oversized_log() {
        let _g = SERIAL.lock().unwrap();
        let dir = tmp_dir();
        let ldir = dir.join("rumi").join("logs");
        std::fs::create_dir_all(&ldir).unwrap();
        let big = vec![b'x'; ROTATE_BYTES as usize + 16];
        std::fs::write(ldir.join("rumi.log"), big).unwrap();
        init_at(&dir);
        assert!(ldir.join("rumi.log.old").exists());
        assert!(std::fs::metadata(ldir.join("rumi.log")).unwrap().len() < 1024);
        std::fs::remove_dir_all(&dir).ok();
    }
}
