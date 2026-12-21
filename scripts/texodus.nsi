Unicode true
!include "MUI2.nsh"
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\dev.texodus.editor"
Name "Texodus"
OutFile "..\target\dist\Texodus-${VERSION}-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Texodus"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Section "Texodus"
    SetOutPath "$INSTDIR"
    File /oname=Texodus.exe "..\target\release\texodus-native.exe"
    SetOutPath "$INSTDIR\notices"
    File "..\target\notices\*"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortcut "$SMPROGRAMS\Texodus.lnk" "$INSTDIR\Texodus.exe"
    WriteRegStr HKCU "${REGKEY}" "DisplayName" "Texodus"
    WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\Texodus.exe"
    WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
SectionEnd

Section "Uninstall"
    Delete "$SMPROGRAMS\Texodus.lnk"
    Delete "$INSTDIR\Texodus.exe"
    Delete "$INSTDIR\Uninstall.exe"
    Delete "$INSTDIR\notices\*"
    RMDir "$INSTDIR\notices"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${REGKEY}"
SectionEnd
