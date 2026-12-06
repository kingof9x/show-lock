; Show-Lock-Setup.exe: a normal Windows installer for Show Lock.
; Built by the Windows job in .github/workflows/build.yml (makensis), around the exe it
; just built. Build it by hand with:
;   makensis -DAPPEXE=<path to show-lock.exe> -DVERSION=1.2.3 packaging\windows\installer.nsi
;
; What it does, like any ordinary Windows app:
;   - installs for the current user, no admin prompt, into
;     %LOCALAPPDATA%\Programs\Show Lock (the per-user "Program Files")
;   - Start menu shortcut, and a desktop shortcut only if the box is ticked
;   - an entry in Settings > Apps > Installed apps (name, icon, version, size, Uninstall)
;   - installing again (a newer version) closes the running app and replaces it in place
;   - settings stay in %APPDATA%\show-lock (kept on uninstall unless you say otherwise)
;   - /S /RUN (used by Show Lock's "Install update"): no pages, then start the new version

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef OUTFILE
  !define OUTFILE "Show-Lock-Setup.exe"
!endif
!ifndef SRC
  !define SRC "..\.."
!endif
!ifndef VERSION
  !define VERSION "0.0.0"
!endif
!ifndef APPEXE
  !error "Pass -DAPPEXE=<path to the built show-lock.exe>"
!endif

!define APPNAME "Show Lock"
!define PUBLISHER "kingof9x"
!define EXENAME "Show Lock.exe"
!define UNINSTNAME "Uninstall Show Lock.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ShowLock"
; Where "Start Show Lock when I sign in" lives (the app writes it from its settings).
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APPNAME}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\${APPNAME}"
InstallDirRegKey HKCU "${UNINSTKEY}" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails nevershow
ShowUninstDetails nevershow
BrandingText "${APPNAME} ${VERSION}"
SetCompressor /SOLID lzma

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "CompanyName" "${PUBLISHER}"
VIAddVersionKey "FileDescription" "${APPNAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "${PUBLISHER}"

!define MUI_ICON "${SRC}\packaging\windows\show-lock.ico"
!define MUI_UNICON "${SRC}\packaging\windows\show-lock.ico"
!define MUI_ABORTWARNING

!define MUI_WELCOMEPAGE_TITLE "Install ${APPNAME} ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Locks this laptop's screen while the other displays keep playing.$\r$\n$\r$\nThis takes a few seconds. If ${APPNAME} is running, it is closed first; your password and settings are kept.$\r$\n$\r$\nClick Next to continue."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES

!define MUI_FINISHPAGE_TITLE "${APPNAME} is installed"
!define MUI_FINISHPAGE_TEXT "Find it in the Start menu. It runs in the system tray, by the clock."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXENAME}"
!define MUI_FINISHPAGE_RUN_TEXT "Open ${APPNAME}"
; The "show readme" box is the usual NSIS way to offer an optional extra step.
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Add a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function DesktopShortcut
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0
FunctionEnd

!macro CloseApp
  ; Every Show Lock process: the tray app, the settings window, the camera watcher.
  ; (The lock screen can't be up: nobody could click through this installer then.)
  nsExec::Exec 'taskkill /F /IM "${EXENAME}"'
  Pop $0
  ; A copy run straight from the build (not installed) is called show-lock.exe.
  nsExec::Exec 'taskkill /F /IM show-lock.exe'
  Pop $0
  Sleep 500
!macroend

Section "Install"
  !insertmacro CloseApp
  SetOutPath "$INSTDIR"
  File "/oname=${EXENAME}" "${APPEXE}"
  WriteUninstaller "$INSTDIR\${UNINSTNAME}"

  CreateShortcut "$SMPROGRAMS\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0

  ; "Start when I sign in" was on for an older copy somewhere else: point it at this one.
  ; (The app also does this itself whenever it starts.)
  ReadRegStr $0 HKCU "${RUNKEY}" "${APPNAME}"
  ${If} $0 != ""
    WriteRegStr HKCU "${RUNKEY}" "${APPNAME}" '"$INSTDIR\${EXENAME}" --autostart'
  ${EndIf}

  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${EXENAME},0"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\${UNINSTNAME}"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTNAME}" /S'
  WriteRegStr HKCU "${UNINSTKEY}" "URLInfoAbout" "https://github.com/kingof9x/show-lock"
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"

  ; Show Lock's own updater runs this silently (/S /RUN): start the new version afterwards.
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/RUN" $R1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\${EXENAME}"'
  ${EndIf}
SectionEnd

Section "Uninstall"
  !insertmacro CloseApp
  Delete "$INSTDIR\${EXENAME}"
  Delete "$INSTDIR\${UNINSTNAME}"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\${APPNAME}.lnk"
  Delete "$DESKTOP\${APPNAME}.lnk"
  DeleteRegValue HKCU "${RUNKEY}" "${APPNAME}"
  DeleteRegKey HKCU "${UNINSTKEY}"
  ${IfNot} ${Silent}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete your ${APPNAME} settings (the password, the shortcut and the walk-away lock's downloaded detection model)?$\r$\n$\r$\nChoose No to keep them for a later install." IDNO +2
    RMDir /r "$APPDATA\show-lock"
  ${EndIf}
SectionEnd
