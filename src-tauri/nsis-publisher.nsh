; Tauri's NSIS template sets the product and version fields.
; The release verifier also requires the publisher in the PE version resource.
VIAddVersionKey "CompanyName" "aki-sho"

; Only rename a legacy shortcut when it points at this installation.
!macro SVR_RENAME_SHORTCUT OLD_LINK NEW_LINK
  !insertmacro IsShortcutTarget "${OLD_LINK}" "$INSTDIR\${MAINBINARYNAME}.exe"
  Pop $ShortcutTargetMatches
  ${If} $ShortcutTargetMatches = 1
    ${IfNot} ${FileExists} "${NEW_LINK}"
      Rename "${OLD_LINK}" "${NEW_LINK}"
    ${Else}
      !insertmacro IsShortcutTarget "${NEW_LINK}" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $ShortcutTargetMatches
      ${If} $ShortcutTargetMatches = 1
        Delete "${OLD_LINK}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ${If} $AppStartMenuFolder == ""
    StrCpy $AppStartMenuFolder "${STARTMENUFOLDER}"
  ${EndIf}
  ${If} ${FileExists} "$SMPROGRAMS\${SVR_LEGACY_PRODUCT_NAME}\${SVR_LEGACY_PRODUCT_NAME}.lnk"
    CreateDirectory "$SMPROGRAMS\$AppStartMenuFolder"
    !insertmacro SVR_RENAME_SHORTCUT "$SMPROGRAMS\${SVR_LEGACY_PRODUCT_NAME}\${SVR_LEGACY_PRODUCT_NAME}.lnk" "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
    RMDir "$SMPROGRAMS\${SVR_LEGACY_PRODUCT_NAME}"
  ${EndIf}
  !insertmacro SVR_RENAME_SHORTCUT "$SMPROGRAMS\${SVR_LEGACY_PRODUCT_NAME}.lnk" "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  !insertmacro SVR_RENAME_SHORTCUT "$DESKTOP\${SVR_LEGACY_PRODUCT_NAME}.lnk" "$DESKTOP\${PRODUCTNAME}.lnk"
!macroend
