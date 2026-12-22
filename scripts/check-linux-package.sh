#!/usr/bin/env bash
# check-linux-package.sh — Linux 分发包自检（CPUI + ort load-dynamic 版）。
#
# 背景：迁移到 CPUI 后不再依赖 libxdo / WebKitGTK / GTK3 / Soup；
# ONNX Runtime 改由 ort load-dynamic 运行时加载，不再作为 DT_NEEDED，
# 但仍随包置于 lib/libonnxruntime.so (+ .so.1 软链) 并保留 DT_RPATH=$ORIGIN/lib。
#
# 用法: scripts/check-linux-package.sh <stage 目录>   （含 4 个 bin 与 lib/）
set -euo pipefail
export LC_ALL=C

stage=$(cd "${1:?用法: $0 <stage 目录>}" && pwd -P)

# 由宿主发行版提供、不随包的系统基础库（CPUI 纯 CPU 渲染 + xcap + alsa + OpenMP）
allowed=(
  ld-linux-x86-64.so.2 ld-linux-aarch64.so.1 ld-linux-loongarch-lp64d.so.1
  libc.so.6 libm.so.6 libgcc_s.so.1 libstdc++.so.6 libgomp.so.1
  libpthread.so.0 libdl.so.2 librt.so.1
  libssl.so.3 libcrypto.so.3
  libasound.so.2 libgbm.so.1 libwayland-client.so.0 libxcb.so.1
  libxcb-randr.so.0 libpipewire-0.3.so.0 libdrm.so.2 libexpat.so.1
)
is_allowed() { local l; for l in "${allowed[@]}"; do [ "$l" = "$1" ] && return 0; done; return 1; }

status=0
fail() { echo "  ✗ $*"; status=1; }

# 随包 ONNX Runtime 完整性
if [ ! -f "$stage/lib/libonnxruntime.so" ]; then
  fail "缺少 $stage/lib/libonnxruntime.so"
fi
if [ ! -e "$stage/lib/libonnxruntime.so.1" ]; then
  fail "缺少 $stage/lib/libonnxruntime.so.1"
fi

for b in rumi-ui rumi-server rumi-capture rumi-translate-cli; do
  bin="$stage/$b"
  echo "[$b]"
  if [ ! -f "$bin" ]; then fail "缺少 $bin"; continue; fi
  info=$(objdump -p "$bin")

  # 1) 直接依赖：随包 或 允许清单
  for lib in $(awk '/^[[:space:]]*NEEDED/ {print $2}' <<<"$info"); do
    if [ -e "$stage/lib/$lib" ]; then continue; fi
    if is_allowed "$lib"; then continue; fi
    fail "$lib 既不在包内 lib/，也不在宿主允许清单"
  done

  # 2) DT_RPATH=$ORIGIN/lib
  if grep -E '^[[:space:]]*RPATH[[:space:]].*(\[|[[:space:]])[$]ORIGIN/lib(\]|$)' <<<"$info" | grep -q .; then
    echo "  RPATH \$ORIGIN/lib"
  else
    fail "缺 DT_RPATH \$ORIGIN/lib"
  fi

  # 3) 若与宿主架构一致，验证动态加载器真实解析
  loader=$(readelf -l "$bin" | awk '/Requesting program interpreter:/ {gsub(/\]/, "", $NF); print $NF}')
  if [ -n "$loader" ] && [ -x "$loader" ]; then
    out=$(LC_ALL=C "$loader" --list "$bin" 2>&1) || true
    abnormal=$({ grep -vE '^[[:space:]]*[^ ]+ => /[^ ]+ \(0x[0-9a-f]+\)$|^[[:space:]]*(linux-vdso\.so\.1|/[^ ]+ld-[^ ]*)? \(0x[0-9a-f]+\)$' <<<"$out" || true; } | tr '\n' ' ')
    if [ -n "$abnormal" ]; then
      fail "直接运行加载异常：$abnormal"
      sed 's/^/      | /' <<<"$out"
    else
      echo "  加载器解析通过"
    fi
  else
    echo "  跳过本机加载器解析（交叉目标解释器: $loader）"
  fi
done

if [ "$status" -ne 0 ]; then
  echo "分发包自检失败（见上）" >&2
else
  echo "分发包自检通过"
fi
exit "$status"
