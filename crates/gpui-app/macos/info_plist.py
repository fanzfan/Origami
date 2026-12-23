#!/usr/bin/env python3
"""生成 GPUI 版 Origami.app 的 Info.plist。

URL scheme、各格式的文档类型和图标直接取自 src-tauri/Info.plist，版本号、标识符、分卷扩展名
取自 tauri.conf.json，与 Tauri 版只维护一份；这里只补 tauri-bundler 会自动填的基础键。

用法：info_plist.py <仓库根目录> <输出路径>
"""
import json
import pathlib
import plistlib
import sys

root, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
conf = json.loads((root / "src-tauri/tauri.conf.json").read_text(encoding="utf-8"))
info = plistlib.loads((root / "src-tauri/Info.plist").read_bytes())

info.update(
    CFBundleDevelopmentRegion="en",
    # 没有 .lproj 目录，靠这个键让系统菜单、文件选择框等跟随中文系统。
    CFBundleLocalizations=["en", "zh-Hans"],
    CFBundleName=conf["productName"],
    CFBundleDisplayName=conf["productName"],
    CFBundleExecutable=conf["mainBinaryName"],
    CFBundleIdentifier=conf["identifier"],
    CFBundleInfoDictionaryVersion="6.0",
    CFBundlePackageType="APPL",
    CFBundleShortVersionString=conf["version"],
    CFBundleVersion=conf["version"],
    CFBundleIconFile="icon.icns",
    LSApplicationCategoryType="public.app-category.utilities",
    # GPUI 的着色器以 macOS 12 为下限。
    LSMinimumSystemVersion="12.0",
    NSHighResolutionCapable=True,
)

# src-tauri/Info.plist 已逐个声明各压缩格式；只在 tauri.conf.json 里的（分卷首卷）在这里补上。
types = info["CFBundleDocumentTypes"]
known = {ext for t in types for ext in t.get("CFBundleTypeExtensions", [])}
for assoc in conf["bundle"]["fileAssociations"]:
    exts = [e for e in assoc["ext"] if e not in known]
    if exts:
        types.append(
            {
                "CFBundleTypeName": assoc["description"],
                "CFBundleTypeRole": assoc["role"],
                "CFBundleTypeExtensions": exts,
            }
        )

out.write_bytes(plistlib.dumps(info))
