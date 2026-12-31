; Obsidian Dark Theme & Crisp Typography for 年报通 NSIS Installer / Updater

SetFont "Microsoft YaHei UI" 9

!define MUI_BGCOLOR "0B0D12"
!define MUI_TEXTCOLOR "F4F4F6"
!define MUI_INSTFILESPAGE_COLORS "E4E4E7 101218"
!define MUI_HEADERIMAGE_BITMAP_STRETCH AspectFitHeight
!define MUI_WELCOMEFINISHPAGE_BITMAP_STRETCH AspectFitHeight

!define MUI_CUSTOMFUNCTION_GUIINIT NbtDarkGuiInit
!define MUI_CUSTOMFUNCTION_UNGUIINIT un.NbtDarkGuiInit

!macro NBT_APPLY_DARK_CHROME
  ; Enable Windows 10/11 immersive dark titlebar (attr 20 = Win10 20H1+/Win11, attr 19 = older Win10)
  System::Call 'dwmapi::DwmSetWindowAttribute(p $HWNDPARENT, i 20, *i 1, i 4)'
  System::Call 'dwmapi::DwmSetWindowAttribute(p $HWNDPARENT, i 19, *i 1, i 4)'

  ; Dark outer dialog & header background (#0B0D12)
  SetCtlColors $HWNDPARENT 0xF4F4F6 0x0B0D12

  ; Header white bar (1034), title (1037), subtitle (1038)
  GetDlgItem $0 $HWNDPARENT 1034
  SetCtlColors $0 0xF4F4F6 0x0B0D12
  GetDlgItem $0 $HWNDPARENT 1037
  SetCtlColors $0 0xF4F4F6 0x0B0D12
  GetDlgItem $0 $HWNDPARENT 1038
  SetCtlColors $0 0xA1A1AA 0x0B0D12

  ; Bottom branding text controls (1028, 1256)
  GetDlgItem $0 $HWNDPARENT 1028
  SetCtlColors $0 0x71717A 0x0B0D12
  GetDlgItem $0 $HWNDPARENT 1256
  SetCtlColors $0 0x71717A 0x0B0D12

  ; Horizontal divider lines (1035, 1036, 1045)
  GetDlgItem $0 $HWNDPARENT 1035
  SetCtlColors $0 0x222632 0x0B0D12
  GetDlgItem $0 $HWNDPARENT 1036
  SetCtlColors $0 0x222632 0x0B0D12
  GetDlgItem $0 $HWNDPARENT 1045
  SetCtlColors $0 0x222632 0x0B0D12

  ; Native Windows 10/11 dark-mode buttons (Next=1, Cancel=2, Back=3)
  GetDlgItem $0 $HWNDPARENT 1
  System::Call 'uxtheme::SetWindowTheme(p $0, w "DarkMode_Explorer", w "")'
  GetDlgItem $0 $HWNDPARENT 2
  System::Call 'uxtheme::SetWindowTheme(p $0, w "DarkMode_Explorer", w "")'
  GetDlgItem $0 $HWNDPARENT 3
  System::Call 'uxtheme::SetWindowTheme(p $0, w "DarkMode_Explorer", w "")'

  System::Call 'user32::RedrawWindow(p $HWNDPARENT, p 0, p 0, i 0x0585)'
!macroend

!macro NBT_APPLY_DARK_INNER_PAGE
  FindWindow $0 "#32770" "" $HWNDPARENT
  ${If} $0 != 0
    SetCtlColors $0 0xF4F4F6 0x0B0D12
    ; Status text ("解压缩: ...")
    GetDlgItem $1 $0 1006
    ${If} $1 != 0
      SetCtlColors $1 0xE4E4E7 0x0B0D12
    ${EndIf}
    ; "显示详情(D)" button
    GetDlgItem $1 $0 1027
    ${If} $1 != 0
      System::Call 'uxtheme::SetWindowTheme(p $1, w "DarkMode_Explorer", w "")'
    ${EndIf}
    ; Details log listview
    GetDlgItem $1 $0 1016
    ${If} $1 != 0
      System::Call 'uxtheme::SetWindowTheme(p $1, w "DarkMode_Explorer", w "")'
    ${EndIf}
    System::Call 'user32::RedrawWindow(p $0, p 0, p 0, i 0x0585)'
  ${EndIf}
!macroend

Function NbtDarkGuiInit
  !insertmacro NBT_APPLY_DARK_CHROME
FunctionEnd

Function un.NbtDarkGuiInit
  !insertmacro NBT_APPLY_DARK_CHROME
FunctionEnd

!macro NSIS_HOOK_PREINSTALL
  !insertmacro NBT_APPLY_DARK_INNER_PAGE
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro NBT_APPLY_DARK_INNER_PAGE
!macroend
