#!/bin/sh
# 把 GPUI 版打包成 Origami.app（仅 macOS，当前机器的架构）。
#
# 用法：crates/gpui-app/macos/bundle.sh [--finder]
#   --finder  同时编译并嵌入 FinderSync 扩展（finder-extension/build.sh）；需要先运行
#             scripts/setup_local_signing.sh 建好签名身份，macOS 不加载 ad-hoc 签名的扩展。
#
# 环境变量 ORIGAMI_SIGN_ID 可指定签名身份，默认 "Origami Local Signing"；
# 找不到该身份时退回 ad-hoc 签名。
#
# 产物：crates/gpui-app/target/release/bundle/Origami.app
# 标识符与 Tauri 版相同（dev.vela.origami），文件关联、深链和已存密码都按它识别。
set -eu

FINDER=0
case "${1:-}" in
  "") ;;
  --finder) FINDER=1 ;;
  *) echo "未知参数：$1" >&2; exit 2 ;;
esac

[ "$(uname)" = Darwin ] || { echo "只能在 macOS 上运行" >&2; exit 1; }

CRATE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$CRATE/../.." && pwd)"
TARGET="${CARGO_TARGET_DIR:-$CRATE/target}"
APP="$TARGET/release/bundle/Origami.app"
SIGN_ID="${ORIGAMI_SIGN_ID:-Origami Local Signing}"
export MACOSX_DEPLOYMENT_TARGET=12.0

echo "==> 编译"
cargo build --release --locked --manifest-path "$CRATE/Cargo.toml"

echo "==> 组装 $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET/release/origami-gpui" "$APP/Contents/MacOS/Origami"
cp "$ROOT/src-tauri/icons/icon.icns" "$ROOT"/src-tauri/icons/filetypes/*.icns "$APP/Contents/Resources/"
python3 "$CRATE/macos/info_plist.py" "$ROOT" "$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"

if security find-identity -v -p codesigning | grep -qF "$SIGN_ID"; then
  HAS_ID=1
else
  HAS_ID=0
fi

if [ "$FINDER" = 1 ]; then
  if [ "$HAS_ID" = 0 ]; then
    echo "没有签名身份「$SIGN_ID」，先运行 scripts/setup_local_signing.sh" >&2
    exit 1
  fi
  # 该脚本会连同主应用一起签名。
  sh "$ROOT/finder-extension/build.sh" "$APP" "$SIGN_ID"
else
  if [ "$HAS_ID" = 0 ]; then
    echo "==> 没有签名身份「$SIGN_ID」，使用 ad-hoc 签名（每次重新编译后，钥匙串会重新询问授权）"
    SIGN_ID="-"
  fi
  codesign --force --sign "$SIGN_ID" "$APP"
  codesign --verify --strict "$APP"
fi

echo "==> 完成：$APP"
