; Instalador de Koma para Windows. Se arma en Linux, con:
;   makensis -DVERSION=0.2.0 -DARCHIVOS=<carpeta> -DSALIDA=Koma-Windows.exe koma.nsi
; La carpeta trae koma.exe, LICENSE.txt y LICENCIAS.txt.
; Instala para el usuario actual: no pide permisos de administrador ni preguntas.

Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WinVer.nsh

!define CLAVE "Software\Microsoft\Windows\CurrentVersion\Uninstall\Koma"

Name "Koma"
OutFile "${SALIDA}"
InstallDir "$LOCALAPPDATA\Programs\Koma"
InstallDirRegKey HKCU "${CLAVE}" "InstallLocation"
BrandingText "Koma ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Koma"
VIAddVersionKey "FileDescription" "Koma"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "GPL-3.0, Quiettdesu"

; El desinstalador nace adentro del instalador. Para firmarlo se arma dos veces:
; con SACAR se guarda una copia sin firmar; con PONER entra la que volvió firmada.
!ifdef SACAR_DESINSTALADOR
  !uninstfinalize 'cp "%1" "${SACAR_DESINSTALADOR}"'
!endif
!ifdef PONER_DESINSTALADOR
  !uninstfinalize 'cp "${PONER_DESINSTALADOR}" "%1"'
!endif

!define MUI_ICON "..\..\assets\koma.ico"
!define MUI_UNICON "..\..\assets\koma.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "lateral.bmp"

; Doble clic, y al terminar: abrir Koma y, si se quiere, un acceso en el escritorio.
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "$(LISTO)"
!define MUI_FINISHPAGE_TEXT "$(LISTO_TEXTO)"
!define MUI_FINISHPAGE_RUN "$INSTDIR\koma.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(ABRIR)"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(ESCRITORIO)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION AccesoEnEscritorio
!insertmacro MUI_PAGE_FINISH

!define MUI_UNCONFIRMPAGE_TEXT_TOP "$(QUITAR)"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; El primero es el que se usa si Windows está en otro idioma.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "SpanishInternational"

!macro TEXTO nombre en es
  LangString ${nombre} ${LANG_ENGLISH} "${en}"
  LangString ${nombre} ${LANG_SPANISH} "${es}"
  LangString ${nombre} ${LANG_SPANISHINTERNATIONAL} "${es}"
!macroend
!insertmacro TEXTO LISTO "Koma is ready" "Koma ya está lista"
!insertmacro TEXTO LISTO_TEXTO "You will find it in the Start menu." "La encontrás en el menú Inicio."
!insertmacro TEXTO ABRIR "Open Koma" "Abrir Koma"
!insertmacro TEXTO ESCRITORIO "Add a desktop shortcut" "Crear un acceso en el escritorio"
!insertmacro TEXTO QUITAR "Koma will be removed. Your books, your library and your progress stay." "Se va a quitar Koma. Tus libros, tu biblioteca y tu progreso quedan."
!insertmacro TEXTO ABIERTA "Koma is open. Close it and press Retry." "Koma está abierta. Cerrala y tocá Reintentar."
!insertmacro TEXTO SISTEMA "Koma needs 64-bit Windows 10 or newer." "Koma necesita Windows 10 o más nuevo, de 64 bits."

; Windows no deja borrar un programa abierto: sirve para saber si lo está.
!macro ESPERAR_CIERRE
  ${Do}
    ClearErrors
    Delete "$INSTDIR\koma.exe"
    ${IfNot} ${Errors}
      ${Break}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(ABIERTA)" /SD IDCANCEL IDRETRY +2
    Abort
  ${Loop}
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(SISTEMA)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Function AccesoEnEscritorio
  CreateShortcut "$DESKTOP\Koma.lnk" "$INSTDIR\koma.exe"
FunctionEnd

Section
  !insertmacro ESPERAR_CIERRE
  SetOutPath "$INSTDIR"
  File "${ARCHIVOS}\koma.exe"
  File "${ARCHIVOS}\LICENSE.txt"
  File "${ARCHIVOS}\LICENCIAS.txt"
  WriteUninstaller "$INSTDIR\desinstalar.exe"
  CreateShortcut "$SMPROGRAMS\Koma.lnk" "$INSTDIR\koma.exe"

  WriteRegStr HKCU "${CLAVE}" "DisplayName" "Koma"
  WriteRegStr HKCU "${CLAVE}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${CLAVE}" "Publisher" "Quiettdesu"
  WriteRegStr HKCU "${CLAVE}" "URLInfoAbout" "https://github.com/Quiettdesu/Koma"
  WriteRegStr HKCU "${CLAVE}" "DisplayIcon" "$INSTDIR\koma.exe"
  WriteRegStr HKCU "${CLAVE}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${CLAVE}" "UninstallString" '"$INSTDIR\desinstalar.exe"'
  WriteRegStr HKCU "${CLAVE}" "QuietUninstallString" '"$INSTDIR\desinstalar.exe" /S'
  WriteRegDWORD HKCU "${CLAVE}" "NoModify" 1
  WriteRegDWORD HKCU "${CLAVE}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${CLAVE}" "EstimatedSize" $0
SectionEnd

Section Uninstall
  ; Windows no borra la carpeta en la que está parado un programa.
  SetOutPath "$TEMP"
  !insertmacro ESPERAR_CIERRE
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\LICENCIAS.txt"
  Delete "$INSTDIR\desinstalar.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Koma.lnk"
  Delete "$DESKTOP\Koma.lnk"
  DeleteRegKey HKCU "${CLAVE}"
  ; Suwayomi y Java, que Koma vuelve a descargar. Lo demás de
  ; %APPDATA%\Koma (biblioteca, progreso, capítulos) no se toca.
  RMDir /r "$APPDATA\Koma\suwayomi\bin"
SectionEnd
