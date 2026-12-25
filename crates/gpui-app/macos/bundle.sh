#!/bin/sh
# 把 GPUI 版打包成 Origami.app（仅 macOS，默认只编译当前机器的架构）。
#
# 用法：crates/gpui-app/macos/bundle.sh [--universal] [--dmg] [--finder]
#   --universal  编译 Apple Silicon + Intel 通用二进制；需要两个架构的 Rust 目标：
#                rustup target add aarch64-apple-darwin x86_64-apple-darwin
#   --dmg     再生成 dmg 安装镜像（发布流程用 --universal --dmg）
#   --finder  同时编译并嵌入 FinderSync 扩展（finder-extension/build.sh）；需要先运行
#             scripts/setup_local_signing.sh 建好签名身份，macOS 不加载 ad-hoc 签名的扩展。
#
# 环境变量 ORIGAMI_SIGN_ID 可指定签名身份，默认 "Origami Local Signing"；
# 找不到该身份时退回 ad-hoc 签名。
#
# 产物：crates/gpui-app/target/release/bundle/Origami.app
#       crates/gpui-app/target/release/bundle/Origami_<版本>_<架构>.dmg
# 标识符与 Tauri 版相同（dev.vela.origami），文件关联、深链和已存密码都按它识别。
set -eu

FINDER=0
UNIVERSAL=0
DMG=0
for arg in "$@"; do
  case "$arg" in
    --finder) FINDER=1 ;;
    --universal) UNIVERSAL=1 ;;
    --dmg) DMG=1 ;;
    *) echo "未知参数：$arg" >&2; exit 2 ;;
  esac
done

[ "$(uname)" = Darwin ] || { echo "只能在 macOS 上运行" >&2; exit 1; }

CRATE="$(cd "$(dirname "$0")/.." && pwd)"
ROOT="$(cd "$CRATE/../.." && pwd)"
TARGET="${CARGO_TARGET_DIR:-$CRATE/target}"
APP="$TARGET/release/bundle/Origami.app"
SIGN_ID="${ORIGAMI_SIGN_ID:-Origami Local Signing}"
export MACOSX_DEPLOYMENT_TARGET=12.0

echo "==> 编译"
if [ "$UNIVERSAL" = 1 ]; then
  cargo build --release --locked --manifest-path "$CRATE/Cargo.toml" \
    --target aarch64-apple-darwin --target x86_64-apple-darwin
else
  cargo build --release --locked --manifest-path "$CRATE/Cargo.toml"
fi

echo "==> 组装 $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
if [ "$UNIVERSAL" = 1 ]; then
  ARCH=universal
  lipo -create -output "$APP/Contents/MacOS/Origami" \
    "$TARGET/aarch64-apple-darwin/release/origami-gpui" \
    "$TARGET/x86_64-apple-darwin/release/origami-gpui"
else
  case "$(uname -m)" in arm64) ARCH=aarch64 ;; *) ARCH=x64 ;; esac
  cp "$TARGET/release/origami-gpui" "$APP/Contents/MacOS/Origami"
fi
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

if [ "$DMG" = 1 ]; then
  VERSION="$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")"
  OUT="$TARGET/release/bundle/Origami_${VERSION}_${ARCH}.dmg"
  STAGE="$(mktemp -d)"
  trap 'rm -rf "$STAGE"' EXIT
  ditto "$APP" "$STAGE/Origami.app"
  ln -s /Applications "$STAGE/Applications"
  echo "==> 生成 $OUT"
  # hdiutil 偶尔报 Resource busy，重试几次。
  n=0
  until hdiutil create -quiet -ov -volname Origami -fs HFS+ -format UDZO -srcfolder "$STAGE" "$OUT"; do
    n=$((n + 1))
    [ "$n" -lt 3 ] || { echo "生成 dmg 失败" >&2; exit 1; }
    sleep 3
  done
  hdiutil verify -quiet "$OUT"
  echo "==> 完成：$OUT"
fi
