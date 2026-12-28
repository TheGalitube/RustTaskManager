@echo off
rem Gives Ctrl+Shift+Esc back to the Windows Task Manager.
rem Works without RustTaskManager, even if its files are gone.
rem   /check   only show the current state, change nothing
rem Asks for administrator rights by itself.
setlocal EnableExtensions DisableDelayedExpansion
set "REG=%SystemRoot%\System32\reg.exe"
set "IFEO=HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe"
set "STATE=HKLM\SOFTWARE\RustTaskManager\Integration"

"%REG%" query "%IFEO%" /v Debugger /reg:64 >nul 2>&1
if errorlevel 1 (
  echo The Windows Task Manager is not replaced. Nothing to do.
  set "RC=0" & goto :end
)
"%REG%" query "%IFEO%" /v Debugger /reg:64 | "%SystemRoot%\System32\findstr.exe" /i /c:"\RustTaskManager.exe" >nul
if errorlevel 1 (
  echo Another program replaces Task Manager. It is left alone:
  "%REG%" query "%IFEO%" /v Debugger /reg:64
  set "RC=3" & goto :end
)
if /i "%~1"=="/check" (
  echo RustTaskManager replaces the Windows Task Manager:
  "%REG%" query "%IFEO%" /v Debugger /reg:64
  set "RC=1" & goto :end
)

rem fltmc needs administrator rights and, unlike "net session", no running service.
"%SystemRoot%\System32\fltmc.exe" >nul 2>&1
if not errorlevel 1 goto :admin
rem Started normally: ask Windows for administrator rights and run again in a new window.
if /i "%~1"=="/elevated" goto :noadmin
set "SELF=%~f0"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -Command "try { Start-Process -FilePath $env:SELF -ArgumentList '/elevated' -Verb RunAs -ErrorAction Stop } catch { exit 5 }"
if not errorlevel 1 exit /b 0
:noadmin
echo Administrator rights are needed. Please right-click this file and choose "Run as administrator".
set "RC=5" & goto :end

:admin

rem Put back a replacement that was active before ours, otherwise remove the value.
set "OLDTYPE=" & set "OLD="
for /f "tokens=1,2,*" %%a in ('%REG% query "%STATE%" /v PreviousDebugger /reg:64 2^>nul') do (
  if /i "%%a"=="PreviousDebugger" (set "OLDTYPE=%%b" & set "OLD=%%c")
)
if not defined OLD goto :remove
rem Delayed expansion, so that characters like ^& in the old command stay untouched.
setlocal EnableDelayedExpansion
set "OLD=!OLD:"=\"!"
"%REG%" add "%IFEO%" /v Debugger /t %OLDTYPE% /d "!OLD!" /f /reg:64 >nul
endlocal
goto :verify
:remove
"%REG%" delete "%IFEO%" /v Debugger /f /reg:64 >nul
:verify
"%REG%" query "%IFEO%" /v Debugger /reg:64 2>nul | "%SystemRoot%\System32\findstr.exe" /i /c:"\RustTaskManager.exe" >nul
if not errorlevel 1 (
  echo The change was refused. See RECOVERY.md for the manual steps.
  set "RC=1" & goto :end
)
"%REG%" delete "%STATE%" /f /reg:64 >nul 2>&1
echo Done. Ctrl+Shift+Esc opens the Windows Task Manager again.
set "RC=0"
:end
if /i not "%~1"=="/check" pause
exit /b %RC%
