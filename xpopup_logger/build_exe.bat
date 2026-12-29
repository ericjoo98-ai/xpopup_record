@echo off
chcp 65001 >nul
cd /d "%~dp0.."

echo [*] Building single-file portable XPopupLogger.exe ...
python -m PyInstaller ^
  --noconfirm ^
  --clean ^
  --onefile ^
  --windowed ^
  --uac-admin ^
  --name XPopupLogger ^
  --paths "%cd%" ^
  --distpath "%cd%\dist" ^
  --workpath "%cd%\build" ^
  --specpath "%cd%\build" ^
  --exclude-module PIL ^
  --exclude-module fastapi ^
  --exclude-module flask ^
  --exclude-module numpy ^
  --exclude-module pandas ^
  "%cd%\xpopup_logger\main.py"

if %errorlevel% neq 0 (
    echo [X] Build failed!
    exit /b 1
)
echo [OK] Built: %cd%\dist\XPopupLogger.exe
