; NSIS hooks: register / unregister the Ferry native messaging host and ferry:// protocol.
; Include from the Tauri NSIS template (bundle.windows.nsis.installerHooks).
!macro NSIS_HOOK_POSTINSTALL
  ; Chromium family (Chrome, Edge, Brave, Opera) and Firefox look the host up in the registry.
  WriteRegStr HKCU "Software\Google\Chrome\NativeMessagingHosts\app.ferry.host" "" "$INSTDIR\native-host\chromium.json"
  WriteRegStr HKCU "Software\Microsoft\Edge\NativeMessagingHosts\app.ferry.host" "" "$INSTDIR\native-host\chromium.json"
  WriteRegStr HKCU "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\app.ferry.host" "" "$INSTDIR\native-host\chromium.json"
  WriteRegStr HKCU "Software\Mozilla\NativeMessagingHosts\app.ferry.host" "" "$INSTDIR\native-host\firefox.json"
  ; ferry:// deep link (the Tauri deep-link plugin also registers this; kept as a fallback)
  WriteRegStr HKCU "Software\Classes\ferry" "" "URL:Ferry Protocol"
  WriteRegStr HKCU "Software\Classes\ferry" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\ferry\shell\open\command" "" '"$INSTDIR\Ferry.exe" "%1"'
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\app.ferry.host"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\app.ferry.host"
  DeleteRegKey HKCU "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\app.ferry.host"
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\app.ferry.host"
  DeleteRegKey HKCU "Software\Classes\ferry"
!macroend
