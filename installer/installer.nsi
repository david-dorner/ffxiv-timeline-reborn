; Installer for FFXIV Timeline.
;
; Per-user install that needs no administrator rights: the files go to
; %LOCALAPPDATA%\FFXIV Timeline and the uninstall entry to HKCU. The same
; installer is used for the first install, an upgrade done by hand and an
; update started by the application.
;
; Command line flags (case-insensitive):
;   /S              silent: no windows at all (NSIS standard)
;   /P              passive: progress window only, no questions
;   /UPDATE         the app is updating itself: implies /P, keeps shortcuts
;                   and settings, does not ask about the previous installation
;   /R              start the application again when the install succeeded
;                   (only with /S or /P; the interactive finish page has a
;                   checkbox for it)
;   /ARGS <args>    arguments handed to the application started by /R
;   /NS             do not create the shortcuts (silent and passive installs)
;   /D=<dir>        install directory; must be the last argument, no quotes
;
; The uninstaller understands /S, /P, /UPDATE and /DELETEAPPDATA (delete the
; settings and timelines without asking).
;
; build.ps1 writes build\defines.nsh with the values that change from build to
; build (version, paths, copyright, architecture) and compiles this script.
;
; Two builds come out of this script: ARCH "x64" and ARCH "arm64". The x64
; installer also runs on Windows on ARM (it installs the x64 build, which runs
; under emulation); the arm64 installer refuses to run anywhere but on an ARM64
; Windows. Both are 32-bit x86 installer stubs, which every Windows runs.

Unicode true
ManifestDPIAware true
; Per-monitor DPI awareness for Windows 10 1607 and later
ManifestDPIAwareness PerMonitorV2
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "build\defines.nsh"

!ifndef VERSION | VERSIONWITHBUILD | MAINBINARYSRCPATH | OUTFILE | INSTALLERICON | COPYRIGHT | ESTIMATEDSIZE | ARCH
  !error "build\defines.nsh must define VERSION, VERSIONWITHBUILD, MAINBINARYSRCPATH, OUTFILE, INSTALLERICON, COPYRIGHT, ESTIMATEDSIZE and ARCH; run build.ps1"
!endif
!if "${ARCH}" != "x64"
  !if "${ARCH}" != "arm64"
    !error "ARCH must be x64 or arm64, not ${ARCH}"
  !endif
!endif

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include WordFunc.nsh
!include x64.nsh
!include nsDialogs.nsh
!include "Win\RestartManager.nsh"

!insertmacro GetParameters
!insertmacro GetOptions
!insertmacro GetParent
!insertmacro VersionCompare
!insertmacro un.GetParameters
!insertmacro un.GetOptions

; The names below are the ones the previous (Tauri) release used, so that an
; installation of it is upgraded in place: same folder, same uninstall entry.
!define MANUFACTURER "FFXIV Timeline"
!define PRODUCTNAME "FFXIV Timeline"
; The name users see (installer, messages, shortcuts, Apps & features). PRODUCTNAME
; stays the folder and registry key name so existing installations upgrade in place.
!define DISPLAYNAME "FFXIV Timeline Reborn"
!define BUNDLEID "app.ffxivtimeline"
!define MAINBINARYNAME "ffxiv-timeline"
!define HOMEPAGE "https://github.com/david-dorner/ffxiv-timeline-reborn"
!define WINDOWSUNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define UNINSTKEY "${WINDOWSUNINSTKEY}\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"

; Shown to NSIS as the default install directory only so that the directory
; page appends the product folder name to a folder the user browses to;
; .onInit picks the real default.
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"

Name "${DISPLAYNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${DISPLAYNAME}"
VIAddVersionKey "FileDescription" "${DISPLAYNAME} installer"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Command line without the executable path
Var InstallerArgs

; 1 when the flag was passed
Var PassiveMode    ; /P (also set by /UPDATE)
Var UpdateMode     ; /UPDATE
Var NoShortcutMode ; /NS

; Install directory given with /D=, empty if there is none
Var CmdLineInstallDir

; Install directory and main binary of a previous installation, from the registry
Var PreviousInstallDir
Var OldMainBinaryName

; Version of a previous installation, and how ${VERSION} compares to it:
; 0 equal, 1 upgrading, -1 downgrading
Var ExistingVersion
Var VersionCompareResult

; Restart manager session used to close a running application
Var RestartManagerSession

; ---------------------------------------------------------------------------
; Installer pages

!define MUI_ICON "${INSTALLERICON}"
!define MUI_UNICON "${INSTALLERICON}"

!define MUI_ABORTWARNING

; 1. Welcome
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME

; 2. Reinstall: only when a previous installation was found
!include "reinstall.nsh"
Page custom PageReinstall PageLeaveReinstall

