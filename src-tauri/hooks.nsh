!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Sakura - checking runtime components..."
  StrCpy $1 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
  StrCpy $1 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  nsExec::ExecToLog /TIMEOUT=600000 '"$1" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\scripts\install.ps1" -Agent "$INSTDIR\PS5-VLM-Agent.exe"'
  Pop $0
  StrCmp $0 "0" +2 0
  DetailPrint "Open Sakura diagnostics to review missing components."
!macroend
