//! icon —— 应用 / 窗口 / 托盘图标单一事实来源（编译期嵌入 `ui/assets/icon-256.png`）。
//!
//! 图标资源由 `scripts/gen-icons.py` 使用 Noto Sans CJK SC Bold 统一生成：
//! - 亮天蓝对角渐变 `#56ccff → #3b82f6` + 顶部柔光 + 真实字体「识」字（带轻投影）；
//! - 与 macOS `AppIcon.icns`、Windows `appicon.ico`、Linux `hicolor` PNG/SVG、
//!   Web `favicon.svg` 100% 同源，运行时零字体依赖。

const ICON_256_PNG: &[u8] = include_bytes!("../assets/icon-256.png");

/// 图标 PNG 字节（256px，单测复用）
#[cfg(test)]
pub fn app_icon_png(size: u32) -> Vec<u8> {
    if size == 256 {
        return ICON_256_PNG.to_vec();
    }
    let img = image::load_from_memory(ICON_256_PNG)
        .expect("内置图标 PNG 解码失败")
        .to_rgba8();
    let resized = image::imageops::resize(&img, size, size, image::imageops::FilterType::CatmullRom);
    let mut png = Vec::new();
    resized
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("图标 PNG 编码失败");
    png
}

/// 窗口图标位图：256px RGBA，交给 `cpui::Options::icon`（进程级缓存）。
pub fn window_bitmap() -> cpui::Bitmap {
    static BITMAP: std::sync::OnceLock<cpui::Bitmap> = std::sync::OnceLock::new();
    BITMAP
        .get_or_init(|| {
            let img = image::load_from_memory(ICON_256_PNG)
                .expect("内置图标 PNG 解码失败")
                .to_rgba8();
            let (w, h) = img.dimensions();
            cpui::Bitmap::from_rgba(w, h, img.into_raw()).expect("窗口图标 Bitmap 构造失败")
        })
        .clone()
}

/// 托盘图标位图：256px 等比缩到 64×64（HiDPI / Retina 清晰），交给 `cpui_desktop::Tray::new`
pub fn tray_bitmap() -> cpui::Bitmap {
    static BITMAP: std::sync::OnceLock<cpui::Bitmap> = std::sync::OnceLock::new();
    BITMAP
        .get_or_init(|| {
            const TRAY_SIZE: u32 = 64;
            let img = image::load_from_memory(ICON_256_PNG)
                .expect("内置图标 PNG 解码失败")
                .to_rgba8();
            let small = image::imageops::resize(
                &img,
                TRAY_SIZE,
                TRAY_SIZE,
                image::imageops::FilterType::CatmullRom,
            );
            let (w, h) = small.dimensions();
            cpui::Bitmap::from_rgba(w, h, small.into_raw()).expect("托盘图标 Bitmap 构造失败")
        })
        .clone()
}

/// 托盘图标 RGBA：应用图标（256px）等比缩到 32×32（CatmullRom 高质量重采样）
#[cfg(test)]
pub fn tray_icon_rgba() -> Vec<u8> {
    const TRAY_SIZE: u32 = 32;
    let img = image::load_from_memory(ICON_256_PNG)
        .expect("内置图标 PNG 解码失败")
        .to_rgba8();
    let small = image::imageops::resize(
        &img,
        TRAY_SIZE,
        TRAY_SIZE,
        image::imageops::FilterType::CatmullRom,
    );
    small.into_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_png_is_valid_256_rounded() {
        let png = app_icon_png(256);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "应为 PNG magic");
        let img = image::load_from_memory(&png).expect("PNG 可解码");
        assert_eq!((img.width(), img.height()), (256, 256));

        let rgba = img.to_rgba8();
        // 圆角外（角点）全透明，顶边中点不透明（确认圆角矩形填满画布）
        assert_eq!(rgba.get_pixel(0, 0).0[3], 0, "角点应在圆角外");
        assert_eq!(rgba.get_pixel(128, 2).0[3], 255, "顶边中点应在圆角方块内");
        assert!(
            rgba.pixels().any(|p| p.0[3] == 255),
            "至少存在方块本体像素"
        );
        // 中心一带应在方块内，且左上背景呈亮天蓝色
        let center = rgba.get_pixel(128, 128);
        assert_eq!(center.0[3], 255, "中心应在方块内");
        let bg_tl = rgba.get_pixel(40, 40).0;
        assert_eq!(bg_tl[3], 255);
        assert!(
            bg_tl[2] >= 240 && bg_tl[1] >= 170,
            "左上背景应为亮天蓝，实际 {bg_tl:?}"
        );
        assert_eq!(window_bitmap().size(), (256, 256));
        assert_eq!(tray_bitmap().size(), (64, 64));
    }

    #[test]
    fn tray_icon_rgba_is_32x32_rgba() {
        let buf = tray_icon_rgba();
        assert_eq!(buf.len(), 32 * 32 * 4, "应为 32x32x4 的 RGBA buffer（4 通道）");
        assert_eq!(<image::Rgba<u8> as image::Pixel>::CHANNEL_COUNT, 4);
        let img = image::RgbaImage::from_raw(32, 32, buf).expect("缓冲与尺寸匹配");
        assert_eq!(img.dimensions(), (32, 32));
        assert!(img.pixels().any(|p| p.0[3] == 255), "缩放后仍应有不透明像素");
    }
}
