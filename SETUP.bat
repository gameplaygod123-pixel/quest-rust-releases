@echo off
cd /d "%~dp0"
chcp 65001 >nul
"%~dp0QuestRust.exe" self-test
pause
