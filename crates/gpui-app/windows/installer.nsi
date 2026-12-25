; GPUI 版 Windows 安装包（NSIS 3，Unicode）。由同目录的 installer.ps1 调用。
;
; 按用户安装，不需要管理员权限。安装目录、卸载项与 Tauri 版的安装包相同，可以直接覆盖
; 升级；主程序仍叫 Origami.exe，右键菜单、文件关联和 windows-extension/ 都按这个名字找它。
; 装在 %LOCALAPPDATA%\Programs 下的原因见 src-tauri/windows/installer-hooks.nsh。
;
; 必需的定义：/DVERSION=<x.y.z> /DEXE=<origami-gpui.exe 路径> /DOUT=<输出路径>

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!define ROOT "${__FILEDIR__}\..\..\.."
!define ICONS "${ROOT}\src-tauri\icons"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Origami"
!define CLASSES "Software\Classes"

Name "Origami"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Origami"
RequestExecutionLevel user
BrandingText "Origami ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Origami"
VIAddVersionKey "FileDescription" "Origami Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Origami"

!define MUI_ICON "${ICONS}\icon.ico"
!define MUI_UNICON "${ICONS}\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\Origami.exe"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; 按系统语言自动选择，都不匹配时用第一个。
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString MSG_RUNNING ${LANG_ENGLISH} "Origami is running. Close it, then click Retry."
LangString MSG_RUNNING ${LANG_SIMPCHINESE} "Origami 正在运行。请先关闭它，再点“重试”。"
LangString MSG_X64 ${LANG_ENGLISH} "Origami requires 64-bit Windows."
LangString MSG_X64 ${LANG_SIMPCHINESE} "Origami 需要 64 位 Windows。"

Var OldDir
Var OldKind

; 程序在运行时 exe 不能以写方式打开。静默安装时直接失败，不弹窗。
!macro WaitClosed DIR
  !define _WC ${__COUNTER__}
  retry_${_WC}:
  ${If} ${FileExists} "${DIR}\Origami.exe"
    ClearErrors
    FileOpen $0 "${DIR}\Origami.exe" a
    ${If} ${Errors}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(MSG_RUNNING)" /SD IDCANCEL IDRETRY retry_${_WC}
      SetErrorLevel 2
      Abort
    ${EndIf}
    FileClose $0
  ${EndIf}
  !undef _WC
!macroend

; 只登记到“打开方式”，不抢默认程序；设为默认由应用内的“文件关联”处理。
; ProgID 与 src-tauri/src/winassoc.rs 一致。
!macro RegisterExt EXT NAME ICON
  WriteRegStr HKCU "${CLASSES}\Origami.${EXT}" "" "${NAME}"
  WriteRegStr HKCU "${CLASSES}\Origami.${EXT}\DefaultIcon" "" '"${ICON}",0'
  WriteRegStr HKCU "${CLASSES}\Origami.${EXT}\shell\open\command" "" '"$INSTDIR\Origami.exe" "%1"'
  WriteRegStr HKCU "${CLASSES}\.${EXT}\OpenWithProgids" "Origami.${EXT}" ""
!macroend

!macro RegisterArchive EXT NAME
  !insertmacro RegisterExt "${EXT}" "Origami ${NAME} 压缩文件" "$INSTDIR\icons\filetypes\${EXT}.ico"
!macroend

!macro UnregisterExt EXT
  DeleteRegKey HKCU "${CLASSES}\Origami.${EXT}"
  DeleteRegValue HKCU "${CLASSES}\.${EXT}\OpenWithProgids" "Origami.${EXT}"
  ReadRegStr $0 HKCU "${CLASSES}\.${EXT}" ""
  ${If} $0 == "Origami.${EXT}"
    DeleteRegValue HKCU "${CLASSES}\.${EXT}" ""
  ${EndIf}
!macroend

; 应用内安装的经典右键菜单，键名见 src-tauri/src/winmenu.rs。
!macro RemoveCompressMenu TARGET
  DeleteRegKey HKCU "${CLASSES}\${TARGET}\shell\Origami1Zip"
  DeleteRegKey HKCU "${CLASSES}\${TARGET}\shell\Origami2Sevenz"
  DeleteRegKey HKCU "${CLASSES}\${TARGET}\shell\Origami3Ask"
!macroend

!macro RemoveExtractMenu EXT
  DeleteRegKey HKCU "${CLASSES}\SystemFileAssociations\.${EXT}\shell\Origami4ExtractSmart"
  DeleteRegKey HKCU "${CLASSES}\SystemFileAssociations\.${EXT}\shell\Origami6ExtractAsk"
!macroend

