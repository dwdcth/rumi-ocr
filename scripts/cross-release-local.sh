#!/usr/bin/env bash
# Single-host local cross-compilation & packaging pipeline for all 6 rumi-ocr CI targets.
#
# Usage:
#   scripts/cross-release-local.sh [LABEL] [TARGETS]
#
# Examples:
#   scripts/cross-release-local.sh v0.2.0-rc1 all
#   scripts/cross-release-local.sh v0.2.0-rc1 x86_64-unknown-linux-gnu,loongarch64-unknown-linux-gnu
#
# Environment overrides:
#   RUMI_CROSS_CACHE   Cache root holding ort/, ct2/, sysroot-*, isoc23-*, msvc-compat/, xwin/, bin/
#                      (default: /mnt/s790/cache/rumi-cross)
#   MACOS_SDK          Path to MacOSX14.5.sdk (default: /mnt/s790/cache/jiyi-cross/MacOSX14.5.sdk)
#   AUDIT_SCRIPT       Path to rust-cross-compile audit_binary.py
#   CARGO_BUILD_JOBS   Parallel jobs (default: 4, throttled with nice -n 15 ionice -c 3)
#   MACOS_ARCHIVE      0 (default): output unpacked $DIST/macos-<arch>/Rumi OCR.app only;
#                      1: also pack single-.app .tar.gz and .dmg
set -euo pipefail
export LC_ALL=C

LABEL="${1:-v0.2.0-rc1}"
TARGETS="${2:-all}"
CACHE="${RUMI_CROSS_CACHE:-/mnt/s790/cache/rumi-cross}"
SDK="${MACOS_SDK:-/mnt/s790/cache/jiyi-cross/MacOSX14.5.sdk}"
AUDIT="${AUDIT_SCRIPT:-$HOME/.agents/skills/rust-cross-compile/scripts/audit_binary.py}"
ORT_VERSION="1.22.1"
JOBS="${CARGO_BUILD_JOBS:-4}"
MACOS_ARCHIVE="${MACOS_ARCHIVE:-0}"

DIST="$CACHE/dist-$LABEL"
STAGE_PARENT="$CACHE/stage-$LABEL"
mkdir -p "$DIST" "$STAGE_PARENT"

export CARGO_BUILD_JOBS="$JOBS"
export CMAKE_BUILD_PARALLEL_LEVEL="$JOBS"
export RAYON_NUM_THREADS="$JOBS"

ALL_TARGETS=(
  x86_64-unknown-linux-gnu
  aarch64-unknown-linux-gnu
  loongarch64-unknown-linux-gnu
  aarch64-apple-darwin
  x86_64-apple-darwin
  x86_64-pc-windows-msvc
)

if [ "$TARGETS" = "all" ]; then
  SELECTED=("${ALL_TARGETS[@]}")
else
  IFS=',' read -ra SELECTED <<< "$TARGETS"
fi

BINS=(rumi-ui rumi-server rumi-capture rumi-translate-cli)
PREBUILT_FEATS="rumi-translate/ct2-prebuilt,rumi-ui/ct2-prebuilt,rumi-server/ct2-prebuilt"

clean_stage() {
  local dir="$1"
  python3 -c 'import shutil, sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$dir"
}

copy_linux_desktop_assets() {
  local stage="$1"
  mkdir -p "$stage/ui/assets"
  cp rumi-ocr.desktop install-desktop.sh "$stage/"
  chmod +x "$stage/install-desktop.sh"
  cp ui/assets/icon.png ui/assets/icon.svg ui/assets/icon-*.png "$stage/ui/assets/"
}

write_unix_wrappers() {
  local stage="$1"
  local is_linux="$2"
  for b in "${BINS[@]}"; do
    {
      echo '#!/bin/sh'
      echo 'DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)'
      if [ "$is_linux" = "1" ]; then
        echo 'export LD_LIBRARY_PATH="$DIR/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"'
      fi
      echo "exec \"\$DIR/$b\" \"\$@\""
    } > "$stage/run-$b.sh"
    chmod +x "$stage/run-$b.sh"
  done
}

