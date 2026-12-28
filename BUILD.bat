@echo off
setlocal
cd /d "%~dp0"
if exist "%~dp0.tools\cargo\bin\cargo.exe" (
  set "CARGO_HOME=%~dp0.tools\cargo"
  set "RUSTUP_HOME=%~dp0.tools\rustup"
  set "CARGO=%~dp0.tools\cargo\bin\cargo.exe"
  if exist "%~dp0.tools\mingw64\bin\dlltool.exe" set "PATH=%~dp0.tools\mingw64\bin;%PATH%"
) else (
  where cargo.exe >nul 2>&1
  if errorlevel 1 (
    echo Install Rust stable MSVC from rustup.rs before rebuilding.
    exit /b 1
  )
  set "CARGO=cargo.exe"
)
"%CARGO%" build --release --locked
if errorlevel 1 exit /b 1
copy /y "%~dp0target\release\QuestRust.exe" "%~dp0QuestRust.exe" >nul
exit /b %errorlevel%