; SHCNE_ASSOCCHANGED：让资源管理器刷新图标和关联。
!macro NotifyShell
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(MSG_X64)" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}

  ; 已有安装的位置。Tauri 版写入的值带引号。
  ReadRegStr $OldDir HKCU "${UNINST_KEY}" "InstallLocation"
  ReadRegStr $OldKind HKCU "${UNINST_KEY}" "OrigamiInstaller"
  StrCpy $0 $OldDir 1
  ${If} $0 == '"'
    StrCpy $OldDir $OldDir -1 1
  ${EndIf}

  ; 没有用 /D 指定目录时沿用原位置；%LOCALAPPDATA%\Origami 除外（Win11 右键菜单不能用）。
  ${If} $OldDir != ""
  ${AndIf} $OldDir != "$LOCALAPPDATA\Origami"
  ${AndIf} $INSTDIR == "$LOCALAPPDATA\Programs\Origami"
    StrCpy $INSTDIR $OldDir
  ${EndIf}
FunctionEnd

Section "Origami"
  !insertmacro WaitClosed "$INSTDIR"

  ; 旧安装是 Tauri 版，或换了目录：先静默卸载旧的。`_?=` 让卸载程序就地运行并同步等待，
  ; 但它不会删除自身，随后手动清理。同目录升级 GPUI 版则直接覆盖，保留用户设置的关联。
  ${If} $OldDir != ""
  ${AndIf} ${FileExists} "$OldDir\uninstall.exe"
    ${If} $OldKind != "gpui"
    ${OrIf} $OldDir != $INSTDIR
      !insertmacro WaitClosed "$OldDir"
      ExecWait '"$OldDir\uninstall.exe" /S _?=$OldDir'
      Delete "$OldDir\uninstall.exe"
      RMDir "$OldDir\icons\filetypes"
      RMDir "$OldDir\icons"
      RMDir "$OldDir"
    ${EndIf}
  ${EndIf}

  SetOutPath "$INSTDIR"
  File "/oname=Origami.exe" "${EXE}"
  SetOutPath "$INSTDIR\icons\filetypes"
  File "${ICONS}\filetypes\*.ico"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Origami.lnk" "$INSTDIR\Origami.exe"

  !insertmacro RegisterArchive "zip" "ZIP"
  !insertmacro RegisterArchive "7z" "7Z"
  !insertmacro RegisterArchive "rar" "RAR"
  !insertmacro RegisterArchive "tar" "TAR"
  !insertmacro RegisterArchive "gz" "GZ"
  !insertmacro RegisterArchive "tgz" "TGZ"
  !insertmacro RegisterArchive "bz2" "BZ2"
  !insertmacro RegisterArchive "xz" "XZ"
  !insertmacro RegisterArchive "zst" "ZST"
  !insertmacro RegisterExt "001" "Origami 分卷压缩文件" "$INSTDIR\Origami.exe"
  !insertmacro RegisterExt "r00" "Origami RAR 分卷" "$INSTDIR\Origami.exe"
  !insertmacro RegisterExt "z01" "Origami ZIP 分卷" "$INSTDIR\Origami.exe"

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "Origami"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" '"$INSTDIR\Origami.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "vela"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST_KEY}" "OrigamiInstaller" "gpui"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" $0

  !insertmacro NotifyShell
SectionEnd

; 只删程序和注册表项；设置和密码（凭据管理器）保留。
Section "Uninstall"
  !insertmacro WaitClosed "$INSTDIR"

  Delete "$INSTDIR\Origami.exe"
  Delete "$INSTDIR\icons\filetypes\*.ico"
  RMDir "$INSTDIR\icons\filetypes"
  RMDir "$INSTDIR\icons"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Origami.lnk"

  !insertmacro UnregisterExt "zip"
  !insertmacro UnregisterExt "7z"
  !insertmacro UnregisterExt "rar"
  !insertmacro UnregisterExt "tar"
  !insertmacro UnregisterExt "gz"
  !insertmacro UnregisterExt "tgz"
  !insertmacro UnregisterExt "bz2"
  !insertmacro UnregisterExt "xz"
  !insertmacro UnregisterExt "zst"
  !insertmacro UnregisterExt "001"
  !insertmacro UnregisterExt "r00"
  !insertmacro UnregisterExt "z01"

  !insertmacro RemoveCompressMenu "*"
  !insertmacro RemoveCompressMenu "Directory"
  !insertmacro RemoveCompressMenu "Directory\Background"
  !insertmacro RemoveExtractMenu "zip"
  !insertmacro RemoveExtractMenu "7z"
  !insertmacro RemoveExtractMenu "rar"
  !insertmacro RemoveExtractMenu "tar"
  !insertmacro RemoveExtractMenu "gz"
  !insertmacro RemoveExtractMenu "tgz"
  !insertmacro RemoveExtractMenu "bz2"
  !insertmacro RemoveExtractMenu "tbz2"
  !insertmacro RemoveExtractMenu "xz"
  !insertmacro RemoveExtractMenu "txz"
  !insertmacro RemoveExtractMenu "zst"
  !insertmacro RemoveExtractMenu "tzst"
  !insertmacro RemoveExtractMenu "jar"
  !insertmacro RemoveExtractMenu "apk"
  !insertmacro RemoveExtractMenu "001"
  !insertmacro RemoveExtractMenu "r00"
  !insertmacro RemoveExtractMenu "z01"

  DeleteRegKey HKCU "${UNINST_KEY}"
  !insertmacro NotifyShell
SectionEnd
