<div align="center">

# 如米识图（Rumi OCR）

**免费、开源、跨平台的离线截图 OCR 文字识别工具**

Rust 复刻自 [Umi-OCR](https://github.com/hiroi-sora/Umi-OCR)，兼容 Umi 插件协议。

[功能](#-特性) · [下载构建](#-下载与构建) · [使用](#-使用) · [插件](#-插件) · [HTTP-API](#-http-api) · [开发](#-开发)

</div>

---

## ✨ 特性

![主界面（浅色）](docs/img/main-light.png)

- **免费开源，离线运行**：识别全程本地完成，无需联网，不上传任何数据
- **截图识别**：全屏 / 区域 / 活动窗口，一键截图即出文字；支持窗口内粘贴图片识别
- **原生引擎**：[oar-ocr](https://github.com/GreatV/oar-ocr)（PP-OCRv6，纯 Rust 实现，模型自动下载缓存）
- **公式识别**：开关一打，行内公式直接输出 LaTeX
- **批量识别**：多图 / 文件夹递归（500 上限）批量转文字或导出
- **PDF 智能处理**：pdf-inspector 逐页分类——文字层页直接提取（零失真），扫描页才
  渲染 + OCR；支持导出**双层可搜索 PDF**（页面原图 + 隐形文字层，CJK 字体子集化）
- **排版解析**：按行 / 段落合并 / 自然分段三种策略，识别后**免重新识别即时切换**
- **文字定位**：点结果行行号，预览图上高亮对应位置
- **划选复制 / 忽略区域 / 忽略规则**：预览图拖选裁剪复制；红框防水印（识别前像素置白）；
  正则行过滤——三重实用工具
- **二维码**：批量页扫码工具卡
- **翻译（离线 + 在线）**：截图/批量识别结果一键翻译；
  [离线引擎](docs/translate-design.md)用 [ctranslate2-rs](https://github.com/jkawamoto/ctranslate2-rs)
  （oneDNN v3.14，Intel/AMD CPU 均优化，int8），默认语言包为 Argos 官方包
  （[argos-net.com](https://argos-net.com/v1/) 直链自动下载，~70MB/方向，也支持导入
  `.argosmodel` 本地包，HF 镜像兜底）；在线引擎支持 Google / Microsoft（免费）、
  DeepL / DeepLX / OpenAI 兼容服务；下载源镜像可在设置页配置（内置国内默认）
- **系统托盘 + 全局热键**：基于 `cpui-desktop`（Linux 纯 Rust `zbus` SNI 托盘 + XDG `GlobalShortcuts` Portal，X11 / Windows / macOS 均走原生后端）；默认 `Alt+Q` 区域截图完成后自动识别并弹窗
- **Umi 插件兼容**：[Umi-OCR 插件](https://github.com/hiroi-sora/Umi-OCR_plugins)解压到
  `plugins/` 即用（系统 Python，不内置解释器）
- **HTTP API + 离线 Web UI**：浏览器访问 `GET /` 直接打开内置离线 Web 界面
  （识别 / 批量 / 翻译 / 插件 / 设置 5 标签页）；API 默认监听 `127.0.0.1:1224`，兼容 Umi 子集并扩展翻译端点
  `/api/translate`、`/api/translate/doc`、`/api/translate/doc_upload`、`/api/translate/models`、
  `/api/translate/models/install`、`/api/translate/models/remove`、`/api/settings`
- **多语言界面**：简体中文显示「如米识图」/ English 显示「Rumi OCR」，词条外置 JSON，易于补充翻译
- **深浅双主题 & 轻量托盘驻留**：关闭窗口到托盘后自动销毁渲染器、清理派生图像/批量页面缓存，并后台卸载离线翻译、公式版面模型与插件子进程释放内存（保留基础 PP-OCRv6 热驻留保障 Alt+Q 秒开）；支持三平台开机自启、静默启动（`--background` / `--show`）与 Linux/Windows 桌面快捷方式
- **运行日志**：文件落盘 + 设置页查看 / 复制 / 导出，排障不求人

| 平台 | 截图后端 | 状态 |
|---|---|---|
| Linux · Wayland | KDE Spectacle D-Bus / xdg-desktop-portal | ✅ 真机主力开发环境 |
| Linux · X11 | xcap + 内置冻结帧选择器 | ✅ Xephyr 实测 |
| Windows / macOS | xcap（真机验收待做） | 🚧 |

## 📥 下载与构建

依赖：Rust（edition 2024）。**无需 WebKitGTK / GTK3 / `libxdo` / `poppler`**（桌面端采用 CPUI 纯 CPU 渲染，PDF 光栅化采用纯 Rust `hayro` 进程内完成）；Linux 源码编译仅需常规音频/显示开发头（`alsa`、`pipewire`、`gbm`、`egl`、`xcb`、`wayland`、`xkbcommon`、`fontconfig`、`dbus`），`python3` 仅使用 Umi 插件时需要。

```bash
git clone <本仓库地址>
cd rumi
cargo build --workspace                              # 全量构建
cargo run -p rumi-ui                                 # GUI
cargo test -p rumi-core -p rumi-ui -p rumi-ocr -p rumi-server  # 测试
```

命令行工具：

```bash
./target/debug/rumi-capture region out.png    # 截图：full / region / window
cargo run -p rumi-cli -- ocr --full --copy    # 截图→识别→stdout/剪贴板 一条龙
cargo run -p rumi-ocr-cli -- file a.png       # 图片 / --pdf doc.pdf / --qr qr.png
cargo run -p rumi-server                      # HTTP API + 离线 Web UI（前台）
cargo run -p rumi-translate -- --install en_zh   # 下载离线语言包（Argos 官方直链）
cargo run -p rumi-translate -- "The default port is 8080."   # 离线翻译（默认 en→zh）
cargo run -p rumi-translate -- --engine google --to zh "text" # 在线翻译
```

依赖补充：ONNX Runtime 现已切换为 **`ort` `load-dynamic` 运行时动态加载**（无需编译期 `pkg-config`，也不会把 ~100 MB 静态库重复编进每个二进制），按 `ORT_DYLIB_PATH` → `<exe_dir>/lib/` → `~/.cache/rumi-ort/` → `/opt/onnxruntime/lib/` → 系统库顺序自动探测。翻译离线引擎首次源码构建需 CMake（编译 oneDNN/CTranslate2，10-20 分钟）；若使用 `deps` release 预编译包，可设置 `CT2RS_PREBUILT_DIR` 并传 `--no-default-features --features rumi-translate/ct2-prebuilt,rumi-ui/ct2-prebuilt,rumi-server/ct2-prebuilt` 跳过 C++ 源码编译。

### 预编译包（6 平台）

[Releases](https://github.com/dwdcth/rumi-ocr/releases) 提供 6 个平台包：Linux x64 / arm64、Windows x64、macOS x64 / arm64、龙芯 loongarch64（新世界）；GitHub Actions `release.yml` 支持推送 `v*` tag 自动触发与手动 `workflow_dispatch` 触发，本地也可通过 `scripts/cross-release-local.sh` 在单一 Linux 宿主完成全 6 架构交叉编译。
解压后：

- **Windows**：`onnxruntime.dll` 已随包（与 exe 同目录），静态 `/MT` CRT（免装 VC++ Redistributable），直接运行 `rumi-ui.exe` 或 `rumi-server.exe`
- **Linux**（x64 / arm64 / loongarch64）：**零 WebKitGTK / GTK3 / `libxdo` / `poppler` 运行时依赖**；`lib/` 已随包携带 `libonnxruntime.so`（+ `.so.1` 软链），二进制内嵌 `DT_RPATH=$ORIGIN/lib`，直接运行 `./rumi-ui`、`./rumi-server` 或通过 `run-*.sh` 均可优先加载包内库
- **macOS**（x64 / arm64）：`lib/` 已随包携带 `libonnxruntime.1.22.1.dylib`（+ `libonnxruntime.dylib` 软链）与 `libomp.dylib`，并写入 `@executable_path/lib` RPATH，免装 Homebrew 依赖；下载的包首次运行若被 Gatekeeper 拦：`xattr -dr com.apple.quarantine .`

## 📖 使用

1. 启动后常驻托盘；`Alt+Q`（可配置）或托盘菜单触发**区域截图 OCR**，
   也可在主窗口点 全屏 / 区域 / 活动窗口 / 粘贴识别
2. 结果区逐行可编辑、逐行复制 / 全部复制；点**行首数字**在预览图上定位该行
3. 预览图上拖选 = 裁剪复制；编辑"忽略区域"拖红框可永久防水印
4. 设置页：主题 / 语言 / 热键 / 端口 / 关闭按钮行为（**最小化到托盘**默认 / 直接退出）、
   开机自启 / 静默启动 / 桌面快捷方式（Linux & Windows）、通知 / 提示音 / 忽略规则；
   出问题可在**日志**卡片查看 / 导出运行日志发给开发者

## 🔌 插件

把 Umi-OCR 插件解压到 `plugins/<名字>/`（含 `__init__.py`），在 UI「插件」页选择并配置。协议兼容点：

- `PluginInfo{group:"ocr", global_options, local_options, api_class}`
- `Api`: `__init__(globalArgd)` / `start(argd)` / `stop()` / `runPath` / `runBytes` / `runBase64`
- 宿主模块 `plugin_i18n`（i18n.csv 翻译）、`umi_log` 由随应用分发的 pyshim 提供
- 有 pip 依赖的插件：自动用系统 python3 建托管 venv（`~/.local/share/rumi/venv`）并安装

内置插件 `plugins/wechat_ocr`：调用**微信 4.x 本地 OCR 引擎**（离线、中文效果好），
Win/Linux/macOS 通用，需系统安装微信 + python3 `protobuf`。可识别**普通二维码与
微信小程序码**（原生引擎独有能力，小程序码返回原始载荷）；bytes 识别走**零拷贝
Shared 通路**（RGBA + mmmojo attach 缓冲区，微信自身截图同款，逆向结论见
[`docs/开发记录.md`](docs/开发记录.md) 2026-10-28 条目）。

## 🌐 HTTP API

```
GET  /                              # 浏览器（Accept: text/html）返回离线 Web UI；其他请求返回 JSON 状态
GET  /api                           # 服务状态
POST /api/ocr                       # {"base64":"..."} 或 {"path":"..."} → {"code":100,"data":[{text,box,score}]}
                                    # 引擎由 config.toml 的 engine 决定（"native" | "plugin:<名>"），改配置热生效
POST /api/translate                 # 文本翻译
POST /api/translate/doc             # 按路径文档翻译
POST /api/translate/doc_upload      # 上传文档翻译
GET  /api/translate/models          # 列出离线语言包
POST /api/translate/models/install  # 安装离线语言包
POST /api/translate/models/remove   # 删除离线语言包
GET  /api/settings                  # 读取非敏感配置
POST /api/settings                  # 更新配置（含翻译与引擎设置）
```

## ⚠️ 已知限制

- **Wayland 全局热键**：通过 XDG `GlobalShortcuts` Portal 注册，需确保 `~/.local/share/applications/rumi-ocr.desktop`
  与 `APP_ID = "rumi-ocr"` 一致并在桌面弹窗中授权；托盘菜单始终提供等价入口
- **portal 区域截图**：KDE 后端未实现规范 v3 的 target=Area，故区域截图走 Spectacle；
  GNOME 后端实现后 portal 路径自动可用
- **Windows / macOS**：`xcap` 截图与原生桌面集成（热键/托盘/通知）仍待真机全面验收
- 插件若用 `sys.__stdout__` 直写会污染协议（Umi 同样不防御）

## 🛠 开发

架构与数据流、按日期的开发日志、踩坑记录与验证工作流，见
[`docs/开发记录.md`](docs/开发记录.md)。任务队列见 `docs/task-queue.md`。
6 平台 CI 构建、预编译依赖、跨发行版打包与发布运维经验总结，见
[`docs/ci-packaging-guide.md`](docs/ci-packaging-guide.md)。

## 📄 许可

本仓库代码以 [木兰宽松许可证，第2版（Mulan PSL v2）](LICENSE) 授权。

致谢与依赖：本项目设计参考 [Umi-OCR](https://github.com/hiroi-sora/Umi-OCR)（MIT），
识别引擎 [oar-ocr](https://github.com/GreatV/oar-ocr)、UI 框架 [CPUI](https://github.com/DEEIX-AI/cpui)
等依赖依其自身许可证授权；`plugins/demo_AbaOCR` 为 Umi-OCR 官方 demo 插件原样收录，
版权归原项目。OCR 模型文件由 oar-ocr 运行时自动下载，模型许可见其项目页。

## 🙏 致谢

- [Umi-OCR](https://github.com/hiroi-sora/Umi-OCR) —— 产品设计与插件协议的蓝本
- [oar-ocr](https://github.com/GreatV/oar-ocr) —— 纯 Rust 的 PP-OCR 推理
- [CPUI](https://github.com/DEEIX-AI/cpui) —— 纯 CPU 渲染的 Rust 跨平台原生 UI 框架
