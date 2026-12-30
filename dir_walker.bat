@echo off
setlocal
set "EXE=%~dp0target\release\dir_walker.exe"
if not exist "%EXE%" (
    cargo build --release --manifest-path "%~dp0Cargo.toml"
)
"%EXE%" %*
