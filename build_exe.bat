@echo off
cd /d %~dp0
cargo tauri build
pause