; 3. Install directory
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_DIRECTORY

; 4. Files
!insertmacro MUI_PAGE_INSTFILES

; 5. Finish. The "readme" checkbox is the optional desktop shortcut.
!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcut
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_FINISH

; Uninstaller pages
!include "uninstall-confirm.nsh"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

LangString deleteAppData ${LANG_ENGLISH} "Delete the application data"

; ---------------------------------------------------------------------------
; Closing a running application

; Looks for processes that have the executable open (any session) and closes
; them through the restart manager, after asking unless the install is
; passive or silent. Aborts the install when the application cannot be closed.
!macro CheckIfAppIsRunning executablePath
  !define UniqueID ${__LINE__}

  ; In an update the application that started it may still be exiting: wait
  ; (at most 10 seconds) until the executable can be written.
  ${If} $UpdateMode = 1
  ${AndIf} ${FileExists} "${executablePath}"
    StrCpy $0 0
    wait_loop_${UniqueID}:
      ClearErrors
      FileOpen $1 "${executablePath}" a
      ${IfNot} ${Errors}
        FileClose $1
        Goto wait_done_${UniqueID}
      ${EndIf}
      IntOp $0 $0 + 1
      ${If} $0 < 20
        Sleep 500
        Goto wait_loop_${UniqueID}
      ${EndIf}
    wait_done_${UniqueID}:
  ${EndIf}

  !insertmacro RestartManager_StartSession $RestartManagerSession
  ${If} $RestartManagerSession != ""
    ; The results of the restart manager calls stay in the registers: the
    ; System plugin can only write its output to one of them.
    !insertmacro RestartManager_RegisterFile $RestartManagerSession "${executablePath}"
    ${If} $0 = 0
      System::Call 'RSTRTMGR::RmGetList(p $RestartManagerSession, *i .r1, *i .r2, p 0, *i .r3) i .r0'
      ; ERROR_MORE_DATA (234): some process uses the file
      ${If} $0 = 234
        ; An application running with higher rights cannot be closed from here
        IntOp $0 $3 & ${RmRebootReasonPermissionDenied}
        ${If} $0 <> 0
          Goto kill_failed_${UniqueID}
        ${EndIf}
        IfSilent kill_${UniqueID} 0
        ${IfThen} $PassiveMode != 1 ${|} MessageBox MB_OKCANCEL "${DISPLAYNAME} is running. Click OK to close it, or Cancel to stop." IDOK kill_${UniqueID} IDCANCEL cancel_${UniqueID} ${|}
        kill_${UniqueID}:
          System::Call 'RSTRTMGR::RmShutdown(p $RestartManagerSession, i ${RmForceShutdown}, p 0) i .r0'
          ${If} $0 = 0
            Goto app_check_done_${UniqueID}
          ${EndIf}
        kill_failed_${UniqueID}:
          !insertmacro RestartManager_EndSession $RestartManagerSession
          IfSilent +2 0
          Abort "${DISPLAYNAME} could not be closed. Close it and run the installer again."
          Abort
        cancel_${UniqueID}:
          !insertmacro RestartManager_EndSession $RestartManagerSession
          Abort "${DISPLAYNAME} is running. Close it and run the installer again."
        app_check_done_${UniqueID}:
      ${EndIf}
    ${EndIf}
    !insertmacro RestartManager_EndSession $RestartManagerSession
  ${EndIf}

  !undef UniqueID
!macroend

; ---------------------------------------------------------------------------
; Install

Function .onInit
!if "${ARCH}" == "arm64"
  ; IsWow64Process2 reports the machine the Windows runs on, whatever the
  ; architecture of this (32-bit x86) installer process. 0xAA64 is ARM64.
  StrCpy $2 0
  System::Call 'kernel32::GetCurrentProcess()p.r0'
  System::Call 'kernel32::IsWow64Process2(p r0, *i .r1, *i .r2)i .r3'
  ${If} $2 != 43620
    MessageBox MB_ICONSTOP|MB_OK "This installer is for Windows PCs with an ARM64 processor.$\r$\nDownload the x64 installer instead." /SD IDOK
    Abort
  ${EndIf}
!else
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "${DISPLAYNAME} needs a 64-bit version of Windows."
    Abort
  ${EndIf}
