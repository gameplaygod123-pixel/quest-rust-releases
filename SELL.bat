@echo off
chcp 65001 >nul
cd /d "%~dp0"
set "PY=%~dp0QuestRust.exe"
if not "%~1"=="" (
  "%PY%" sell %*
  exit /b %errorlevel%
)

:menu
cls
echo ============================================================
echo    ToySellBot - บอทขายผนึกวิญญาณ
echo ============================================================
echo   * เปิดหน้า "ตลาดซื้อขาย - ขาย" ในเกมให้เห็นตะแกรงไอเทมก่อน
echo ------------------------------------------------------------
echo   [1] ขายจริง - จอแรก (ขายจนเต็ม 20 ช่อง)
echo   [2] ขายจริง - ทุกเครื่อง "พร้อมกัน" (parallel เร็วสุด)
echo   [3] โหมดซ้อม (dry) - จอแรก  ^(ไม่กดขายจริง ปลอดภัย^)
echo   [4] ขายทดสอบแค่ 1 ชิ้น - จอแรก
echo   [8] ขายจริง - ทุกเครื่อง "ทีละจอ" (เรียงกัน)
echo ------------------------------------------------------------
echo   [5] ดูราคาที่ตั้งไว้ (config)
echo   [6] ดูของเต็มบนจอ + เซฟรูป (detect_seals)
echo   [7] เช็คเครื่อง MuMu ที่ต่ออยู่
echo   [0] ออก
echo ============================================================
set /p c=เลือกเมนู แล้วกด Enter:

if "%c%"=="1" ( "%PY%" sell & goto done )
if "%c%"=="2" ( "%PY%" sell --parallel & goto done )
if "%c%"=="3" ( "%PY%" sell --dry & goto done )
if "%c%"=="4" ( "%PY%" sell --once & goto done )
if "%c%"=="8" ( "%PY%" sell --all & goto done )
if "%c%"=="5" ( "%PY%" config & goto done )
if "%c%"=="6" ( "%PY%" detect --all --debug & goto done )
if "%c%"=="7" ( "%PY%" quest --list & goto done )
if "%c%"=="0" ( exit /b )
goto menu

:done
echo.
echo ------------------------------------------------------------
pause
goto menu
