; Commonshell's additions to Tauri's NSIS installer (bundle.windows.nsis.installerHooks).

!macro NSIS_HOOK_PREUNINSTALL
  ; An update reinstalls into the same folder and must keep bin\cs.exe (a
  ; link to the app, used by terminals and Claude's hooks): it is commonly
  ; open in a running terminal/session, so Delete queues for the next reboot,
  ; and Windows then applies that queued delete to whatever file the new
  ; install just wrote at the same path — silently removing the *new* cs.exe
  ; and breaking `cs` on Windows until the next reboot. Only a real uninstall
  ; should remove it, same as the PATH cleanup below.
  ${If} $UpdateMode <> 1
    Delete /REBOOTOK "$INSTDIR\bin\cs.exe"
    RMDir "$INSTDIR\bin"
    nsExec::Exec `powershell -NoProfile -NonInteractive -Command "$$d = '$INSTDIR\bin'; $$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); $$old = $$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); if ($$old) { $$new = ($$old -split ';' | Where-Object { $$_ -and ($$_.TrimEnd('\') -ne $$d) }) -join ';'; if ($$new -ne $$old) { $$k.SetValue('Path', $$new, $$k.GetValueKind('Path')) } }; $$k.Close()"`
    Pop $0
  ${EndIf}
!macroend
