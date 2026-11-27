@echo off
setlocal EnableExtensions DisableDelayedExpansion

rem Always build from this script's directory, even when launched elsewhere.
pushd "%~dp0"
if errorlevel 1 (
    echo ERROR: Could not open the project directory.
    exit /b 1
)

where cargo >nul 2>&1
if errorlevel 1 (
    echo ERROR: Cargo was not found. Install Rust and reopen your terminal.
    goto :failed
)

echo Building release executable...
cargo build --release --bin thumbnail-viewer --target-dir "%CD%\target"
if errorlevel 1 (
    echo ERROR: Build failed. The installed executable has not been changed.
    goto :failed
)

if not exist "%CD%\target\release\thumbnail-viewer.exe" (
    echo ERROR: Build output was not found in target\release.
    echo Check whether Cargo is configured to use a custom build target.
    goto :failed
)

if not exist "C:\tools\" (
    mkdir "C:\tools"
    if errorlevel 1 (
        echo ERROR: Could not create C:\tools. Check directory permissions.
        goto :failed
    )
)

echo Copying executable to C:\tools\thumbs.exe...
copy /Y "%CD%\target\release\thumbnail-viewer.exe" "C:\tools\thumbs.exe" >nul
if errorlevel 1 (
    echo ERROR: Copy failed. Close thumbs.exe if it is running and check directory permissions.
    goto :failed
)

echo Successfully built and installed C:\tools\thumbs.exe
popd
exit /b 0

:failed
popd
exit /b 1
