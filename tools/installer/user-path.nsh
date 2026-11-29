; The helper reads the registry directly so long PATHs never pass through
; NSIS string variables. Both installer and uninstaller carry their own copy.
!macro RepositorUserPath action directory
  InitPluginsDir
  File "/oname=$PLUGINSDIR\repositor-path.exe" "$%REPOSITOR_PATH_HELPER%"
  nsExec::ExecToLog '"$PLUGINSDIR\repositor-path.exe" --${action}-user-path "${directory}"'
  Pop $R9
  ${If} $R9 != 0
    SetErrorLevel 1
    MessageBox MB_OK|MB_ICONSTOP "Could not update the user PATH for ${directory}. See Setup details." /SD IDOK
    Abort
  ${EndIf}
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=2000
!macroend

Var RepositorPreviousPath
Var RepositorPathRegistered
Section "-Register command"
  ReadRegStr $RepositorPreviousPath HKCU "${MANUPRODUCTKEY}" "OwnedUserPath"
  !insertmacro RepositorUserPath add $INSTDIR
  StrCpy $RepositorPathRegistered 1
SectionEnd

Function .onInstFailed
  ${If} $RepositorPathRegistered == 1
  ${AndIf} $RepositorPreviousPath != $INSTDIR
    !insertmacro RepositorUserPath remove $INSTDIR
    ${If} $RepositorPreviousPath != ""
      !insertmacro RepositorUserPath add $RepositorPreviousPath
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onUninstSuccess
  !insertmacro RepositorUserPath remove $INSTDIR
FunctionEnd
