; Installs for the current user only, so no administrator is needed and the
; program can update itself. Built by build.ps1, which passes VERSION, EXE
; and OUT.
;
; /S /UPDATE is how a running Mistilteinn installs its successor: it leaves by
; itself, and is started again afterwards whether or not this went well.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh

; Changed only to try the installer out beside the real one.
!ifndef NAME
  !define NAME "Mistilteinn"
!endif
!ifndef BAR_TITLE
  !define BAR_TITLE ""
!endif
!define BAR_CLASS "MistilteinnBar"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
RequestExecutionLevel user
BrandingText " "
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "${NAME}"
VIAddVersionKey FileDescription "${NAME} Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "kurone-hinamori"

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${NSISDIR}\Contrib\Graphics\Wizard\nsis3-metro.bmp"
!define MUI_FINISHPAGE_RUN "$INSTDIR\mistilteinn.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Japanese"

Var Updating

; Ask every bar to leave. It brings back the windows it has hidden as it goes.
!macro CloseBars
  StrCpy $1 0
  ${Do}
    FindWindow $0 "${BAR_CLASS}" "${BAR_TITLE}"
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    SendMessage $0 ${WM_CLOSE} 0 0 /TIMEOUT=2000
    Sleep 200
    IntOp $1 $1 + 1
  ${LoopUntil} $1 > 25
!macroend

; Wait until the program file can be written, which it cannot while running.
; Leaves 1 in $2 if that never came.
!macro WaitForExe
  StrCpy $1 0
  ${Do}
    StrCpy $2 0
    ${IfNot} ${FileExists} "$INSTDIR\mistilteinn.exe"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    FileOpen $0 "$INSTDIR\mistilteinn.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    StrCpy $2 1
    Sleep 200
    IntOp $1 $1 + 1
  ${LoopUntil} $1 > 50
!macroend

Function .onInit
  StrCpy $Updating 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Updating 1
  ${EndIf}
FunctionEnd

Section
  ${If} $Updating = 0
    !insertmacro CloseBars
  ${EndIf}
  !insertmacro WaitForExe
  ${If} $2 = 1
    ${If} $Updating = 1
      Exec '"$INSTDIR\mistilteinn.exe"'
    ${EndIf}
    MessageBox MB_OK|MB_ICONEXCLAMATION "${NAME} を終了してから、もう一度実行してください。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}

  SetOutPath "$INSTDIR"
  File "/oname=mistilteinn.exe" "${EXE}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\mistilteinn.exe"

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\mistilteinn.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "kurone-hinamori"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  ${If} $Updating = 1
    Exec '"$INSTDIR\mistilteinn.exe"'
  ${EndIf}
SectionEnd

Section Uninstall
  !insertmacro CloseBars
  !insertmacro WaitForExe
  ${If} $2 = 1
    MessageBox MB_OK|MB_ICONEXCLAMATION "${NAME} を終了してから、もう一度実行してください。" /SD IDOK
    SetErrorLevel 2
    Abort
  ${EndIf}
  Delete "$INSTDIR\mistilteinn.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  ; Only our own files: the retired engine was installed to this folder.
  Delete "$LOCALAPPDATA\${NAME}\settings-*.json"
  Delete "$LOCALAPPDATA\${NAME}\hidden-*.json"
  Delete "$LOCALAPPDATA\${NAME}\update\*.*"
  RMDir "$LOCALAPPDATA\${NAME}\update"
  RMDir "$LOCALAPPDATA\${NAME}"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
SectionEnd
