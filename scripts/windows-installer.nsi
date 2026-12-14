!include "MUI2.nsh"

Unicode true
Name "Stadia Wave Companion"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Wave Companion"
InstallDirRegKey HKCU "Software\WaveCompanion" "InstallDir"
RequestExecutionLevel user
Var AppIcon

!define MUI_ABORTWARNING
!ifdef ICON_FILE
  !define MUI_ICON "${ICON_FILE}"
  !define MUI_UNICON "${ICON_FILE}"
!endif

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
  !cd "${SOURCE_DIR}"
  File /r "*"
  StrCpy $AppIcon "$INSTDIR\${EXE_NAME}"
  IfFileExists "$INSTDIR\nsh\icon.ico" 0 +2
  StrCpy $AppIcon "$INSTDIR\nsh\icon.ico"

  WriteRegStr HKCU "Software\WaveCompanion" "InstallDir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayName" "StadiaWave Companion"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayIcon" "$AppIcon,0"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "Publisher" "StadiaWave"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoModify" 1
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\StadiaWave Companion"
  CreateShortcut "$SMPROGRAMS\StadiaWave Companion\StadiaWave Companion.lnk" "$INSTDIR\${EXE_NAME}" "" "$AppIcon" 0
  CreateShortcut "$SMPROGRAMS\StadiaWave Companion\Uninstall.lnk" "$INSTDIR\uninstall.exe"
  CreateShortcut "$DESKTOP\StadiaWave Companion.lnk" "$INSTDIR\${EXE_NAME}" "" "$AppIcon" 0
SectionEnd

Section "Uninstall"
  Delete "$DESKTOP\StadiaWave Companion.lnk"
  Delete "$SMPROGRAMS\StadiaWave Companion\StadiaWave Companion.lnk"
  Delete "$SMPROGRAMS\StadiaWave Companion\Uninstall.lnk"
  RMDir "$SMPROGRAMS\StadiaWave Companion"

  RMDir /r "$INSTDIR"

  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\WaveCompanion"
  DeleteRegKey HKCU "Software\WaveCompanion"
SectionEnd
