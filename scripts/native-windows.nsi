Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!define PRODUCT "OKX AI Agent"
!define REGROOT "Software\Microsoft\Windows\CurrentVersion\Uninstall\OKXNative"
Name "${PRODUCT} ${VERSION}"
OutFile "${DEST}\OKX-AI-Agent-${VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\OKX Native"
InstallDirRegKey HKCU "${REGROOT}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${FILEVERSION}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "OKX AI Agent Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "OKX Trading contributors"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\okx-native.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK "此安装程序需要 64 位 Windows。" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  SetOverwrite on
  ; In-app updates also work for a portable folder. Wait for the old app to
  ; release its executable, then replace it with a fully extracted file.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/OKXUPDATE" $1
  IfErrors normal
  IfFileExists "$INSTDIR\okx-native.exe" 0 updateFailed
  GetTempFileName $2 "$INSTDIR"
  ClearErrors
  File "/oname=$2" "${EXE}"
  IfErrors updateFailed
  GetTempFileName $3 "$INSTDIR"
  Delete "$3"
  StrCpy $4 150
  waitForClose:
    ClearErrors
    Rename "$INSTDIR\okx-native.exe" "$3"
    IfErrors 0 replace
    Sleep 200
    IntOp $4 $4 - 1
    IntCmp $4 0 updateFailed waitForClose waitForClose
  replace:
    ClearErrors
    Rename "$2" "$INSTDIR\okx-native.exe"
    IfErrors restore
    ClearErrors
    Exec '"$INSTDIR\okx-native.exe"'
    IfErrors 0 installed
    Delete "$INSTDIR\okx-native.exe"
  restore:
    Rename "$3" "$INSTDIR\okx-native.exe"
  updateFailed:
    Delete "$2"
    SetErrorLevel 2
    MessageBox MB_OK|MB_ICONSTOP "无法更新，请关闭程序后重试，并确认安装目录可写。"
    Quit
  installed:
    Delete "$3"
    ReadRegStr $4 HKCU "${REGROOT}" "InstallLocation"
    StrCmp $4 $INSTDIR 0 done
    ; An existing registered app also needs the renamed shortcut and uninstaller.
    Goto install
  normal:
  File "/oname=okx-native.exe" "${EXE}"
  ; /EXTRACT unpacks the same binary without registering a desktop installation.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/EXTRACT" $1
  IfErrors install done
  install:
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    ClearErrors
    CreateShortCut "$SMPROGRAMS\OKX AI Agent.lnk" "$INSTDIR\okx-native.exe"
    IfErrors +2
    Delete "$SMPROGRAMS\OKX Native.lnk"
    WriteRegStr HKCU "${REGROOT}" "DisplayName" "${PRODUCT}"
    WriteRegStr HKCU "${REGROOT}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${REGROOT}" "DisplayIcon" "$INSTDIR\okx-native.exe"
    WriteRegStr HKCU "${REGROOT}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${REGROOT}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKCU "${REGROOT}" "NoModify" 1
    WriteRegDWORD HKCU "${REGROOT}" "NoRepair" 1
  done:
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$INSTDIR\okx-native.exe"
  Delete "$SMPROGRAMS\OKX AI Agent.lnk"
  DeleteRegKey HKCU "${REGROOT}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
