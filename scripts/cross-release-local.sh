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
  local omp_dir="$CACHE/macos-omp/$omp_sub"
  local stage="$STAGE_PARENT/rumi-$LABEL-$target"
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

  clean_stage "$stage" && mkdir -p "$stage/lib"
  for b in "${BINS[@]}"; do
    local bin="target/$target/release/$b"
    python3 "$AUDIT" macos "$bin" --arch "$arch"
    cp "$bin" "$stage/"
  done
  cp README.md "$stage/" 2>/dev/null || true
  cp "$CACHE/ort/$ort_rid/libonnxruntime.dylib" "$stage/lib/libonnxruntime.${ORT_VERSION}.dylib"
  ln -sf "libonnxruntime.${ORT_VERSION}.dylib" "$stage/lib/libonnxruntime.dylib"
  cp "$omp_dir/libomp.dylib" "$stage/lib/libomp.dylib"
  chmod 755 "$stage/lib/libonnxruntime.${ORT_VERSION}.dylib" "$stage/lib/libomp.dylib"
  write_unix_wrappers "$stage" 0
  tar -czf "$DIST/rumi-$LABEL-$target.tar.gz" -C "$STAGE_PARENT" "rumi-$LABEL-$target"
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
  for f in "rumi-$LABEL-"*.tar.gz "rumi-$LABEL-"*.zip; do
    archives+=("$f")
  done
  if [ "${#archives[@]}" -gt 0 ]; then
    sha256sum "${archives[@]}" > SHA256SUMS.txt
    sha256sum -c SHA256SUMS.txt
  fi
)
