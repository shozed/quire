; The installer, which scripts/programs.sh makes with NSIS. It has Quire for both kinds of processor and puts
; the one for this PC where Windows has apps for one person, so it asks for no administrator and Quire can put
; updates in place by itself. scripts\bundle.ps1 -Install uses the same folder.
;
; Expects VERSION, X64, ARM64 and OUT, as in makensis -DVERSION=27.1.0 …

Unicode true
SetCompressor /SOLID lzma
ManifestDPIAware true
ManifestSupportedOS all
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh
!include FileFunc.nsh

!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Quire"

Name "Quire"
BrandingText " "
; As in the dialogs of Windows itself.
SetFont "Segoe UI" 9
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Quire"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Quire"
VIAddVersionKey "FileDescription" "Quire Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "..\..\assets\quire.ico"
!define MUI_UNICON "..\..\assets\quire.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_SHOW FitWelcome
!define MUI_WELCOMEPAGE_TITLE "Install Quire"
!define MUI_WELCOMEPAGE_TEXT "Pages and databases in a folder of your own.$\r$\n$\r$\nQuire is installed just for you, so no administrator is needed. It keeps itself up to date.$\r$\n$\r$\nClick Next to go on."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "Quire is installed"
!define MUI_FINISHPAGE_TEXT "You find it in the Start menu. To remove it again, go to Settings > Apps."
!define MUI_FINISHPAGE_RUN "$INSTDIR\quire.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Quire"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Put a shortcut on the desktop"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION OnDesktop
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FitFinish
!insertmacro MUI_PAGE_FINISH

!define MUI_UNCONFIRMPAGE_TEXT_TOP "Quire will be removed. Your pages stay where they are, and so do your settings."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; MUI_WELCOMEFINISHPAGE_BITMAP_STRETCH scales the picture to the height of the page. On screens with a high
; resolution letters are not as wide for their height, and nor is the column for the picture, which would then reach
; into the text. So what is too much is cut off, as much on the left as on the right.
!macro FIT_PICTURE picture
  System::Call '*(i 0, i 0, i 109, i 193) p .r0'
  System::Call 'user32::MapDialogRect(p $HWNDPARENT, p r0)'
  System::Call '*$0(i, i, i .r1, i)'
  System::Call 'user32::GetClientRect(p ${picture}, p r0)'
  System::Call '*$0(i, i, i .r2, i .r3)'
  System::Free $0
  ${If} $2 > $1
    IntOp $4 $2 - $1
    IntOp $4 $4 / 2
    IntOp $1 $1 + $4
    IntOp $5 0 - $4
    ; Windows keeps the region, and lets go of it with the picture.
    System::Call 'gdi32::CreateRectRgn(i r4, i 0, i r1, i r3) p .r0'
    System::Call 'user32::SetWindowRgn(p ${picture}, p r0, i 1)'
    System::Call 'user32::MoveWindow(p ${picture}, i r5, i 0, i r2, i r3, i 1)'
  ${EndIf}
!macroend

Function FitWelcome
  !insertmacro FIT_PICTURE $mui.WelcomePage.Image
FunctionEnd

Function FitFinish
  !insertmacro FIT_PICTURE $mui.FinishPage.Image
FunctionEnd

; A program that is running cannot be written over or removed.
!macro WAIT_UNTIL_CLOSED
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\quire.exe"
      ${ExitDo}
    ${EndIf}
    ClearErrors
    FileOpen $0 "$INSTDIR\quire.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${ExitDo}
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Quire is open. Close it first, then try again." /SD IDCANCEL IDCANCEL`
      Abort "Quire is still open."
    ${EndIf}
  ${Loop}
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "Quire needs Windows 10 or 11." /SD IDOK
    Abort
  ${EndIf}
  ${IfNot} ${RunningX64}
  ${AndIfNot} ${IsNativeARM64}
    MessageBox MB_OK|MB_ICONSTOP "Quire needs a 64-bit Windows." /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Function OnDesktop
  CreateShortcut "$DESKTOP\Quire.lnk" "$INSTDIR\quire.exe"
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  !insertmacro WAIT_UNTIL_CLOSED
  ; Those that updates have moved aside.
  Delete "$INSTDIR\quire.old-*.exe"
  ${If} ${IsNativeARM64}
    File "/oname=quire.exe" "${ARM64}"
  ${Else}
    File "/oname=quire.exe" "${X64}"
  ${EndIf}
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Quire.lnk" "$INSTDIR\quire.exe"

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Quire"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${SHOWN}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\quire.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "ben"
  WriteRegStr HKCU "${UNINSTALL}" "URLInfoAbout" "https://github.com/shozed/quire"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  !insertmacro WAIT_UNTIL_CLOSED
  Delete "$INSTDIR\quire.exe"
  Delete "$INSTDIR\quire.new"
  Delete "$INSTDIR\quire.old-*.exe"
  Delete "$INSTDIR\uninstall.exe"
  ; Only if nothing else is in there.
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Quire.lnk"
  Delete "$DESKTOP\Quire.lnk"
  ; What Quire has told Windows of itself, for links and for notifications.
  DeleteRegKey HKCU "Software\Classes\quire"
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\co.shoze.quire"
  ; Until 27.2 it was this.
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\Quire.Quire"
  DeleteRegKey HKCU "${UNINSTALL}"
SectionEnd
