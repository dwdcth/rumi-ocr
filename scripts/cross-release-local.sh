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
set -euo pipefail
export LC_ALL=C

LABEL="${1:-v0.2.0-rc1}"
TARGETS="${2:-all}"
CACHE="${RUMI_CROSS_CACHE:-/mnt/s790/cache/rumi-cross}"
SDK="${MACOS_SDK:-/mnt/s790/cache/jiyi-cross/MacOSX14.5.sdk}"
AUDIT="${AUDIT_SCRIPT:-$HOME/.agents/skills/rust-cross-compile/scripts/audit_binary.py}"
ORT_VERSION="1.22.1"
JOBS="${CARGO_BUILD_JOBS:-4}"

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
    nice -n 15 ionice -c 3 cargo zigbuild --release -p rumi-ui --target "$target" \
      --no-default-features --features "$PREBUILT_FEATS"

  local bin="target/$target/release/rumi-ui"
  python3 "$AUDIT" macos "$bin" --arch "$arch"

  python3 - "$bin" "$ver" "$arch" "$CACHE/ort/$ort_rid/libonnxruntime.dylib" \
    "$omp_dir/libomp.dylib" "$ORT_VERSION" "ui/assets/AppIcon.icns" \
    "$CACHE/bin/dmg" "$AUDIT" "$work" "$dmg_path" <<'PY'
import hashlib, os, shutil, stat, struct, subprocess, sys

(bin_src, ver, arch_audit, ort_src, omp_src, ort_ver,
 icns_src, dmg_bin, audit_py, work, dmg_path) = sys.argv[1:]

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

if os.path.exists(work):
    shutil.rmtree(work)
stage = os.path.join(work, "stage")
verify_dir = os.path.join(work, "verify")
app_dir = os.path.join(stage, "Rumi OCR.app")
app_contents = os.path.join(app_dir, "Contents")
macos_dir = os.path.join(app_contents, "MacOS")
lib_dir = os.path.join(macos_dir, "lib")
res_dir = os.path.join(app_contents, "Resources")
os.makedirs(lib_dir, exist_ok=True)
os.makedirs(res_dir, exist_ok=True)

with open(os.path.join(app_contents, "Info.plist"), "w", encoding="utf-8") as f:
    f.write(info_plist)
with open(os.path.join(app_contents, "PkgInfo"), "wb") as f:
    f.write(b"APPL????")
shutil.copy2(icns_src, os.path.join(res_dir, "AppIcon.icns"))

for lproj, content in (
    ("zh-Hans.lproj", zh_strings),
    ("zh_CN.lproj", zh_strings),
    ("en.lproj", en_strings),
):
    lproj_dir = os.path.join(res_dir, lproj)
    os.makedirs(lproj_dir, exist_ok=True)
    with open(os.path.join(lproj_dir, "InfoPlist.strings"), "w", encoding="utf-16") as f:
        f.write(content)

# 同目录临时文件 + chmod 755 + os.replace 原子换新 inode（避免 SMB 挂载下旧 AMFI/vnode 缓存）
tmp_bin = os.path.join(macos_dir, f".rumi-ui.tmp.{os.getpid()}")
if os.path.exists(tmp_bin):
    os.remove(tmp_bin)
shutil.copy2(bin_src, tmp_bin)
os.chmod(tmp_bin, 0o755)
os.replace(tmp_bin, os.path.join(macos_dir, "rumi-ui"))
bin_dst = os.path.join(macos_dir, "rumi-ui")

ort_name = f"libonnxruntime.{ort_ver}.dylib"
ort_dst = os.path.join(lib_dir, ort_name)
shutil.copy2(ort_src, ort_dst)
os.chmod(ort_dst, 0o755)
os.symlink(ort_name, os.path.join(lib_dir, "libonnxruntime.dylib"))

omp_dst = os.path.join(lib_dir, "libomp.dylib")
shutil.copy2(omp_src, omp_dst)
os.chmod(omp_dst, 0o755)

for d in (app_dir, app_contents, macos_dir, res_dir):
    os.utime(d, None)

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
v_bin = os.path.join(v_contents, "MacOS", "rumi-ui")
v_icns = os.path.join(v_contents, "Resources", "AppIcon.icns")
assert sha256(bin_src) == sha256(v_bin)
assert sha256(icns_src) == sha256(v_icns)
assert stat.S_IMODE(os.lstat(v_bin).st_mode) == 0o755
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

print(run(["python3", audit_py, "macos", v_bin, "--arch", arch_audit]).stdout.strip())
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
