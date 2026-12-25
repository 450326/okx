Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!define PRODUCT "OKX Native"
!define REGROOT "Software\Microsoft\Windows\CurrentVersion\Uninstall\OKXNative"
Name "OKX Native ${VERSION}"
OutFile "${DEST}\OKX-Native-${VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\OKX Native"
InstallDirRegKey HKCU "${REGROOT}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
VIProductVersion "${FILEVERSION}"
VIAddVersionKey "ProductName" "${PRODUCT}"
VIAddVersionKey "FileDescription" "OKX Native Setup"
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
  File "/oname=okx-native.exe" "${EXE}"
  ; /EXTRACT unpacks the same binary without registering a desktop installation.
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/EXTRACT" $1
  IfErrors install done
  install:
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortCut "$SMPROGRAMS\OKX Native.lnk" "$INSTDIR\okx-native.exe"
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
  Delete "$SMPROGRAMS\OKX Native.lnk"
  DeleteRegKey HKCU "${REGROOT}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
