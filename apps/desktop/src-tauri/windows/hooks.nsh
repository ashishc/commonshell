; Commonshell's additions to Tauri's NSIS installer (bundle.windows.nsis.installerHooks).

!macro NSIS_HOOK_PREUNINSTALL
  ; The app keeps bin\cs.exe, a link to itself, for terminals and Claude's hooks.
  ; Remove it first so the install folder can go too.
  Delete /REBOOTOK "$INSTDIR\bin\cs.exe"
  RMDir "$INSTDIR\bin"
  ; Settings → Setup may have added that folder to the user's PATH. An update
  ; reinstalls into the same folder, so keep it then.
  ${If} $UpdateMode <> 1
    nsExec::Exec `powershell -NoProfile -NonInteractive -Command "$$d = '$INSTDIR\bin'; $$k = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $$true); $$old = $$k.GetValue('Path', '', 'DoNotExpandEnvironmentNames'); if ($$old) { $$new = ($$old -split ';' | Where-Object { $$_ -and ($$_.TrimEnd('\') -ne $$d) }) -join ';'; if ($$new -ne $$old) { $$k.SetValue('Path', $$new, $$k.GetValueKind('Path')) } }; $$k.Close()"`
    Pop $0
  ${EndIf}
!macroend
