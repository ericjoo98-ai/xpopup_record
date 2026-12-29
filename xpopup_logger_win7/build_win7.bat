@echo off
chcp 65001 >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\xpopup_logger_win7_target"
cd /d "%~dp0"

echo [*] Building Windows 7 compatible 32-bit Rust release executable...
rustup run 1.75.0-i686-pc-windows-gnu cargo build --release
if %errorlevel% neq 0 (
    echo [X] Build failed!
    exit /b 1
)

if not exist "..\dist" mkdir "..\dist"
copy /Y "%CARGO_TARGET_DIR%\release\xpopup_logger_win7.exe" "..\dist\XPopupLogger_Win7.exe" >nul
echo [OK] Built: ..\dist\XPopupLogger_Win7.exe
