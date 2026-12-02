!include "MUI2.nsh"

Unicode true
Name "Wave Companion"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Wave Companion"
InstallDirRegKey HKCU "Software\WaveCompanion" "InstallDir"
RequestExecutionLevel user

!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE_NAME}"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

Section "Wave Companion" SecMain
  SetOutPath "$INSTDIR"
  File /r "${SOURCE_DIR}\*.*"

  WriteRegStr HKCU "Software\WaveCompanion" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayName" "Wave Companion"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "Publisher" "StadiaWave"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\Wave Companion"
  CreateShortcut "$SMPROGRAMS\Wave Companion\Wave Companion.lnk" "$INSTDIR\${EXE_NAME}"
  CreateShortcut "$SMPROGRAMS\Wave Companion\Uninstall.lnk" "$INSTDIR\uninstall.exe"
  CreateShortcut "$DESKTOP\Wave Companion.lnk" "$INSTDIR\${EXE_NAME}"
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\Wave Companion.lnk"
  Delete "$SMPROGRAMS\Wave Companion\Wave Companion.lnk"
  Delete "$SMPROGRAMS\Wave Companion\Uninstall.lnk"
  RMDir "$SMPROGRAMS\Wave Companion"

  RMDir /r "$INSTDIR"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion"
  DeleteRegKey HKCU "Software\WaveCompanion"
SectionEnd
