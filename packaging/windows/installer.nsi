Unicode true
RequestExecutionLevel user
Name "BarStride Studio"
Caption "BarStride Studio ${APP_VERSION}"
OutFile "${OUTPUT}"
!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
InstallDir "$EXEDIR\BarStride Studio"
SetCompressor /SOLID lzma
SetOverwrite try
ShowInstDetails show
ShowUninstDetails show
VIProductVersion "${NUMERIC_VERSION}.0"
VIAddVersionKey "ProductName" "BarStride Studio"
VIAddVersionKey "FileDescription" "BarStride Studio Windows x64 安装包"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" "BarStride Studio"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

Var Stage
Var Mode

!define MUI_PAGE_CUSTOMFUNCTION_LEAVE ValidateDestination
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION OpenStudio
!define MUI_FINISHPAGE_RUN_TEXT "打开 BarStride Studio"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function OpenStudio
    ExecShell "open" "$INSTDIR\BarStride Studio.lnk"
FunctionEnd

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP "此安装包需要 Windows x64。" /SD IDOK
        SetErrorLevel 1
        Quit
    ${EndIf}
FunctionEnd

!macro Validate Prefix
Function ${Prefix}FlagInvalidPath
    MessageBox MB_ICONSTOP "请选择非 C 盘的本地安装目录。路径及程序目录须位于真实文件夹。" /SD IDOK
    SetErrorLevel 1
    Abort
FunctionEnd

Function ${Prefix}ValidateDestination
    StrCpy $0 $INSTDIR 3
    StrCpy $1 $INSTDIR 2
    StrCpy $2 $INSTDIR 2 1
    ${If} $2 != ":\"
    ${OrIf} $1 == "C:"
    ${OrIf} $INSTDIR == $0
        Call ${Prefix}FlagInvalidPath
    ${EndIf}
    System::Call 'kernel32::GetDriveTypeW(w r0) i.r2'
    ${If} $2 != 2
    ${AndIf} $2 != 3
        Call ${Prefix}FlagInvalidPath
    ${EndIf}
    StrCpy $3 "$INSTDIR\versions\${RUNTIME_ID}"
    check_directory:
        System::Call 'kernel32::GetFileAttributesW(w r3) i.r4'
        ${If} $4 != -1
            IntOp $5 $4 & 0x410
            ${If} $5 != 16
                Call ${Prefix}FlagInvalidPath
            ${EndIf}
        ${EndIf}
        ${If} $3 != $0
            ${GetParent} "$3" $3
            ${If} $3 != ""
                Goto check_directory
            ${EndIf}
        ${EndIf}
FunctionEnd

!macroend
!insertmacro Validate ""
!insertmacro Validate "un."

; 只清理由本次安装独占创建的随机目录，不递归删除版本目录。
!macro Prepare Prefix
    Call ${Prefix}ValidateDestination
    SetOutPath "$INSTDIR"
    GetTempFileName $Stage "$INSTDIR"
    IfErrors failed
    Delete "$Stage"
    System::Call 'kernel32::CreateDirectoryW(w "$Stage", p 0) i.r0'
    IntCmp $0 0 failed
    SetOutPath "$Stage"
    File /oname=Runtime.exe "${HELPER}"
!macroend

!macro Apply
    SetOutPath "$INSTDIR"
    StrCpy $0 2
    ExecWait '"$Stage\Runtime.exe" $Mode "${RUNTIME_ID}" "${BASE_ID}" "$EXEDIR\${FULL_NAME}" "${FULL_HASH}"' $0
    Delete "$Stage\Runtime.exe"
    RMDir /r "$Stage"
    StrCmp $0 0 +2
    Goto failed
    System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

Section "BarStride Studio" Install
    StrCpy $Mode "install"
    ${GetParameters} $0
    ClearErrors
    ${GetOptions} $0 "/ROLLBACK" $1
    IfErrors +2
    StrCpy $Mode "rollback"
    ClearErrors
    ${GetOptions} $0 "/CLEAN" $1
    IfErrors +2
    StrCpy $Mode "clean"
    ClearErrors
    !insertmacro Prepare ""
    ${If} $Mode == "install"
        WriteUninstaller "$Stage\Uninstall.exe"
        IfErrors failed
        SetOutPath "$Stage\payload"
        File /r "${PAYLOAD}\*"
        IfErrors failed
    ${EndIf}
    !insertmacro Apply
    Goto done
  failed:
    MessageBox MB_ICONSTOP "安装未完成。请检查安装目录下的 barstride-install.log，必要时运行完整安装包。" /SD IDOK
    SetErrorLevel 2
    Abort
  done:
SectionEnd

Section "Uninstall"
    StrCpy $Mode "remove"
    !insertmacro Prepare "un."
    !insertmacro Apply
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    Goto done
  failed:
    SetErrorLevel 2
    Abort
  done:
SectionEnd
