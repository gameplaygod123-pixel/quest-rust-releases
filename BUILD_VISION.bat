@echo off
setlocal
cd /d "%~dp0"
set "CV_SDK=%~dp0.tools\opencv-5.0.0\sdk\opencv\build"
set "CV_VC=%CV_SDK%\x64\vc16"
set "CV_OUT=%~dp0.tools\opencv-5.0.0"
if not exist "%CV_VC%\lib\opencv_world500.lib" (
  echo OpenCV 5.0.0 Windows SDK was not found in .tools\opencv-5.0.0\sdk
  exit /b 1
)
set "VS_ROOT=C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools"
if not exist "%VS_ROOT%\VC\Auxiliary\Build\vcvars64.bat" (
  for /f "usebackq tokens=*" %%I in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VS_ROOT=%%I"
)
call "%VS_ROOT%\VC\Auxiliary\Build\vcvars64.bat" >nul
if errorlevel 1 exit /b 1
cl /nologo /LD /O2 /EHsc /MD /std:c++17 /I"%CV_SDK%\include" "%~dp0native\vision_bridge.cpp" /Fo"%CV_OUT%\vision_bridge.obj" /link /LIBPATH:"%CV_VC%\lib" opencv_world500.lib /OUT:"%~dp0runtime\quest_opencv.dll" /IMPLIB:"%CV_OUT%\vision_bridge.lib"
if errorlevel 1 exit /b 1
exit /b 0
