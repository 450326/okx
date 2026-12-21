@echo off
setlocal
cd /d "%~dp0"
call pnpm --dir frontend run build:android
exit /b %ERRORLEVEL%
