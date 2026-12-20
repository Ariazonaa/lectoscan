; Lectoscan's installer hooks (`bundle.windows.nsis.installerHooks` in tauri.conf.json).
;
; WebView2: some people removed it on purpose, so the installer asks before installing it.
; Tauri's own WebView2 step runs before every hook and cannot ask, so `webviewInstallMode` is
; `skip` and the pre-install hook below does the job. Without consent Lectoscan is installed
; anyway; at start the app says that WebView2 is missing (src/webview_check.rs).
;
; Reuses `$Webview2DownloadResult` and `$Webview2InstallExitCode` from Tauri's webview2.nsh
; (declared in every install mode, `skip` included) because the language strings
; `webview2DownloadError` and `webview2InstallError` interpolate them.

!define LECTO_WEBVIEW2_GUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
; Microsoft's link to the WebView2 bootstrapper, the same as Tauri's `downloadBootstrapper` mode
!define LECTO_WEBVIEW2_URL "https://go.microsoft.com/fwlink/p/?LinkId=2124703"

; Version of the installed runtime, empty if it is missing
Var LectoWebview2Version
; 1 if WebView2 should be downloaded and installed
Var LectoWebview2Install

!macro NSIS_HOOK_PREINSTALL
  ; Detect the runtime exactly like Tauri's webview2.nsh
  ${If} ${RunningX64}
    ReadRegStr $LectoWebview2Version HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${LECTO_WEBVIEW2_GUID}" "pv"
  ${Else}
    ReadRegStr $LectoWebview2Version HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${LECTO_WEBVIEW2_GUID}" "pv"
  ${EndIf}
  ${If} $LectoWebview2Version == ""
    ReadRegStr $LectoWebview2Version HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\${LECTO_WEBVIEW2_GUID}" "pv"
  ${EndIf}

  StrCpy $LectoWebview2Install 0
  ; Present, or an update (an update never installs it): nothing to do
  ${If} $LectoWebview2Version == ""
  ${AndIf} $UpdateMode <> 1
    ${If} ${Silent}
    ${OrIf} $PassiveMode = 1
      ; Nobody can answer (winget, scripts, /P): install it like before
      StrCpy $LectoWebview2Install 1
    ${Else}
      MessageBox MB_YESNO|MB_ICONQUESTION "$(webview2Question)" /SD IDYES IDNO lecto_webview2_no
      StrCpy $LectoWebview2Install 1
      lecto_webview2_no:
    ${EndIf}

    ${If} $LectoWebview2Install = 1
      Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
      DetailPrint "$(webview2Downloading)"
      NSISdl::download "${LECTO_WEBVIEW2_URL}" "$TEMP\MicrosoftEdgeWebview2Setup.exe"
      Pop $Webview2DownloadResult
      ${If} $Webview2DownloadResult == "success"
        DetailPrint "$(webview2DownloadSuccess)"
        DetailPrint "$(installingWebview2)"
        ExecWait '"$TEMP\MicrosoftEdgeWebview2Setup.exe" /silent /install' $Webview2InstallExitCode
        ${If} $Webview2InstallExitCode = 0
          DetailPrint "$(webview2InstallSuccess)"
        ${Else}
          DetailPrint "$(webview2InstallError)"
          MessageBox MB_OK|MB_ICONEXCLAMATION "$(webview2Failed)" /SD IDOK
        ${EndIf}
      ${Else}
        DetailPrint "$(webview2DownloadError)"
        MessageBox MB_OK|MB_ICONEXCLAMATION "$(webview2Failed)" /SD IDOK
      ${EndIf}
      Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
    ${Else}
      DetailPrint "$(webview2Skipped)"
    ${EndIf}
  ${EndIf}
!macroend
