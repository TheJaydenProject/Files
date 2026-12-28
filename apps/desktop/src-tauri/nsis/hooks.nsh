; Files' uninstall hooks (DESIGN D-31, B-4, B-11), included by Tauri's NSIS template.
;
; They clean up for a real uninstall, and whenever the application data will be deleted
; (Tauri's "Delete the application data" box, which takes the takeover's undo record and
; the handoff stub with it). An update (/UPDATE) never runs the old uninstaller, and a
; newer or older Files installer that runs it in place (with _?=) to replace it, with the
; box left clear, keeps what you set up.

Var FilesRealUninstall
Var FilesKeepStub
Var FilesUninstallCode
Var FilesRecordedStub

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $FilesRealUninstall 0
  StrCpy $FilesKeepStub 0
  ${If} $UpdateMode <> 1
    ${If} $EXEDIR != $INSTDIR
    ${OrIf} $DeleteAppDataCheckboxState = 1
      StrCpy $FilesRealUninstall 1
    ${EndIf}
  ${EndIf}
  ${If} $FilesRealUninstall = 1
    ; Close Files first: a running Files would write its sign-in start straight back
    ; when it saw its settings change.
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    ; Win+E and folder opening back to Explorer, the handoff stub deleted, and the
    ; files-app link and the sign-in start removed.
    ClearErrors
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall' $FilesUninstallCode
    ; The undo record still there means Explorer wasn't given back (files.exe missing, or
    ; the registry refused). Then the stub and the record stay, and the stub gives Explorer
    ; back the next time Win+E or a folder is opened, since files.exe is gone.
    ReadRegStr $FilesRecordedStub HKCU "Software\TheJaydenProject\Files\WinE" "stub"
    ${If} $FilesRecordedStub != ""
      StrCpy $FilesKeepStub 1
      StrCpy $DeleteAppDataCheckboxState 0
      MessageBox MB_OK|MB_ICONINFORMATION "Files couldn't give Win+E and folder opening back to File Explorer just now. They go back by themselves the next time you use them." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $FilesRealUninstall = 1
    ; What Files can rebuild goes (DESIGN 8.1), unless the stub is still needed.
    ${If} $FilesKeepStub <> 1
      RMDir /r "$LOCALAPPDATA\${BUNDLEID}"
    ${EndIf}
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
