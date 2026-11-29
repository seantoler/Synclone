; Synclone's additions to Tauri's NSIS installer (DECISIONS.md D-036).
;
; Before the program files are removed, `Synclone.exe --uninstall` stops the
; service and releases the Synclone folder: files with content on this
; computer stay as ordinary files, cloud-only placeholders go, and the
; folder's registration with Windows is removed. It never starts rclone, so
; nothing in any cloud is written or deleted. The rclone config file is
; left alone.
;
; Not when updating: an update keeps the folder and its registration.

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    DetailPrint "Releasing the Synclone folder. Files you downloaded stay on this computer."
    nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall'
    Pop $0
  ${EndIf}
!macroend
