#Requires -Version 7.2
param(
    [Parameter(Mandatory)][string]$NsisDirectory,
    [Parameter(Mandatory)][string]$Output
)
$ErrorActionPreference = 'Stop'
# Tauri's PREINSTALL hook runs after the progress window is created. Use the
# generated template, changing only installer initialization and app shutdown.
$source = Get-Content -Raw -LiteralPath "$NsisDirectory/installer.nsi"
$split = $source.Split('Function un.onInit', [StringSplitOptions]::None)
$update = 'StrCpy $UpdateMode 1'
$running = '!insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"'
if ($split.Count -ne 2 -or $split[0].Split($update, [StringSplitOptions]::None).Count -ne 2 -or
    $split[0].Split($running, [StringSplitOptions]::None).Count -ne 2 -or
    !$source.Contains('!define INSTALLMODE "currentUser"') -or !$source.Contains('!define OUTFILE "nsis-output.exe"')) {
    throw 'Tauri NSIS template changed; review silent update and restart handling before release'
}
# Clients through 2.0.8 send /P /UPDATE. SetSilent must run inside .onInit.
$init = $split[0].Replace($update, "$update`n    SetSilent silent")
$wait = @'
${If} $UpdateMode = 1
    ; Allow tray, device sessions and the instance lock to close normally.
    ; Never kill a running copy just to replace the executable.
    StrCpy $R1 300
    ${Do}
      nsis_tauri_utils::FindProcessCurrentUser "${MAINBINARYNAME}.exe"
      Pop $R0
      ${IfThen} $R0 != 0 ${|} ${ExitDo} ${|}
      ${IfThen} $R1 = 0 ${|} Abort ${|}
      Sleep 100
      IntOp $R1 $R1 - 1
    ${Loop}
  ${Else}
    !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${EndIf}
'@
$script = $init.Replace($running, $wait) + 'Function un.onInit' + $split[1]
$script | Set-Content -LiteralPath "$NsisDirectory/droidpilot.nsi" -Encoding utf8
$compiler = Join-Path $env:LOCALAPPDATA 'tauri/NSIS/makensis.exe'
& $compiler /V2 /INPUTCHARSET UTF8 "$NsisDirectory/droidpilot.nsi"
if ($LASTEXITCODE) { throw "NSIS compilation failed: $LASTEXITCODE" }
Copy-Item -LiteralPath "$NsisDirectory/nsis-output.exe" -Destination $Output
