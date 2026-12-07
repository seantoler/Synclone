; Synclone's additions to Tauri's NSIS installer (DECISIONS.md D-036).
;
; Before the program files are removed, `Synclone.exe --uninstall` stops the
; service and releases the Synclone folder: files with content on this
; computer stay as ordinary files, cloud-only placeholders go, and the
; folder's registration with Windows is removed. It never starts rclone, so
; nothing in any cloud is written or deleted. The rclone config file is
; left alone.
;
; Not when updating: an update keeps the folder and its registration. An
; install over an existing copy always uninstalls it with /UPDATE (see
; windows\reinstall.nsh), and Synclone's settings and sync history are
; deleted only when the uninstaller's box is ticked (D-044).

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    DetailPrint "Releasing the Synclone folder. Files you downloaded stay on this computer."
    ; --delete-data only when the box is ticked (finding 1 of the 4 Dec
    ; retest); --all-users for the copy installed for everyone, which runs
    ; as administrator and releases every person's folder (finding 3).
    StrCpy $R1 ""
    ${If} $DeleteAppDataCheckboxState = 1
      StrCpy $R1 "$R1 --delete-data"
    ${EndIf}
    ${If} $MultiUser.InstallMode == "AllUsers"
      StrCpy $R1 "$R1 --all-users"
    ${EndIf}
    ${If} ${Silent}
      StrCpy $R1 "$R1 --quiet"
    ${EndIf}
    nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall$R1'
    Pop $0
  ${EndIf}
!macroend

; A copy installed in Synclone's data folder (%LOCALAPPDATA%\Synclone, before
; 0.1.0-alpha.2) moves to %LOCALAPPDATA%\Programs\Synclone (D-044). The
; reinstall page uninstalls it first (with /UPDATE); a silent install shows
; no pages, so its program files are removed here. Synclone's data in that
; folder stays.
!macro NSIS_HOOK_PREINSTALL
  ${If} $MultiUser.InstallMode == "CurrentUser"
  ${AndIf} $INSTDIR != "$LOCALAPPDATA\${PRODUCTNAME}"
  ${AndIf} ${FileExists} "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
    DetailPrint "Moving Synclone out of its data folder."
    !insertmacro SyncloneCloseApp "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
    !insertmacro SyncloneWaitUntilFree "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
    !insertmacro SyncloneWaitUntilFree "$LOCALAPPDATA\${PRODUCTNAME}\rclone.exe"
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\${MAINBINARYNAME}.exe"
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\rclone.exe"
    Delete "$LOCALAPPDATA\${PRODUCTNAME}\uninstall.exe"
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\licenses"
  ${EndIf}
!macroend
