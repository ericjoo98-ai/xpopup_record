@echo off
chcp 65001 >nul
cd /d "%~dp0"

:: 관리자 권한 확인 — 없으면 UAC 승격으로 재실행
net session >nul 2>&1
if %errorlevel% neq 0 (
    powershell -NoProfile -Command "Start-Process -FilePath '%~f0' -Verb RunAs"
    exit /b
)

:: 콘솔 창 없이 GUI 실행 (pythonw 우선, 없으면 python)
where pythonw >nul 2>&1
if %errorlevel% equ 0 (
    start "" pythonw "%~dp0main.py"
) else (
    start "" python "%~dp0main.py"
)