build_linux_x64() {
  local target=x86_64-unknown-linux-gnu
  local stage="$STAGE_PARENT/rumi-$LABEL-$target"
  CC_x86_64_unknown_linux_gnu=clang-14 \
  CXX_x86_64_unknown_linux_gnu=clang++-14 \
  CXXFLAGS_x86_64_unknown_linux_gnu="-march=x86-64" \
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=clang-14 \
  CT2RS_PREBUILT_DIR="$CACHE/ct2/$target" \
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=lld -C link-arg=-Wl,--exclude-libs,ALL -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--disable-new-dtags -C link-arg=-Wl,-rpath,\$ORIGIN/lib -C link-arg=-L$CACHE/isoc23-x64 -C link-arg=-lisoc23_compat" \
    nice -n 15 ionice -c 3 cargo build --release --workspace --target "$target" \
      --no-default-features --features "$PREBUILT_FEATS"

  clean_stage "$stage" && mkdir -p "$stage/lib"
  for b in "${BINS[@]}"; do
    local bin="target/$target/release/$b"
    python3 "$AUDIT" linux "$bin" --max-glibc 2.35
    test "$(nm -D "$bin" | c++filt | grep -c 'google::protobuf' || true)" -eq 0
    cp "$bin" "$stage/"
  done
  cp README.md "$stage/" 2>/dev/null || true
  cp -P "$CACHE/ort/linux-x64/libonnxruntime.so" "$CACHE/ort/linux-x64/libonnxruntime.so.1" "$stage/lib/"
  copy_linux_desktop_assets "$stage"
  write_unix_wrappers "$stage" 1
  bash scripts/check-linux-package.sh "$stage"
  tar -czf "$DIST/rumi-$LABEL-$target.tar.gz" -C "$STAGE_PARENT" "rumi-$LABEL-$target"
}

build_linux_arm64() {
  local target=aarch64-unknown-linux-gnu
  local sys="$CACHE/sysroot-arm64"
  local stage="$STAGE_PARENT/rumi-$LABEL-$target"
  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$CACHE/bin/arm64-cc" \
  CC_aarch64_unknown_linux_gnu="$CACHE/bin/arm64-cc" \
  CXX_aarch64_unknown_linux_gnu="$CACHE/bin/arm64-cxx" \
  AR_aarch64_unknown_linux_gnu=llvm-ar-14 \
  PKG_CONFIG_ALLOW_CROSS=1 \
  PKG_CONFIG_SYSROOT_DIR_aarch64_unknown_linux_gnu="$sys" \
  PKG_CONFIG_LIBDIR_aarch64_unknown_linux_gnu="$sys/usr/lib/aarch64-linux-gnu/pkgconfig:$sys/usr/share/pkgconfig" \
  BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu --sysroot=$sys" \
  CT2RS_PREBUILT_DIR="$CACHE/ct2/$target" \
  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-Wl,--exclude-libs,ALL -C link-arg=-Wl,--gc-sections -C link-arg=-Wl,--disable-new-dtags -C link-arg=-Wl,-rpath,\$ORIGIN/lib -C link-arg=-L$CACHE/isoc23-arm64 -C link-arg=-lisoc23_compat" \
    nice -n 15 ionice -c 3 cargo build --release --workspace --target "$target" \
      --no-default-features --features "$PREBUILT_FEATS"

  clean_stage "$stage" && mkdir -p "$stage/lib"
  for b in "${BINS[@]}"; do
    local bin="target/$target/release/$b"
    python3 "$AUDIT" linux "$bin" --max-glibc 2.35
    test "$(nm -D "$bin" | c++filt | grep -c 'google::protobuf' || true)" -eq 0
    cp "$bin" "$stage/"
  done
  cp README.md "$stage/" 2>/dev/null || true
  cp -P "$CACHE/ort/linux-arm64/libonnxruntime.so" "$CACHE/ort/linux-arm64/libonnxruntime.so.1" "$stage/lib/"
  copy_linux_desktop_assets "$stage"
  write_unix_wrappers "$stage" 1
  bash scripts/check-linux-package.sh "$stage"
  tar -czf "$DIST/rumi-$LABEL-$target.tar.gz" -C "$STAGE_PARENT" "rumi-$LABEL-$target"
}

