Unicode true
RequestExecutionLevel user
ManifestDPIAwareness PerMonitorV2
SetCompressor /SOLID lzma
CRCCheck force
SetDateSave off
!include LogicLib.nsh
!include x64.nsh
!include Win\COM.nsh
!include Win\Propkey.nsh

!define APPID "com.bahayonghang.llmusage"
!define CLIENT "llmusage-desktop.exe"
!define PRODUCT "Software\bahayonghang\llmusage"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\llmusage"
Name "llmusage"
OutFile "llmusage_${VERSION}_x64-native.exe"
Icon "icon.ico"
UninstallIcon "icon.ico"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "llmusage"
VIAddVersionKey "CompanyName" "bahayonghang"
VIAddVersionKey "FileDescription" "llmusage native x64 candidate"
VIAddVersionKey "LegalCopyright" "bahayonghang"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
AutoCloseWindow true
Var Stage
Var Previous

!macro context
  ${IfNot} ${IsNativeAMD64}
    MessageBox MB_ICONSTOP "Windows x64 is required." /SD IDOK
    Abort
  ${EndIf}
  SetShellVarContext current
  SetRegView 64
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\${APPID}.setup") p.r0 ?e'
  Pop $1
  ${If} $0 P= 0
  ${OrIf} $1 = 183
    Abort "Another installer is active."
  ${EndIf}
  ReadRegStr $Previous HKCU "${PRODUCT}" ""
!macroend

!macro requireRegistration
  ReadRegStr $0 HKCU "${ARP}" "MainBinaryName"
  ReadRegStr $1 HKCU "${ARP}" "InstallLocation"
  ReadRegStr $2 HKCU "${ARP}" "UninstallString"
  ReadRegStr $3 HKCU "${ARP}" "Publisher"
  ${If} $Previous == ""
  ${OrIf} $Previous != $INSTDIR
  ${OrIf} $0 != "${CLIENT}"
  ${OrIf} $1 != '"$INSTDIR"'
  ${OrIf} $2 != '"$INSTDIR\uninstall.exe"'
  ${OrIf} $3 != "bahayonghang"
    MessageBox MB_ICONSTOP "Unexpected llmusage registration. Repair with the original installer first." /SD IDOK
    Abort
  ${EndIf}
!macroend

Function .onInit
  !insertmacro context
  ReadRegStr $0 HKCU "${ARP}" "UninstallString"
  ${If} $0 != ""
    StrCpy $INSTDIR $Previous
    !insertmacro requireRegistration
  ${Else}
    ReadRegStr $0 HKCU "${ARP}" "DisplayName"
    ${If} $0 != ""
      Abort "Incomplete registration. Repair with the original installer first."
    ${EndIf}
    ; A prior Tauri uninstall can retain the chosen install directory.
    StrCpy $INSTDIR "$LOCALAPPDATA\llmusage"
    ${If} $Previous != ""
      StrCpy $INSTDIR $Previous
    ${EndIf}
    StrCpy $Previous ""
    ${If} ${FileExists} "$INSTDIR\${CLIENT}"
    ${OrIf} ${FileExists} "$INSTDIR\uninstall.exe"
      MessageBox MB_ICONSTOP "Unregistered application files already exist. Check the installation folder." /SD IDOK
      Abort
    ${EndIf}
  ${EndIf}
  MessageBox MB_OKCANCEL|MB_DEFBUTTON2 "Install the unsigned llmusage ${VERSION} native candidate in $INSTDIR? Close llmusage first." /SD IDOK IDOK ready
  SetErrorLevel 1
  Quit
  ready:
FunctionEnd

Function un.onInit
  !insertmacro context
  !insertmacro requireRegistration
FunctionEnd

; Don't stop an existing instance or queue an unexpected replacement on reboot.
!macro requireClosed
  ${If} ${FileExists} "$INSTDIR\${CLIENT}"
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\${CLIENT}", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p.r0'
    ${If} $0 P= -1
      MessageBox MB_ICONSTOP "Close llmusage and release any file locks before retrying." /SD IDOK
      SetErrorLevel 32
      Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
!macroend

; New shortcuts get the same explicit AppUserModelID as the Tauri client.
Function Shortcut
  Exch $9
  ${IfNot} ${FileExists} "$9"
    !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
    ${If} $0 P= 0
      Abort "Cannot initialize a shortcut."
    ${EndIf}
    ${IShellLink::SetPath} $0 '("$INSTDIR\${CLIENT}").r3'
    ${IShellLink::SetWorkingDirectory} $0 '("$INSTDIR").r4'
    ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r1)'
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r2)'
    ${If} $1 P= 0
    ${OrIf} $2 P= 0
    ${OrIf} $3 != 0
    ${OrIf} $4 != 0
      Abort "Cannot set shortcut target."
    ${EndIf}
    System::Call 'Oleaut32::SysAllocString(w "${APPID}") p.r3'
    System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
    System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
    ${IPropertyStore::SetValue} $1 '($4,$5).r6'
    ${IPropertyStore::Commit} $1 '().r7'
    System::Call 'Oleaut32::SysFreeString(p r3)'
    System::Free $4
    System::Free $5
    ${IPersistFile::Save} $2 '("$9",1).r8'
    ${IUnknown::Release} $2 ""
    ${IUnknown::Release} $1 ""
    ${IUnknown::Release} $0 ""
    ${If} $6 != 0
    ${OrIf} $7 != 0
    ${OrIf} $8 != 0
      Abort "Cannot save shortcut."
    ${EndIf}
  ${EndIf}
  Pop $9
