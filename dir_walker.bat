@echo off
setlocal
set "ROOT=%~dp0"
cargo build --release --manifest-path "%ROOT%Cargo.toml"
if errorlevel 1 (
    echo.
    echo Build failed. See the errors above.
    pause
    exit /b 1
)
"%ROOT%target\release\dir_walker.exe" %*
