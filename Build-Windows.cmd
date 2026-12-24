@echo off
setlocal EnableExtensions DisableDelayedExpansion
pushd "%~dp0" || exit /b 1
set "TRIPLE=x86_64-pc-windows-msvc"
set "CARGO_TARGET_DIR=%CD%\target"
set "OUT=%CARGO_TARGET_DIR%\%TRIPLE%\release"
set "DOCS_RS="
set "GPUI_SHADERS_DIR="
set "AUDIOCPP_SKIP_LINK="
where cargo.exe >nul 2>nul || goto :norust
where cl.exe >nul 2>nul && goto :sdk
set "VSWHERE=%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe"
if not exist "%VSWHERE%" goto :nosdk
for /f "usebackq tokens=*" %%V in (`"%VSWHERE%" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath`) do set "VSROOT=%%V"
if not defined VSROOT goto :nosdk
call "%VSROOT%\Common7\Tools\VsDevCmd.bat" -arch=x64 -host_arch=x64 || goto :nosdk
:sdk
for %%F in (cl.exe link.exe rc.exe fxc.exe) do where %%F >nul 2>nul || goto :nosdk
if not defined LIBCLANG_PATH set "LIBCLANG_PATH=%ProgramFiles%\LLVM\bin"
if not exist "%LIBCLANG_PATH%\libclang.dll" goto :noclang
if not defined SLANG_DIR if exist "%CD%\tools\slang\include\slang.h" set "SLANG_DIR=%CD%\tools\slang"
if not defined SLANG_DIR if defined VULKAN_SDK set "SLANG_DIR=%VULKAN_SDK%"
if not exist "%SLANG_DIR%\include\slang.h" goto :noslang
set "PATH=%SLANG_DIR%\bin;%LIBCLANG_PATH%;%PATH%"
set "CFLAGS=%CFLAGS% /MT"
set "CXXFLAGS=%CXXFLAGS% /MT"
set "RUSTFLAGS=%RUSTFLAGS% -C target-feature=+crt-static"
echo [1/3] Checking the project and Dive...
cargo metadata --locked --format-version 1 --no-deps >nul || goto :failed
cargo test --locked --target %TRIPLE% -p jarvis-dive_exp --features freefall --lib || goto :failed
echo [2/3] Building Jarvis and Dive for Windows x64...
cargo build --locked --release --target %TRIPLE% -p jarvis-ui -p jarvis-dive_exp -p jarvis-island --bin island --features jarvis-dive_exp/freefall --bin jarvis-ui --bin jarvis_dive_exp || goto :failed
if not exist "%OUT%\audiocpp.dll" goto :noaudio
echo [3/3] Preparing the application...
set "DIST=%CD%\dist\Jarvis"
set "STAGE=%CD%\dist\.jarvis-stage-%RANDOM%-%RANDOM%"
set "OLD=%STAGE%-old"
if exist "%STAGE%" goto :failed
if exist "%OLD%" goto :failed
if exist "%DIST%" if not exist "%DIST%\Jarvis.exe" goto :failed
mkdir "%STAGE%" || goto :failed
if exist "%DIST%\." (
    xcopy "%DIST%\*" "%STAGE%\" /E /H /Y /I /Q >nul || goto :stagefail
)
copy /y "%OUT%\jarvis-ui.exe" "%STAGE%\Jarvis.exe" >nul || goto :stagefail
copy /y "%OUT%\island.exe" "%STAGE%\Jarvis Island.exe" >nul || goto :stagefail
copy /y "%OUT%\jarvis_dive_exp.exe" "%STAGE%\Jarvis Dive.exe" >nul || goto :stagefail
copy /y "%OUT%\*.dll" "%STAGE%\" >nul || goto :stagefail
if not exist "%STAGE%\commands.toml" copy /y "commands.toml" "%STAGE%\" >nul || goto :stagefail
for %%F in (LIVE.md DIVE.md PULSE.md JARVIS.md) do copy /y "%%F" "%STAGE%\" >nul || goto :stagefail
if exist "%DIST%\." (
    move "%DIST%" "%OLD%" >nul || goto :stagefail
)
move "%STAGE%" "%DIST%" >nul || goto :restore
if exist "%OLD%" rmdir /s /q "%OLD%"
echo Ready: "%DIST%\Jarvis.exe"
if /i "%~1"=="--run" start "" /D "%DIST%" "%DIST%\Jarvis.exe"
popd
exit /b 0
:restore
if exist "%OLD%" move "%OLD%" "%DIST%" >nul || echo Previous build retained at "%OLD%"
:stagefail
if exist "%STAGE%" rmdir /s /q "%STAGE%"
goto :failed
:norust
echo Install stable Rust MSVC via rustup and reopen this terminal.
goto :failed
:nosdk
echo Install Visual Studio C++ Build Tools, MSVC x64 and Windows SDK with rc and fxc.
goto :failed
:noclang
echo Install LLVM x64 or set LIBCLANG_PATH to the directory containing libclang.dll.
goto :failed
:noslang
echo Extract the Slang SDK to tools\slang or set SLANG_DIR. See PULSE.md.
goto :failed
:noaudio
echo Missing audiocpp.dll. Check AUDIOCPP_LIB_DIR and rebuild jarvis-core.
:failed
echo Build stopped. Existing applications were not replaced.
popd
if not defined CI pause
exit /b 1
