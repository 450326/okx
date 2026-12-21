Unicode True
!include "MUI2.nsh"
!include "x64.nsh"
!define APP "OKX Trading (Rust)"
!define STAGE "release\windows-x64"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\OKXTradingRust"
!define WEBVIEW "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
Name "${APP}"
OutFile "release\OKX-Trading-Setup-${VERSION}.exe"
InstallDir "$LOCALAPPDATA\Programs\OKX Trading Rust"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 32
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "OKX Trading Installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "OKX Trading contributors"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\okx-trading.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

!macro RequireClosed
  FindWindow $0 "OKX.Trading.Rust"
  StrCmp $0 0 +3
  MessageBox MB_OK|MB_ICONEXCLAMATION "请先从系统托盘退出 OKX Trading，再重试。" /SD IDOK
  Abort
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK "本程序需要 64 位 Windows。" /SD IDOK
    Abort
  ${EndIf}
  !insertmacro RequireClosed
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW}" "pv"
    ${If} $0 == ""
    ${OrIf} $0 == "0.0.0.0"
      MessageBox MB_YESNO "请先安装 Microsoft Edge WebView2 Runtime。现在打开微软下载页？" /SD IDNO IDNO +2
      ExecShell "open" "https://developer.microsoft.com/microsoft-edge/webview2/"
      Abort
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro RequireClosed
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  File "${STAGE}\okx-trading.exe"
  File "${STAGE}\WebView2Loader.dll"
  File "${STAGE}\backend.cjs"
  File "${STAGE}\node.exe"
  File "${STAGE}\NODE-LICENSE.txt"
  SetOutPath "$INSTDIR\frontend"
  File "${STAGE}\frontend\index.html"
  SetOutPath "$INSTDIR\frontend\assets"
  File "${STAGE}\frontend\assets\*.js"
  File "${STAGE}\frontend\assets\*.css"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$DESKTOP\${APP}.lnk" "$INSTDIR\okx-trading.exe"
  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\okx-trading.exe"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\okx-trading.exe"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\${APP}.lnk"
  Delete "$SMPROGRAMS\${APP}.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  Delete "$INSTDIR\frontend\assets\*.js"
  Delete "$INSTDIR\frontend\assets\*.css"
  RMDir "$INSTDIR\frontend\assets"
  Delete "$INSTDIR\frontend\index.html"
  RMDir "$INSTDIR\frontend"
  Delete "$INSTDIR\okx-trading.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\backend.cjs"
  Delete "$INSTDIR\node.exe"
  Delete "$INSTDIR\NODE-LICENSE.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
