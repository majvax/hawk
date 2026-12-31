; The app's installer, for whoever runs it alone: no administrator is asked for,
; so the app can update itself (app/rust/src/update.rs) without one either.
;
;   makensis -DVERSION=1.2.3 -DFROM=<the built app's folder> -DOUT=<file> installer.nsi
;
; /S asks nothing. /RESTART starts the app afterwards. It waits for one that's
; open to be closed, and leaves what was there if anything goes wrong.

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include LogicLib.nsh
!include FileFunc.nsh
!include MUI2.nsh

!define FOLDER "$LOCALAPPDATA\Programs\Hawk"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Hawk"

Name "Hawk"
OutFile "${OUT}"
BrandingText "Hawk ${VERSION}"

!define MUI_ICON "runner\resources\app_icon.ico"
!define MUI_UNICON "runner\resources\app_icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\hawk.exe"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Always that one, whatever /D says: all that's in it is replaced.
Function .onInit
  StrCpy $INSTDIR "${FOLDER}"
FunctionEnd

Function un.onInit
  StrCpy $INSTDIR "${FOLDER}"
FunctionEnd

; Windows lets nobody write to a program that runs.
!macro WaitUntilClosed
  StrCpy $1 0
  ${DoWhile} ${FileExists} "$INSTDIR\hawk.exe"
    ClearErrors
    FileOpen $0 "$INSTDIR\hawk.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    ${If} $1 >= 120 ; half a minute
      SetErrorLevel 3
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Hawk is still open. Close it, then try again." /SD IDCANCEL IDRETRY +2
      Abort "Hawk is still open"
      StrCpy $1 0
    ${EndIf}
    IntOp $1 $1 + 1
    Sleep 250
  ${Loop}
!macroend

Section
  !insertmacro WaitUntilClosed

  ; All of it beside what's there, which then only has to change its name.
  RMDir /r "$INSTDIR.new"
  SetOutPath "$INSTDIR.new"
  ClearErrors
  File /r "${FROM}\*"
  WriteUninstaller "$INSTDIR.new\uninstall.exe"
  ${If} ${Errors}
    SetOutPath "$TEMP"
    RMDir /r "$INSTDIR.new"
    SetErrorLevel 4
    Abort "Couldn't write Hawk's files"
  ${EndIf}
  SetOutPath "$TEMP" ; a folder that's in use can't be renamed

  RMDir /r "$INSTDIR.old"
  ClearErrors
  ${If} ${FileExists} "$INSTDIR\*"
    Rename "$INSTDIR" "$INSTDIR.old"
  ${EndIf}
  ${IfNot} ${Errors}
    Rename "$INSTDIR.new" "$INSTDIR"
    ${If} ${Errors}
      Rename "$INSTDIR.old" "$INSTDIR"
      SetErrors
    ${EndIf}
  ${EndIf}
  ${If} ${Errors}
    RMDir /r "$INSTDIR.new"
    SetErrorLevel 5
    Abort "Couldn't put Hawk in place"
  ${EndIf}
  RMDir /r "$INSTDIR.old"

  SetOutPath "$INSTDIR" ; where the shortcut starts it
  CreateShortcut "$SMPROGRAMS\Hawk.lnk" "$INSTDIR\hawk.exe"

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Hawk"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Hawk"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\hawk.exe"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1

  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RESTART" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\hawk.exe"'
  ${EndIf}
SectionEnd

; What the app keeps ($LOCALAPPDATA\Hawk) stays, so that installing it again
; needs no signing in.
Section "un.Hawk"
  !insertmacro WaitUntilClosed
  SetOutPath "$TEMP"
  RMDir /r "$INSTDIR"
  RMDir /r "$LOCALAPPDATA\Hawk\update"
  Delete "$SMPROGRAMS\Hawk.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
