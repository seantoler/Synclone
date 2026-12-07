; Synclone's copy of Tauri's pages\uninstall-confirm.nsh (tauri-bundler
; 2.11.0), included by installer.nsi. The changes are marked "Synclone:".
; The checkbox says what it deletes (finding 9 of the 4 Dec retest; D-044)
; in a few words, and what is kept is said under it, on lines of its own:
; the files in the Synclone folder, and the cloud sign-ins with where they
; are (N3 and N5 of the 6 Dec retest; D-046). Each text is passed to the
; call that makes its control in a register, so that no character in it
; can break the call (F11 of the 5 Dec retest; D-045).
; When tauri-cli is updated, copy the new file and apply it again.

; Synclone: the checkbox text.
!define SYNCLONE_DELETE_DATA_TEXT "Also delete settings and sync history"
; Synclone: what stays, under the checkbox. %APPDATA% is written as it is:
; each person has their own, and this may run as an administrator.
!define SYNCLONE_KEPT_TEXT "Files in your ${PRODUCTNAME} folder are kept.$\r$\n$\r$\nYour cloud sign-ins are kept on this computer too, in %APPDATA%\rclone\rclone.conf. To remove them, delete that file."

; Functions used to add a `Delete app data` checkbox
; to the uninstaller confirmation page.
;
; The page itself is declared in `installer.nsi` with
; `!insertmacro MUI_UNPAGE_CONFIRM`.

!define /ifndef WS_EX_LAYOUTRTL 0x00400000

; Window handle of the `Delete app data` checkbox and whether it was checked,
; the state is read by `Section Uninstall`
Var DeleteAppDataCheckbox
Var DeleteAppDataCheckboxState
; Synclone: the lines under the checkbox
Var SyncloneKeptLabel

; Window handle of the inner dialog of the confirmation page and its DPI
Var ConfirmPageDialog
Var ConfirmPageDpi

; Extended style and DPI scaled bounds of the checkbox
Var CheckboxExStyle
Var CheckboxX
Var CheckboxY
Var CheckboxWidth
Var CheckboxHeight

; Font of the uninstaller window, applied to the checkbox
Var ConfirmPageFont

Function un.ConfirmShow ; Add a `Delete app data` check box
  FindWindow $ConfirmPageDialog "#32770" "" $HWNDPARENT ; Find inner dialog
  System::Call "user32::GetDpiForWindow(p $ConfirmPageDialog) i .s"
  Pop $ConfirmPageDpi

  ${If} $(^RTL) = 1
    StrCpy $CheckboxExStyle "${__NSD_CheckBox_EXSTYLE} | ${WS_EX_LAYOUTRTL}"
    ${ScaleToDpi} 50 $ConfirmPageDpi $CheckboxX
  ${Else}
    StrCpy $CheckboxExStyle "${__NSD_CheckBox_EXSTYLE}"
    StrCpy $CheckboxX 0
  ${EndIf}
  ${ScaleToDpi} 100 $ConfirmPageDpi $CheckboxY
  ${ScaleToDpi} 400 $ConfirmPageDpi $CheckboxWidth
  ${ScaleToDpi} 20 $ConfirmPageDpi $CheckboxHeight

  ; Synclone: the text goes to the call in a register ($R0), never inside
  ; the call's own quotes. In run #31 it was written into the single-quoted
  ; call, and the apostrophe in "Synclone's" ended that string early: the
  ; System plug-in crashed on what was left, before the page was drawn, so
  ; the uninstaller did nothing at all unless run with /S (F11 of the 5 Dec
  ; retest; D-045).
  Push $R0
  StrCpy $R0 "${SYNCLONE_DELETE_DATA_TEXT}"
  System::Call `user32::CreateWindowExW(i $CheckboxExStyle, w "${__NSD_CheckBox_CLASS}", w R0, i ${__NSD_CheckBox_STYLE}, i $CheckboxX, i $CheckboxY, i $CheckboxWidth, i $CheckboxHeight, p $ConfirmPageDialog, p0, p0, p0) p .s`
  Exch
  Pop $R0
  Pop $DeleteAppDataCheckbox

  SendMessage $HWNDPARENT ${WM_GETFONT} 0 0 $ConfirmPageFont
  SendMessage $DeleteAppDataCheckbox ${WM_SETFONT} $ConfirmPageFont 1

  ; Synclone: what is kept, in ordinary text under the checkbox (N3, N5).
  ${ScaleToDpi} 124 $ConfirmPageDpi $CheckboxY
  ${ScaleToDpi} 80 $ConfirmPageDpi $CheckboxHeight
  Push $R0
  StrCpy $R0 "${SYNCLONE_KEPT_TEXT}"
  System::Call `user32::CreateWindowExW(i $CheckboxExStyle, w "STATIC", w R0, i ${WS_CHILD}|${WS_VISIBLE}, i $CheckboxX, i $CheckboxY, i $CheckboxWidth, i $CheckboxHeight, p $ConfirmPageDialog, p0, p0, p0) p .s`
  Exch
  Pop $R0
  Pop $SyncloneKeptLabel
  SendMessage $SyncloneKeptLabel ${WM_SETFONT} $ConfirmPageFont 1
  ${If} $DeleteAppDataCheckboxState = 1 ; Pre-checked by `/DELETEAPPDATA`
    SendMessage $DeleteAppDataCheckbox ${BM_SETCHECK} ${BST_CHECKED} 0
  ${EndIf}
FunctionEnd

Function un.ConfirmLeave
  SendMessage $DeleteAppDataCheckbox ${BM_GETCHECK} 0 0 $DeleteAppDataCheckboxState
FunctionEnd
