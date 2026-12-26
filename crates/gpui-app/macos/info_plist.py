#!/usr/bin/env python3
"""生成 Origami.app 的 Info.plist。

以同目录的 Info.plist（URL scheme、文档类型和图标）为底，补上基础键；版本号取自 ../Cargo.toml。

用法：info_plist.py <输出路径>
"""
import pathlib
import plistlib
import re
import sys

here = pathlib.Path(__file__).resolve().parent
info = plistlib.loads((here / "Info.plist").read_bytes())
# macOS 自带的 python3 没有 tomllib；[package] 的 version 是文件里第一个顶格的 version。
manifest = (here.parent / "Cargo.toml").read_text(encoding="utf-8")
version = re.search(r'^version = "([^"]+)"', manifest, re.M).group(1)

info.update(
    CFBundleDevelopmentRegion="en",
    # 没有 .lproj 目录，靠这个键让系统菜单、文件选择框等跟随中文系统。
    CFBundleLocalizations=["en", "zh-Hans"],
    CFBundleName="Origami",
    CFBundleDisplayName="Origami",
    CFBundleExecutable="Origami",
    CFBundleIdentifier="dev.vela.origami",
    CFBundleInfoDictionaryVersion="6.0",
    CFBundlePackageType="APPL",
    CFBundleShortVersionString=version,
    CFBundleVersion=version,
    CFBundleIconFile="icon.icns",
    LSApplicationCategoryType="public.app-category.utilities",
    # GPUI 的着色器以 macOS 12 为下限。
    LSMinimumSystemVersion="12.0",
    NSHighResolutionCapable=True,
)

pathlib.Path(sys.argv[1]).write_bytes(plistlib.dumps(info))
