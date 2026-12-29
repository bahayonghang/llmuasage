@echo off
setlocal
if "%~1"=="" (
  echo Usage: build.cmd output-directory
  exit /b 2
)
set "OUT=%~f1"
if not exist "%OUT%\" mkdir "%OUT%"
if not exist "%OUT%\" exit /b 1
cd /d "%~dp0"
if not defined VCToolsInstallDir (
  for /f "usebackq tokens=*" %%i in (`"%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSROOT=%%i"
)
if not defined VCToolsInstallDir call "%VSROOT%\VC\Auxiliary\Build\vcvars64.bat" > nul
if errorlevel 1 exit /b 1
cl /nologo /EHsc /std:c++20 /O1 /W3 present.cpp /Fo"%OUT%\present.obj" /Fe"%OUT%\present.exe" /link advapi32.lib
if errorlevel 1 exit /b 1
cl /nologo /EHsc /std:c++20 /O1 /W3 synth.cpp /Fo"%OUT%\synth.obj" /Fe"%OUT%\synth.exe" /link advapi32.lib user32.lib dxgi.lib d3d11.lib dcomp.lib
