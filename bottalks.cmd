@echo off
setlocal
where node.exe >nul 2>&1
if errorlevel 1 (
  echo BotTalks needs Node.js 22.18 or newer from https://nodejs.org/
  pause
  exit /b 1
)
if not "%~1"=="" (
  node.exe "%~dp0bottalks.mjs" %*
  exit /b
)
node.exe "%~dp0bottalks.mjs" open
if errorlevel 1 (
  pause
  exit /b 1
)
