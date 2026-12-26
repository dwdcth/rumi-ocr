#!/usr/bin/env python3
"""生成 Rumi OCR 统一亮天蓝「识」品牌图标（PNG / SVG / favicon / ICO / macOS HIG .icns）。

字形直接取自系统安装的 Noto Sans CJK SC Bold（通过 Pillow 高清光栅化与
fontTools 精确导出矢量轮廓），杜绝手写笔画比例失真。

视觉规范：
- 对角渐变：左上 `#56ccff` → 右下 `#3b82f6` (`t = 0.3 * x/s + 0.7 * y/s`)
- 顶部柔和高光：`y/s < 0.30` 按 `((1 - (y/s)/0.30)^2) * 0.16` 混入纯白
- 纯白「识」字（居中占画布 64% 视觉墨盒，下移 `0.018 * s` 处叠加柔和深蓝投影）
- PNG / ICO / `icon.rs` 采用 tight 圆角方块（`rx = 22%`，无外留白/外阴影），保证托盘清晰
- macOS `AppIcon.icns` 采用 Apple HIG 1024×1024 画布 + 824×824 超椭圆 squircle + 柔和投影
"""

from __future__ import annotations

import argparse
import os
import struct
from pathlib import Path

import numpy as np
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTCollection
from PIL import Image, ImageDraw, ImageFilter, ImageFont

REPO_ROOT = Path(__file__).resolve().parent.parent
ASSETS_DIR = REPO_ROOT / "ui" / "assets"
FAVICON_PATH = REPO_ROOT / "server" / "web" / "favicon.svg"