!endif

  ${GetParameters} $InstallerArgs
  ${GetOptions} $InstallerArgs "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${GetOptions} $InstallerArgs "/NS" $NoShortcutMode
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}
  ${GetOptions} $InstallerArgs "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
    StrCpy $PassiveMode 1
  ${EndIf}

  SetShellVarContext current
  SetRegView 64

  ; Read before any uninstall of the previous version removes the key
  ReadRegStr $OldMainBinaryName HKCU "${UNINSTKEY}" "MainBinaryName"

  ${If} $INSTDIR != "${PLACEHOLDER_INSTALL_DIR}"
    ; /D= was given, it wins over the previous location
    StrCpy $CmdLineInstallDir $INSTDIR
    Return
  ${EndIf}
  StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"
  Call RestorePreviousInstallLocation
FunctionEnd

Section Install
  SetOutPath $INSTDIR

  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe"

  File "${MAINBINARYSRCPATH}"

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; The install directory, for the next installation
  WriteRegStr HKCU "${MANUPRODUCTKEY}" "" $INSTDIR

  ; A previous release may have used another name for the main binary
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}
  WriteRegStr HKCU "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"

  ; Entry in "Apps & features"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${DISPLAYNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" ${ESTIMATEDSIZE}
  WriteRegStr HKCU "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
  WriteRegStr HKCU "${UNINSTKEY}" "URLUpdateInfo" "${HOMEPAGE}/releases"
  WriteRegStr HKCU "${UNINSTKEY}" "HelpLink" "${HOMEPAGE}"

  Call CreateOrUpdateStartMenuShortcut

  ; Silent and passive installs skip the finish page that offers the desktop shortcut
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call CreateOrUpdateDesktopShortcut
  ${EndIf}

  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

; Arguments after /ARGS, handed to the application started by /R
Var LaunchArgs

Function .onInstSuccess
  ; The interactive finish page has its own checkbox for starting the app
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetParameters} $InstallerArgs
    ${GetOptions} $InstallerArgs "/R" $LaunchArgs
    ${IfNot} ${Errors}
      ${GetOptions} $InstallerArgs "/ARGS" $LaunchArgs
      SetOutPath $INSTDIR
      Exec '"$INSTDIR\${MAINBINARYNAME}.exe" $LaunchArgs'
    ${EndIf}
  ${EndIf}
FunctionEnd

Function RunMainBinary
  SetOutPath $INSTDIR
  Exec '"$INSTDIR\${MAINBINARYNAME}.exe"'
FunctionEnd

; The shortcuts are left alone by an update, and by /NS
Function CreateOrUpdateStartMenuShortcut
  ; A previous release may have used another main binary: retarget its shortcut
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
  ${AndIf} ${FileExists} "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Return
  ${EndIf}
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  CreateShortcut "$SMPROGRAMS\${DISPLAYNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
FunctionEnd

Function CreateOrUpdateDesktopShortcut
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
  ${AndIf} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Return
  ${EndIf}
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  CreateShortcut "$DESKTOP\${DISPLAYNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
FunctionEnd

Function RestorePreviousInstallLocation
  Call GetPreviousInstallLocation
  StrCmp $PreviousInstallDir "" +2 0
    StrCpy $INSTDIR $PreviousInstallDir
FunctionEnd

; The directory of the registered uninstaller; it does not depend on the
; publisher name, unlike the other registry key.
Function GetPreviousInstallLocation
  ReadRegStr $PreviousInstallDir HKCU "${UNINSTKEY}" "UninstallString"
  StrCpy $PreviousInstallDir $PreviousInstallDir -1 1
  ${GetParent} $PreviousInstallDir $PreviousInstallDir
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd

; ---------------------------------------------------------------------------
; Uninstall

Function un.onInit
  SetShellVarContext current
  SetRegView 64

  ${un.GetParameters} $InstallerArgs
  ${un.GetOptions} $InstallerArgs "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}
  ${un.GetOptions} $InstallerArgs "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
    StrCpy $PassiveMode 1
  ${EndIf}

  ; Delete the app data without asking; also ticks the checkbox when interactive
  ${un.GetOptions} $InstallerArgs "/DELETEAPPDATA" $DeleteAppDataCheckboxState
  ${IfNot} ${Errors}
    StrCpy $DeleteAppDataCheckboxState 1
  ${EndIf}
FunctionEnd

Section Uninstall
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe"

  Delete "$INSTDIR\${MAINBINARYNAME}.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  ; An update keeps the shortcuts and the registered install directory
  ${If} $UpdateMode <> 1
    Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    Delete "$SMPROGRAMS\${DISPLAYNAME}.lnk"
    Delete "$DESKTOP\${DISPLAYNAME}.lnk"
  ${EndIf}

  DeleteRegKey HKCU "${UNINSTKEY}"

  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    DeleteRegKey HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"
    RmDir /r "$APPDATA\${BUNDLEID}"
    RmDir /r "$LOCALAPPDATA\${BUNDLEID}"
  ${EndIf}

  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1 ${|} Abort ${|}
FunctionEnd
