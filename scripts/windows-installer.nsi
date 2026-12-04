!include "MUI2.nsh"

Unicode true
Name "StadiaWave companion"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Wave Companion"
InstallDirRegKey HKCU "Software\WaveCompanion" "InstallDir"
RequestExecutionLevel user

!define MUI_ABORTWARNING
!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"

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

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayName" "StadiaWave companion"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayIcon" "$INSTDIR\${EXE_NAME},0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "Publisher" "StadiaWave"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\StadiaWave companion"
  CreateShortcut "$SMPROGRAMS\StadiaWave companion\StadiaWave companion.lnk" "$INSTDIR\${EXE_NAME}"
  CreateShortcut "$SMPROGRAMS\StadiaWave companion\Uninstall.lnk" "$INSTDIR\uninstall.exe"
  CreateShortcut "$DESKTOP\StadiaWave companion.lnk" "$INSTDIR\${EXE_NAME}"
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\StadiaWave companion.lnk"
  Delete "$SMPROGRAMS\StadiaWave companion\StadiaWave companion.lnk"
  Delete "$SMPROGRAMS\StadiaWave companion\Uninstall.lnk"
  RMDir "$SMPROGRAMS\StadiaWave companion"

  RMDir /r "$INSTDIR"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion"
  DeleteRegKey HKCU "Software\WaveCompanion"
SectionEnd