build_linux_loong64() {
  local target=loongarch64-unknown-linux-gnu
  local sys="$CACHE/sysroot-loong64"
  local stage="$STAGE_PARENT/rumi-$LABEL-$target"
  RUMI_SKIP_EXCLUDE_LIBS=1 \
  CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_LINKER="$CACHE/bin/loong64-linker" \
  CC_loongarch64_unknown_linux_gnu="$CACHE/bin/loong64-cc" \
  CXX_loongarch64_unknown_linux_gnu="$CACHE/bin/loong64-cxx" \
  AR_loongarch64_unknown_linux_gnu="$CACHE/bin/zig-ar" \
  PKG_CONFIG_ALLOW_CROSS=1 \
  PKG_CONFIG_SYSROOT_DIR_loongarch64_unknown_linux_gnu="$sys" \
  PKG_CONFIG_LIBDIR_loongarch64_unknown_linux_gnu="$sys/usr/lib/loongarch64-linux-gnu/pkgconfig:$sys/usr/share/pkgconfig" \
  BINDGEN_EXTRA_CLANG_ARGS_loongarch64_unknown_linux_gnu="--target=riscv64-linux-gnu -isystem $sys/usr/include/loongarch64-linux-gnu -isystem $sys/usr/include" \
  CT2RS_PREBUILT_DIR="$CACHE/ct2/$target" \
  CARGO_TARGET_LOONGARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS='-C link-arg=-Wl,--gc-sections -C link-arg=-Wl,-rpath,$ORIGIN/lib' \
    nice -n 15 ionice -c 3 cargo build --release --workspace --target "$target" --no-default-features

  clean_stage "$stage" && mkdir -p "$stage/lib"
  for b in "${BINS[@]}"; do
    cp "target/$target/release/$b" "$stage/$b"
    # Zig always emits DT_RUNPATH; promote to DT_RPATH so packaged lib/ beats ld.so.cache.
    patchelf --force-rpath --set-rpath '$ORIGIN/lib' "$stage/$b"
    python3 "$AUDIT" linux "$stage/$b" --max-glibc 2.38
    test "$(nm -D "$stage/$b" | c++filt | grep -c 'google::protobuf' || true)" -eq 0
  done
  cp README.md "$stage/" 2>/dev/null || true
  cp -L "$sys/opt/onnxruntime/lib/libonnxruntime.so" "$stage/lib/libonnxruntime.so"
  ln -sf libonnxruntime.so "$stage/lib/libonnxruntime.so.1"
  copy_linux_desktop_assets "$stage"
  write_unix_wrappers "$stage" 1
  bash scripts/check-linux-package.sh "$stage"
  tar -czf "$DIST/rumi-$LABEL-$target.tar.gz" -C "$STAGE_PARENT" "rumi-$LABEL-$target"
}

