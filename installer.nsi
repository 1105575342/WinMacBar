Unicode True
!include "MUI2.nsh"

Name "WinMacBar 1.1.1"
OutFile "dist/WinMacBar-Setup-x64.exe"
InstallDir "$LOCALAPPDATA\WinMacBar"
InstallDirRegKey HKCU "Software\WinMacBar" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\WinMacBar.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 WinMacBar"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

; Gracefully ask existing WinMacBar to close and wait up to 3s without blind taskkill /IM (P1-06)
!macro GracefulStopWinMacBar ID
  StrCpy $1 0
  retry_stop_${ID}:
  FindWindow $0 "WinMacBarTopClass" ""
  IntCmp $0 0 done_stop_${ID}
  SendMessage $0 0x0010 0 0 /TIMEOUT=1000
  Sleep 300
  IntOp $1 $1 + 1
  IntCmp $1 10 ask_user_${ID} retry_stop_${ID} ask_user_${ID}
  ask_user_${ID}:
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "检测到 WinMacBar 正在运行，请先右键右下角托盘退出后再点击「重试」。" IDRETRY retry_wait_${ID}
  Abort
  retry_wait_${ID}:
  StrCpy $1 0
  Goto retry_stop_${ID}
  done_stop_${ID}:
!macroend

Section "WinMacBar 主程序 (必需)" SecMain
  SectionIn RO
  !insertmacro GracefulStopWinMacBar install

  SetOutPath "$INSTDIR"
  File "target/x86_64-pc-windows-gnu/release/WinMacBar.exe"
  File "README.txt"

  WriteRegStr HKCU "Software\WinMacBar" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinMacBar" "DisplayName" "WinMacBar - macOS 风格顶部状态栏"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinMacBar" "DisplayVersion" "1.1.1"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinMacBar" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinMacBar" "Publisher" "WinMacBar"

  CreateDirectory "$SMPROGRAMS\WinMacBar"
  CreateShortcut "$SMPROGRAMS\WinMacBar\WinMacBar.lnk" "$INSTDIR\WinMacBar.exe"
  CreateShortcut "$SMPROGRAMS\WinMacBar\卸载 WinMacBar.lnk" "$INSTDIR\Uninstall.exe"
SectionEnd

Section "开机自动启动" SecAutoStart
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "WinMacBar" '"$INSTDIR\WinMacBar.exe"'
SectionEnd

Section "创建桌面快捷方式" SecDesktop
  CreateShortcut "$DESKTOP\WinMacBar.lnk" "$INSTDIR\WinMacBar.exe"
SectionEnd

Section "Uninstall"
  !insertmacro GracefulStopWinMacBar uninstall
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "WinMacBar"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WinMacBar"
  DeleteRegKey HKCU "Software\WinMacBar"

  Delete "$DESKTOP\WinMacBar.lnk"
  Delete "$SMPROGRAMS\WinMacBar\WinMacBar.lnk"
  Delete "$SMPROGRAMS\WinMacBar\卸载 WinMacBar.lnk"
  RMDir "$SMPROGRAMS\WinMacBar"

  Delete "$INSTDIR\WinMacBar.exe"
  Delete "$INSTDIR\README.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