FONT_CANDIDATES = [
    Path("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
    Path("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc"),
]
GLYPH_CHAR = "识"
GLYPH_RATIO = 0.64

TOP_RGB = np.array([86.0, 204.0, 255.0], dtype=np.float32)  # #56ccff
BOT_RGB = np.array([59.0, 130.0, 246.0], dtype=np.float32)  # #3b82f6
SHADOW_RGB = (18, 42, 86)

PNG_SIZES = (16, 32, 48, 64, 128, 256, 512)
ICO_SIZES = [(s, s) for s in (16, 24, 32, 48, 64, 128, 256)]
ICNS_SIZES = [(s, s) for s in (16, 32, 64, 128, 256, 512, 1024)]


def find_sc_bold_font() -> tuple[Path, int]:
    for path in FONT_CANDIDATES:
        if not path.is_file():
            continue
        col = TTCollection(str(path))
        for idx, font in enumerate(col.fonts):
            name = font["name"].getDebugName(4) or ""
            if "SC" in name and "Bold" in name and "Mono" not in name:
                return path, idx
    raise FileNotFoundError("Noto Sans CJK SC Bold TTC not found on host")


def extract_glyph_svg_path(font_path: Path, ttc_index: int, ch: str, box_size: float = 100.0) -> str:
    col = TTCollection(str(font_path))
    font = col.fonts[ttc_index]
    gname = font.getBestCmap()[ord(ch)]
    gset = font.getGlyphSet()

    bpen = BoundsPen(gset)
    gset[gname].draw(bpen)
    x0, y0, x1, y1 = bpen.bounds
    gw, gh = x1 - x0, y1 - y0
    scale = (box_size * GLYPH_RATIO) / max(gw, gh)
    cx, cy = (x0 + x1) * 0.5, (y0 + y1) * 0.5
    tx = box_size * 0.5 - cx * scale
    ty = box_size * 0.5 + cy * scale  # SVG Y 向下，字体 Y 向上

    svg_pen = SVGPathPen(gset)
    tpen = TransformPen(svg_pen, (scale, 0.0, 0.0, -scale, tx, ty))
    gset[gname].draw(tpen)
    return svg_pen.getCommands()


def render_glyph_mask(size: int, font_path: Path, ttc_index: int, ch: str) -> Image.Image:
    # 2× 超采样光栅化后按精确墨盒缩放并居中到 size×size
    hi = size * 2
    font = ImageFont.truetype(str(font_path), int(round(hi * 0.80)), index=ttc_index)
    tmp = Image.new("L", (hi * 2, hi * 2), 0)
    draw = ImageDraw.Draw(tmp)
    draw.text((hi // 2, hi // 2), ch, fill=255, font=font)
    bbox = tmp.getbbox()
    assert bbox is not None, f"Empty glyph render for {ch!r}"
    cropped = tmp.crop(bbox)
    cw, ch_px = cropped.size
    target_max = int(round(size * GLYPH_RATIO))
    scale = target_max / max(cw, ch_px)
    nw = max(1, int(round(cw * scale)))
    nh = max(1, int(round(ch_px * scale)))
    resized = cropped.resize((nw, nh), Image.Resampling.LANCZOS)

    mask = Image.new("L", (size, size), 0)
    mask.paste(resized, ((size - nw) // 2, (size - nh) // 2))
    return mask


def round_rect_alpha_field(px: np.ndarray, py: np.ndarray, size: float, radius: float) -> np.ndarray:
    half = size * 0.5
    qx = np.abs(px - half) - (half - radius)
    qy = np.abs(py - half) - (half - radius)
    out = np.sqrt(np.maximum(qx, 0.0) ** 2 + np.maximum(qy, 0.0) ** 2)
    d = out + np.minimum(np.maximum(qx, qy), 0.0) - radius
    return np.clip(0.5 - d, 0.0, 1.0)


def render_icon(
    size: int, font_path: Path, ttc_index: int, rounded: bool = True
) -> Image.Image:
    s = float(size)
    coords = np.arange(size, dtype=np.float32) + 0.5
    px, py = np.meshgrid(coords, coords)

    t = np.clip((0.3 * px + 0.7 * py) / s, 0.0, 1.0)[..., None]
    rgb = TOP_RGB + (BOT_RGB - TOP_RGB) * t

    sheen = (np.maximum(1.0 - (py / s) / 0.30, 0.0) ** 2) * 0.16
    rgb = rgb + (255.0 - rgb) * sheen[..., None]

    bg = np.zeros((size, size, 4), dtype=np.uint8)
    bg[..., :3] = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    bg[..., 3] = 255
    canvas = Image.fromarray(bg, mode="RGBA")

    glyph_mask = render_glyph_mask(size, font_path, ttc_index, GLYPH_CHAR)

    # 柔和深蓝文字阴影
    dy = max(1, int(round(s * 0.018)))
    blur = max(1.0, s * 0.014)
    sh_alpha = Image.new("L", (size, size), 0)
    sh_alpha.paste(glyph_mask, (0, dy))
    sh_alpha = sh_alpha.filter(ImageFilter.GaussianBlur(radius=blur))
    sh_alpha = sh_alpha.point(lambda a: int(round(a * 0.20)))
    shadow_layer = Image.new("RGBA", (size, size), (*SHADOW_RGB, 0))
    shadow_layer.putalpha(sh_alpha)
    canvas.alpha_composite(shadow_layer)

    # 纯白「识」前景字
    glyph_layer = Image.new("RGBA", (size, size), (255, 255, 255, 0))
    glyph_layer.putalpha(glyph_mask)
    canvas.alpha_composite(glyph_layer)

    if rounded:
        a_bg = round_rect_alpha_field(px, py, s, s * 0.22)
        arr = np.array(canvas, dtype=np.uint8)
        arr[..., 3] = np.clip(np.rint(a_bg * 255.0), 0, 255).astype(np.uint8)
        arr[arr[..., 3] == 0] = 0
        canvas = Image.fromarray(arr, mode="RGBA")
    return canvas


def squircle_mask(size: int, power: float = 5.0, supersample: int = 4) -> Image.Image:
    hi = size * supersample
    coords = (np.arange(hi, dtype=np.float32) + 0.5) / (hi * 0.5) - 1.0
    x, y = np.meshgrid(coords, coords)
    inside = (np.abs(x) ** power + np.abs(y) ** power) <= 1.0
    mask_hi = Image.fromarray((inside * 255).astype(np.uint8), mode="L")
    return mask_hi.resize((size, size), Image.Resampling.LANCZOS)


def render_macos_hig_icon(font_path: Path, ttc_index: int) -> Image.Image:
    canvas = 1024
    body = 824
    offset = (canvas - body) // 2

    base = render_icon(body, font_path, ttc_index, rounded=False)
    mask = squircle_mask(body, power=5.0, supersample=4)
    base.putalpha(mask)

    # 阴影：剪影 alpha × 0.28 → 高斯模糊 σ=14 → 下移 12px
    shadow_alpha = Image.new("L", (canvas, canvas), 0)
    shadow_alpha.paste(mask, (offset, offset + 12))
    shadow_alpha = shadow_alpha.point(lambda a: int(round(a * 0.28)))
    shadow_alpha = shadow_alpha.filter(ImageFilter.GaussianBlur(radius=14))
    shadow = Image.new("RGBA", (canvas, canvas), (*SHADOW_RGB, 0))
    shadow.putalpha(shadow_alpha)

    out = Image.new("RGBA", (canvas, canvas), (0, 0, 0, 0))
    out.alpha_composite(shadow)
    out.alpha_composite(base, (offset, offset))
    return out


def svg_content(glyph_d: str) -> str:
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
  <defs>
    <linearGradient id="bg" x1="0%" y1="0%" x2="43%" y2="100%">
      <stop offset="0%" stop-color="#56ccff"/>
      <stop offset="100%" stop-color="#3b82f6"/>
    </linearGradient>
    <linearGradient id="sheen" x1="0%" y1="0%" x2="0%" y2="30%">
      <stop offset="0%" stop-color="#ffffff" stop-opacity="0.16"/>
      <stop offset="100%" stop-color="#ffffff" stop-opacity="0"/>
    </linearGradient>
    <filter id="gshadow" x="-15%" y="-15%" width="130%" height="140%">
      <feDropShadow dx="0" dy="1.8" stdDeviation="1.4" flood-color="#122a56" flood-opacity="0.20"/>
    </filter>
  </defs>
  <rect x="0" y="0" width="100" height="100" rx="22" fill="url(#bg)"/>
  <rect x="0" y="0" width="100" height="100" rx="22" fill="url(#sheen)"/>
  <path d="{glyph_d}" fill="#ffffff" filter="url(#gshadow)"/>
</svg>
"""


def inspect_ico(path: Path) -> list[tuple[int, int]]:
    data = path.read_bytes()
    reserved, img_type, count = struct.unpack("<HHH", data[:6])
    assert reserved == 0 and img_type == 1 and count >= 1, f"Invalid ICO header in {path}"
    sizes: list[tuple[int, int]] = []
    for idx in range(count):
        off = 6 + idx * 16
        w, h = data[off], data[off + 1]
        sizes.append((256 if w == 0 else w, 256 if h == 0 else h))
    return sizes


def inspect_icns(path: Path) -> list[str]:
    data = path.read_bytes()
    assert data[:4] == b"icns", f"{path} missing icns magic"
    total_len = struct.unpack(">I", data[4:8])[0]
    assert total_len == len(data), f"{path} length mismatch: {total_len} != {len(data)}"
    tags: list[str] = []
    pos = 8
    while pos + 8 <= len(data):
        tag = data[pos : pos + 4].decode("ascii", errors="replace")
        chunk_len = struct.unpack(">I", data[pos + 4 : pos + 8])[0]
        assert chunk_len >= 8 and pos + chunk_len <= len(data)
        tags.append(tag)
        pos += chunk_len
    return tags


def save_preview(tight_1024: Image.Image, hig_1024: Image.Image, out_path: Path) -> None:
    backgrounds = [
        ("Dark #2c2e34", (44, 46, 52, 255), (235, 238, 244, 255)),
        ("Gray #8a8c90", (138, 140, 144, 255), (24, 26, 30, 255)),
        ("Light #e8eaee", (232, 234, 238, 255), (36, 40, 48, 255)),
    ]
    w, h = 680, 620
    canvas = Image.new("RGBA", (w, h), (255, 255, 255, 255))
    draw = ImageDraw.Draw(canvas)

    hig_128 = hig_1024.resize((128, 128), Image.Resampling.LANCZOS)
    task_64 = tight_1024.resize((64, 64), Image.Resampling.LANCZOS)
    tray_36 = tight_1024.resize((36, 36), Image.Resampling.LANCZOS)
    tray_36_x2 = tray_36.resize((72, 72), Image.Resampling.NEAREST)
    tray_18 = tight_1024.resize((18, 18), Image.Resampling.LANCZOS)

    row_h = h // len(backgrounds)
    for idx, (label, bg, fg) in enumerate(backgrounds):
        y0 = idx * row_h
        draw.rectangle((0, y0, w, y0 + row_h), fill=bg)
        draw.text((20, y0 + 14), label, fill=fg)

        cy = y0 + row_h // 2 + 10
        items = [
            (40, hig_128, "Dock 128"),
            (225, task_64, "Taskbar 64"),
            (360, tray_36_x2, "Tray 36 (2x zoom)"),
            (490, tray_36, "Tray 36"),
            (585, tray_18, "Tray 18"),
        ]
        for x, img, cap in items:
            iy = cy - img.height // 2
            canvas.alpha_composite(img, (x, iy))
            draw.text((x, y0 + row_h - 26), cap, fill=fg)

    out_path.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(out_path, format="PNG")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate unified bright Rumi OCR icons.")
    parser.add_argument("--preview", type=Path, default=None, help="Write 3-background preview PNG.")
    args = parser.parse_args()

    font_path, ttc_index = find_sc_bold_font()
    print(f"using font: {font_path} (ttc index {ttc_index})")

    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    tight_1024 = render_icon(1024, font_path, ttc_index, rounded=True)
    hig_1024 = render_macos_hig_icon(font_path, ttc_index)

    for sz in PNG_SIZES:
        img = tight_1024.resize((sz, sz), Image.Resampling.LANCZOS)
        assert img.mode == "RGBA"
        out = ASSETS_DIR / f"icon-{sz}.png"
        img.save(out, format="PNG")
        print(f"wrote {out} ({sz}x{sz} RGBA)")

    icon_256 = tight_1024.resize((256, 256), Image.Resampling.LANCZOS)
    icon_256.save(ASSETS_DIR / "icon.png", format="PNG")
    print(f"wrote {ASSETS_DIR / 'icon.png'} (256x256 RGBA)")

    glyph_d = extract_glyph_svg_path(font_path, ttc_index, GLYPH_CHAR, box_size=100.0)
    svg = svg_content(glyph_d)
    for p in (ASSETS_DIR / "icon.svg", FAVICON_PATH):
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(svg, encoding="utf-8")
        print(f"wrote {p} (svg path len={len(glyph_d)})")

    ico_path = ASSETS_DIR / "appicon.ico"
    tight_1024.save(ico_path, format="ICO", sizes=ICO_SIZES)
    ico_sizes = inspect_ico(ico_path)
    print(f"wrote {ico_path} ({os.path.getsize(ico_path)} bytes, sizes={ico_sizes})")
    assert sorted(ico_sizes) == sorted(ICO_SIZES), f"ICO size mismatch: {ico_sizes}"

    icns_path = ASSETS_DIR / "AppIcon.icns"
    hig_1024.save(icns_path, format="ICNS", sizes=ICNS_SIZES)
    tags = inspect_icns(icns_path)
    print(f"wrote {icns_path} ({os.path.getsize(icns_path)} bytes, chunks={tags})")
    assert "ic10" in tags, f"Expected 1024px ic10 chunk in {icns_path}, got {tags}"

    if args.preview is not None:
        save_preview(tight_1024, hig_1024, args.preview)
        print(f"wrote preview {args.preview}")


if __name__ == "__main__":
    main()