build_macos() {
  local target="$1" arch="$2" ort_rid="$3" omp_sub="$4"
  local ver="${LABEL#v}"
  local omp_dir="$CACHE/macos-omp/$omp_sub"
  local app_dir="$DIST/macos-${omp_sub}/Rumi OCR.app"
  local tgz_path="$DIST/rumi-$LABEL-$target.tar.gz"
  local dmg_path="$DIST/Rumi-OCR-${ver}-${omp_sub}.dmg"
  local work="$STAGE_PARENT/dmg-work-$target"
  local rf_var="CARGO_TARGET_$(echo "$target" | tr '[:lower:]-' '[:upper:]_')_RUSTFLAGS"
  local bg_under="BINDGEN_EXTRA_CLANG_ARGS_$(echo "$target" | tr '-' '_')"
  local bg_hyph="BINDGEN_EXTRA_CLANG_ARGS_${target}"

  env \
    SDKROOT="$SDK" \
    COREAUDIO_SDK_PATH="$SDK" \
    MACOSX_DEPLOYMENT_TARGET=11.0 \
    CT2RS_PREBUILT_DIR="$CACHE/ct2/$target" \
    "$bg_under=-include ${SDK}/usr/include/TargetConditionals.h" \
    "$bg_hyph=-target ${target} -isysroot ${SDK} -iframework ${SDK}/System/Library/Frameworks -isystem ${SDK}/usr/include -include ${SDK}/usr/include/TargetConditionals.h" \
    "$rf_var=-C link-arg=-F${SDK}/System/Library/Frameworks -C link-arg=-L${SDK}/usr/lib -C link-arg=-L${omp_dir} -C link-arg=-Wl,-rpath,@executable_path/lib -C link-arg=-Wl,-dead_strip -C link-arg=-Wl,-dead_strip_dylibs" \
    nice -n 15 ionice -c 3 cargo zigbuild --release --workspace --target "$target" \
      --no-default-features --features "$PREBUILT_FEATS"

  local bin_dir="target/$target/release"
  for b in "${BINS[@]}"; do
    python3 "$AUDIT" macos "$bin_dir/$b" --arch "$arch"
  done
  python3 "$AUDIT" macos "$omp_dir/libomp.dylib" --arch "$arch"

  python3 - "$bin_dir" "$ver" "$arch" "$CACHE/ort/$ort_rid/libonnxruntime.dylib" \
    "$omp_dir/libomp.dylib" "$ORT_VERSION" "ui/assets/AppIcon.icns" \
    "$CACHE/bin/dmg" "$AUDIT" "$app_dir" "$work" "$dmg_path" "$tgz_path" "$MACOS_ARCHIVE" <<'PY'
import hashlib, os, plistlib, shutil, stat, struct, subprocess, sys

(bin_dir, ver, arch_audit, ort_src, omp_src, ort_ver,
 icns_src, dmg_bin, audit_py, app_dir, work, dmg_path, tgz_path, do_archive) = sys.argv[1:]
BINS = ("rumi-ui", "rumi-server", "rumi-capture", "rumi-translate-cli")

def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def run(cmd, check=True):
    res = subprocess.run(cmd, text=True, capture_output=True)
    if check and res.returncode != 0:
        print(res.stdout)
        print(res.stderr, file=sys.stderr)
        raise RuntimeError(f"Command failed ({res.returncode}): {cmd}")
    return res

info_plist = f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
\t<key>CFBundleDevelopmentRegion</key>
\t<string>zh_CN</string>
\t<key>CFBundleLocalizations</key>
\t<array>
\t\t<string>zh_CN</string>
\t\t<string>zh-Hans</string>
\t\t<string>en</string>
\t</array>
\t<key>LSHasLocalizedDisplayName</key>
\t<true/>
\t<key>CFBundleName</key>
\t<string>Rumi OCR</string>
\t<key>CFBundleDisplayName</key>
\t<string>Rumi OCR</string>
\t<key>CFBundleIdentifier</key>
\t<string>io.github.dwdcth.rumi-ocr</string>
\t<key>CFBundleVersion</key>
\t<string>{ver}</string>
\t<key>CFBundleShortVersionString</key>
\t<string>{ver}</string>
\t<key>CFBundleInfoDictionaryVersion</key>
\t<string>6.0</string>
\t<key>CFBundlePackageType</key>
\t<string>APPL</string>
\t<key>CFBundleSignature</key>
\t<string>????</string>
\t<key>CFBundleExecutable</key>
\t<string>rumi-ui</string>
\t<key>CFBundleIconFile</key>
\t<string>AppIcon</string>
\t<key>LSMinimumSystemVersion</key>
\t<string>11.0</string>
\t<key>LSApplicationCategoryType</key>
\t<string>public.app-category.productivity</string>
\t<key>NSHighResolutionCapable</key>
\t<true/>
\t<key>NSSupportsAutomaticGraphicsSwitching</key>
\t<true/>
\t<key>NSScreenCaptureUsageDescription</key>
\t<string>如米识图（Rumi OCR）需要屏幕录制权限以进行全屏、区域和窗口截图识别。</string>
</dict>
</plist>
"""

zh_strings = '''"CFBundleDisplayName" = "如米识图";
"CFBundleName" = "如米识图";
"NSScreenCaptureUsageDescription" = "如米识图需要屏幕录制权限以进行全屏、区域和窗口截图识别。";
'''

en_strings = '''"CFBundleDisplayName" = "Rumi OCR";
"CFBundleName" = "Rumi OCR";
"NSScreenCaptureUsageDescription" = "Rumi OCR needs Screen Recording permission for full-screen, region, and window capture OCR.";
'''

def atomic_copy(src, dst, mode=None):
    tmp = os.path.join(os.path.dirname(dst), f".{os.path.basename(dst)}.tmp.{os.getpid()}")
    if os.path.exists(tmp) or os.path.islink(tmp):
        os.remove(tmp)
    shutil.copy2(src, tmp)
    if mode is not None:
        os.chmod(tmp, mode)
    os.replace(tmp, dst)

def atomic_symlink(target, link_path):
    tmp = os.path.join(os.path.dirname(link_path), f".{os.path.basename(link_path)}.tmp.{os.getpid()}")
    if os.path.exists(tmp) or os.path.islink(tmp):
        os.remove(tmp)
    os.symlink(target, tmp)
    os.replace(tmp, link_path)

app_contents = os.path.join(app_dir, "Contents")
macos_dir = os.path.join(app_contents, "MacOS")
lib_dir = os.path.join(macos_dir, "lib")
res_dir = os.path.join(app_contents, "Resources")
os.makedirs(lib_dir, exist_ok=True)
os.makedirs(res_dir, exist_ok=True)

ui_dst = os.path.join(macos_dir, "rumi-ui")
old_ui_inode = os.lstat(ui_dst).st_ino if os.path.exists(ui_dst) else None

info_path = os.path.join(app_contents, "Info.plist")
with open(info_path + f".tmp.{os.getpid()}", "w", encoding="utf-8") as f:
    f.write(info_plist)
os.replace(info_path + f".tmp.{os.getpid()}", info_path)

pkginfo_path = os.path.join(app_contents, "PkgInfo")
with open(pkginfo_path + f".tmp.{os.getpid()}", "wb") as f:
    f.write(b"APPL????")
os.replace(pkginfo_path + f".tmp.{os.getpid()}", pkginfo_path)

icns_dst = os.path.join(res_dir, "AppIcon.icns")
atomic_copy(icns_src, icns_dst)
if os.path.isfile("README.md"):
    atomic_copy("README.md", os.path.join(res_dir, "README.md"))

for lproj, content in (
    ("zh-Hans.lproj", zh_strings),
    ("zh_CN.lproj", zh_strings),
    ("en.lproj", en_strings),
):
    lproj_dir = os.path.join(res_dir, lproj)
    os.makedirs(lproj_dir, exist_ok=True)
    sp = os.path.join(lproj_dir, "InfoPlist.strings")
    sp_tmp = sp + f".tmp.{os.getpid()}"
    with open(sp_tmp, "w", encoding="utf-16") as f:
        f.write(content)
    os.replace(sp_tmp, sp)

# 同目录临时文件 + chmod 755 + os.replace 原子换新 inode（避免 SMB 挂载下旧 AMFI/vnode 缓存）
for b in BINS:
    atomic_copy(os.path.join(bin_dir, b), os.path.join(macos_dir, b), 0o755)

ort_name = f"libonnxruntime.{ort_ver}.dylib"
ort_dst = os.path.join(lib_dir, ort_name)
atomic_copy(ort_src, ort_dst, 0o755)
ort_link = os.path.join(lib_dir, "libonnxruntime.dylib")
atomic_symlink(ort_name, ort_link)

omp_dst = os.path.join(lib_dir, "libomp.dylib")
atomic_copy(omp_src, omp_dst, 0o755)

for d in (app_dir, app_contents, macos_dir, lib_dir, res_dir):
    os.utime(d, None)

# 组装后自检
with open(info_path, "rb") as f:
    plist = plistlib.load(f)
assert plist["CFBundleIdentifier"] == "io.github.dwdcth.rumi-ocr", plist
assert plist["CFBundleExecutable"] == "rumi-ui", plist
assert plist["LSHasLocalizedDisplayName"] is True, plist
assert plist["CFBundleShortVersionString"] == ver, plist
with open(pkginfo_path, "rb") as f:
    assert f.read() == b"APPL????"
with open(icns_dst, "rb") as f:
    assert f.read(4) == b"icns"
for lproj, expected in (
    ("zh-Hans.lproj", "如米识图"),
    ("zh_CN.lproj", "如米识图"),
    ("en.lproj", "Rumi OCR"),
):
    sp = os.path.join(res_dir, lproj, "InfoPlist.strings")
    with open(sp, "rb") as f:
        assert f.read(2) in (b"\xff\xfe", b"\xfe\xff"), f"missing UTF-16 BOM in {sp}"
    with open(sp, encoding="utf-16") as f:
        text = f.read()
    assert f'"CFBundleDisplayName" = "{expected}"' in text, f"unexpected {sp}: {text}"
for b in BINS:
    dst_b = os.path.join(macos_dir, b)
    assert sha256(os.path.join(bin_dir, b)) == sha256(dst_b), f"sha256 mismatch for {b}"
    assert stat.S_IMODE(os.lstat(dst_b).st_mode) == 0o755, f"mode mismatch for {b}"
new_ui_inode = os.lstat(ui_dst).st_ino
if old_ui_inode is not None:
    assert new_ui_inode != old_ui_inode, f"inode unchanged ({new_ui_inode}) after atomic replace"
assert os.path.islink(ort_link) and os.readlink(ort_link) == ort_name
assert os.path.isfile(ort_link)

print(f"APP OK: {app_dir} (rumi-ui inode={new_ui_inode})")

if do_archive != "1":
    sys.exit(0)

if os.path.exists(work):
    shutil.rmtree(work)
stage = os.path.join(work, "stage")
verify_dir = os.path.join(work, "verify")
os.makedirs(stage, exist_ok=True)
shutil.copytree(app_dir, os.path.join(stage, "Rumi OCR.app"), symlinks=True)

# 方案 A 单 .app tar.gz（必须在创建 stage/Applications 软链之前打包）
tgz_new = tgz_path + ".new"
if os.path.exists(tgz_new):
    os.remove(tgz_new)
run(["tar", "-C", stage, "-czf", tgz_new, "Rumi OCR.app"])
tar_list = run(["tar", "-tzf", tgz_new]).stdout.splitlines()
bad_entries = [e for e in tar_list if not e.startswith("Rumi OCR.app/")]
assert not bad_entries, f"unexpected entries outside Rumi OCR.app/: {bad_entries}"
for req in (
    "Rumi OCR.app/Contents/Info.plist",
    "Rumi OCR.app/Contents/PkgInfo",
    "Rumi OCR.app/Contents/MacOS/rumi-ui",
    "Rumi OCR.app/Contents/MacOS/rumi-server",
    "Rumi OCR.app/Contents/MacOS/rumi-capture",
    "Rumi OCR.app/Contents/MacOS/rumi-translate-cli",
    "Rumi OCR.app/Contents/MacOS/lib/libomp.dylib",
    "Rumi OCR.app/Contents/MacOS/lib/libonnxruntime.dylib",
    "Rumi OCR.app/Contents/Resources/AppIcon.icns",
    "Rumi OCR.app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings",
):
    assert req in tar_list, f"missing {req} in {tgz_new}"
os.replace(tgz_new, tgz_path)
print(f"TAR OK: {tgz_path} ({os.path.getsize(tgz_path)} bytes, {len(tar_list)} entries)")

os.symlink("/Applications", os.path.join(stage, "Applications"))

raw_iso = os.path.join(work, "raw.iso")
hfs_path = os.path.join(work, "HFSPLUS_Hybrid.hfs")
run(["xorriso", "-as", "mkisofs", "-V", "Rumi OCR", "-hfsplus",
     "-apm-block-size", "2048", "-R", "-D", "-no-pad", "-o", raw_iso, stage])

with open(raw_iso, "rb") as f:
    ddm = f.read(4)
    bsz = struct.unpack(">H", ddm[2:4])[0]
    assert ddm[:2] == b"ER" and bsz == 2048
    found = None
    i = 1
    while True:
        f.seek(bsz * i)
        ent = f.read(512)
        if ent[:2] != b"PM":
            break
        _, _, map_blks, start_blk, blk_cnt = struct.unpack(">2sHIII", ent[:16])
        if ent[48:80].split(b"\x00", 1)[0] == b"Apple_HFS":
            found = (start_blk * bsz, blk_cnt * bsz)
            break
        i += 1
        if i > map_blks:
            break
    assert found is not None
    off, length = found
    f.seek(off)
    remaining = length
    with open(hfs_path, "wb") as out:
        while remaining > 0:
            chunk = f.read(min(1 << 20, remaining))
            if not chunk:
                raise RuntimeError("Truncated raw.iso")
            out.write(chunk)
            remaining -= len(chunk)

with open(hfs_path, "rb") as f:
    f.seek(1024)
    vhb = f.read(512)
assert vhb[:2] in (b"H+", b"HX")
block_size, total_blocks = struct.unpack(">II", vhb[40:48])
vol_size = block_size * total_blocks

run(["/sbin/fsck.hfsplus", "-y", hfs_path], check=False)
os.truncate(hfs_path, vol_size)
res_n = run(["/sbin/fsck.hfsplus", "-n", hfs_path], check=True)
assert "The volume Rumi OCR appears to be OK." in (res_n.stdout + res_n.stderr)

new_dmg = dmg_path + ".new"
if os.path.exists(new_dmg):
    os.remove(new_dmg)
run([dmg_bin, hfs_path, new_dmg])
res_t = run(["7z", "t", new_dmg], check=True)
combined_t = res_t.stdout + res_t.stderr
assert "Everything is Ok" in combined_t and "Warning" not in combined_t and "Error" not in combined_t

os.makedirs(verify_dir, exist_ok=True)
run(["7z", "x", "-y", f"-o{verify_dir}", new_dmg])
v_root = os.path.join(verify_dir, "Rumi OCR")
v_contents = os.path.join(v_root, "Rumi OCR.app", "Contents")
v_icns = os.path.join(v_contents, "Resources", "AppIcon.icns")
for b in BINS:
    v_bin = os.path.join(v_contents, "MacOS", b)
    assert sha256(os.path.join(bin_dir, b)) == sha256(v_bin), f"sha256 mismatch for {b}"
    assert stat.S_IMODE(os.lstat(v_bin).st_mode) == 0o755, f"mode mismatch for {b}"
assert sha256(icns_src) == sha256(v_icns)
for lproj, expected in (
    ("zh-Hans.lproj", "如米识图"),
    ("zh_CN.lproj", "如米识图"),
    ("en.lproj", "Rumi OCR"),
):
    sp = os.path.join(v_contents, "Resources", lproj, "InfoPlist.strings")
    assert os.path.isfile(sp), f"missing {sp}"
    with open(sp, encoding="utf-16") as f:
        text = f.read()
    assert f'"CFBundleDisplayName" = "{expected}"' in text, f"unexpected {sp}: {text}"
assert os.path.islink(os.path.join(v_root, "Applications"))
assert os.readlink(os.path.join(v_contents, "MacOS", "lib", "libonnxruntime.dylib")) == ort_name
with open(hfs_path, "rb") as f:
    assert b"/Applications" in f.read()

for b in BINS:
    print(run(["python3", audit_py, "macos", os.path.join(v_contents, "MacOS", b), "--arch", arch_audit]).stdout.strip())
os.replace(new_dmg, dmg_path)
shutil.rmtree(work)
print(f"DMG OK: {dmg_path} ({os.path.getsize(dmg_path)} bytes)")
PY
}

build_windows_msvc() {
  local target=x86_64-pc-windows-msvc
  local stage="$STAGE_PARENT/rumi-$LABEL-$target"
  PATH="$CACHE/bin:$PATH" \
  XWIN_CACHE_DIR="$CACHE/xwin" \
  CC_x86_64_pc_windows_msvc="$CACHE/bin/clang-cl" \
  CXX_x86_64_pc_windows_msvc="$CACHE/bin/clang-cl" \
  CT2RS_PREBUILT_DIR="$CACHE/ct2/$target" \
  CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-C target-feature=+crt-static -C link-arg=/OPT:REF -C link-arg=/OPT:ICF -C link-arg=/LIBPATH:$CACHE/msvc-compat -C link-arg=msvc_stl_compat.lib" \
    nice -n 15 ionice -c 3 cargo xwin build --release --workspace --target "$target" \
      --no-default-features --features "$PREBUILT_FEATS"

  clean_stage "$stage" && mkdir -p "$stage"
  for b in "${BINS[@]}"; do
    local bin="target/$target/release/$b.exe"
    python3 "$AUDIT" windows "$bin"
    cp "$bin" "$stage/"
  done
  cp "$CACHE/ort/win-x64/onnxruntime.dll" "$stage/"
  cp README.md "$stage/" 2>/dev/null || true
  python3 - "$STAGE_PARENT" "rumi-$LABEL-$target" "$DIST/rumi-$LABEL-$target.zip" <<'PY'
import os, sys, zipfile
parent, folder, out_zip = sys.argv[1], sys.argv[2], sys.argv[3]
src = os.path.join(parent, folder)
with zipfile.ZipFile(out_zip, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
    for root, _, files in os.walk(src):
        for fn in sorted(files):
            fp = os.path.join(root, fn)
            zf.write(fp, os.path.relpath(fp, parent))
PY
}

for t in "${SELECTED[@]}"; do
  echo "=== Building $t ($LABEL) ==="
  case "$t" in
    x86_64-unknown-linux-gnu)      build_linux_x64 ;;
    aarch64-unknown-linux-gnu)     build_linux_arm64 ;;
    loongarch64-unknown-linux-gnu) build_linux_loong64 ;;
    aarch64-apple-darwin)          build_macos aarch64-apple-darwin arm64 osx-arm64 arm64 ;;
    x86_64-apple-darwin)           build_macos x86_64-apple-darwin x86_64 osx-x64 x64 ;;
    x86_64-pc-windows-msvc)        build_windows_msvc ;;
    *) echo "Unknown target: $t" >&2; exit 1 ;;
  esac
done

(
  cd "$DIST"
  archives=()
  shopt -s nullglob
  for f in "rumi-$LABEL-"*.tar.gz "rumi-$LABEL-"*.zip "Rumi-OCR-${LABEL#v}-"*.dmg; do
    archives+=("$f")
  done
  if [ "${#archives[@]}" -gt 0 ]; then
    sha256sum "${archives[@]}" > SHA256SUMS.txt
    sha256sum -c SHA256SUMS.txt
  fi
)
