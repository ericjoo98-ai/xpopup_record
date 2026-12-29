@echo off
chcp 65001 >nul
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
set "CARGO_TARGET_DIR=%LOCALAPPDATA%\xpopup_logger_rs_target"
cd /d "%~dp0"

echo [*] Building Rust release executable...
cargo build --release
if %errorlevel% neq 0 (
    echo [X] Build failed!
    exit /b 1
)

if not exist "..\dist" mkdir "..\dist"
copy /Y "%CARGO_TARGET_DIR%\release\xpopup_logger.exe" "..\dist\XPopupLogger_Rust.exe" >nul
echo [OK] Built: ..\dist\XPopupLogger_Rust.exe
