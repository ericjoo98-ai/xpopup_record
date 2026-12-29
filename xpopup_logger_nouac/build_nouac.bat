@echo off
chcp 65001 >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\xpopup_logger_nouac_target"
cd /d "%~dp0"

echo [*] Building No-UAC Universal Win7+ (32-bit) Rust release executable...
rustup run 1.75.0-i686-pc-windows-gnu cargo build --release
if %errorlevel% neq 0 (
    echo [X] Build failed!
    exit /b 1
)

if not exist "..\dist" mkdir "..\dist"
if not exist "..\releases" mkdir "..\releases"
copy /Y "%CARGO_TARGET_DIR%\release\xpopup_logger_nouac.exe" "..\dist\XPopupLogger_NoUAC.exe" >nul
copy /Y "%CARGO_TARGET_DIR%\release\xpopup_logger_nouac.exe" "..\releases\XPopupLogger_NoUAC.exe" >nul
echo [OK] Built: ..\dist\XPopupLogger_NoUAC.exe