FunctionEnd

Function CleanStage
  ${If} $Stage != ""
    SetOutPath "$INSTDIR"
    Delete "$Stage\${CLIENT}"
    Delete "$Stage\uninstall.exe"
    RMDir "$Stage"
  ${EndIf}
FunctionEnd

Function .onInstFailed
  Call CleanStage
FunctionEnd

Section "Install"
  !insertmacro requireClosed
  ; Extract and check the complete payload before replacing either live file.
  ClearErrors
  SetOutPath "$INSTDIR"
  GetTempFileName $0 "$INSTDIR"
  IfErrors failed
  Delete "$0"
  System::Call 'kernel32::CreateDirectoryW(w r0, p 0) i.r1'
  StrCmp $1 0 failed
  StrCpy $Stage $0
  SetOutPath "$Stage"
  File "${CLIENT}"
  WriteUninstaller "$Stage\uninstall.exe"
  IfErrors failed
  SetOutPath "$INSTDIR"
  ; Same-volume replacement, with the old name and ARP paths unchanged.
  System::Call 'kernel32::MoveFileExW(w "$Stage\${CLIENT}", w "$INSTDIR\${CLIENT}", i 9) i.r0'
  StrCmp $0 0 failed
  System::Call 'kernel32::MoveFileExW(w "$Stage\uninstall.exe", w "$INSTDIR\uninstall.exe", i 9) i.r0'
  StrCmp $0 0 failed
  Call CleanStage
  ClearErrors
  WriteRegStr HKCU "${PRODUCT}" "" "$INSTDIR"
  WriteRegStr HKCU "${ARP}" "MainBinaryName" "${CLIENT}"
  WriteRegStr HKCU "${ARP}" "DisplayName" "llmusage"
  WriteRegStr HKCU "${ARP}" "DisplayIcon" '"$INSTDIR\${CLIENT}"'
  WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ARP}" "Publisher" "bahayonghang"
  WriteRegStr HKCU "${ARP}" "InstallLocation" '"$INSTDIR"'
  WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${ARP}" "NoModify" 1
  WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
  WriteRegDWORD HKCU "${ARP}" "EstimatedSize" ${KIB}
  IfErrors failed
  Push "$SMPROGRAMS\llmusage.lnk"
  Call Shortcut
  ${If} $Previous == ""
    Push "$DESKTOP\llmusage.lnk"
    Call Shortcut
  ${EndIf}
  Goto done
  failed:
    Abort "Installation failed. Close llmusage, then repair with the previous installer."
  done:
SectionEnd

Function un.RemoveShortcut
  Exch $9
  ${If} ${FileExists} "$9"
    !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
    ${If} $0 P<> 0
      ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
      ${If} $1 P<> 0
        ${IPersistFile::Load} $1 '("$9", ${STGM_READ}).r2'
        ${If} $2 = 0
          ; The executable has already been removed. Read the stored path without resolving it.
          !define /ifndef SLGP_RAWPATH 0x4
          ${IShellLink::GetPath} $0 '(.r3, ${NSIS_MAX_STRLEN}, 0, ${SLGP_RAWPATH}).r2'
          ${If} $2 = 0
          ${AndIf} $3 == "$INSTDIR\${CLIENT}"
            Delete "$9"
          ${EndIf}
        ${EndIf}
        ${IUnknown::Release} $1 ""
      ${EndIf}
      ${IUnknown::Release} $0 ""
    ${EndIf}
  ${EndIf}
  Pop $9
FunctionEnd

Section "Uninstall"
  !insertmacro requireClosed
  ClearErrors
  Delete "$INSTDIR\${CLIENT}"
  IfErrors failed
  Push "$SMPROGRAMS\llmusage.lnk"
  Call un.RemoveShortcut
  Push "$DESKTOP\llmusage.lnk"
  Call un.RemoveShortcut
  Delete "$INSTDIR\uninstall.exe"
  DeleteRegKey HKCU "${ARP}"
  DeleteRegValue HKCU "${PRODUCT}" ""
  IfErrors failed
  DeleteRegKey /ifempty HKCU "${PRODUCT}"
  ; Never recurse or touch runtime data, even if it shares the install folder.
  SetOutPath "$TEMP"
  RMDir "$INSTDIR"
  Goto done
  failed:
    Abort "Uninstall incomplete. Close llmusage and retry."
  done:
SectionEnd
