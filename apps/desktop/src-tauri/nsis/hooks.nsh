; Files' uninstall hooks (DESIGN D-31, B-4, B-11), included by Tauri's NSIS template.
;
; They clean up only for a real uninstall. An update (/UPDATE) never runs the old
; uninstaller, and a newer or older Files installer runs it in place (with _?=) to
; replace it, while a real uninstall runs a copy from the temp folder: both of those
; keep what you set up.

Var FilesRealUninstall

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $FilesRealUninstall 1
  ${If} $UpdateMode = 1
  ${OrIf} $EXEDIR == $INSTDIR
    StrCpy $FilesRealUninstall 0
  ${EndIf}
  ${If} $FilesRealUninstall = 1
    ; Close Files first: a running Files would write its sign-in start straight back
    ; when it saw its settings change.
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    ; Win+E and folder opening back to Explorer, the handoff stub deleted, and the
    ; files-app link and the sign-in start removed.
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $FilesRealUninstall = 1
    ; What Files can rebuild goes (DESIGN 8.1).
    RMDir /r "$LOCALAPPDATA\${BUNDLEID}"
    ; Your settings folder stays unless you say so. Only the usual folder is offered: one
    ; chosen with FILES_HOME could be any folder at all.
    ${If} ${FileExists} "$PROFILE\.files\*.*"
      ${If} $DeleteAppDataCheckboxState = 1
        RMDir /r "$PROFILE\.files"
      ${Else}
        MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Delete your Files settings folder too?$\r$\n$\r$\n$PROFILE\.files" /SD IDNO IDNO files_keep_settings
        RMDir /r "$PROFILE\.files"
        files_keep_settings:
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
