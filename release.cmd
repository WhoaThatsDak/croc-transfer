@echo off
rem Builds Croc Transfer, writes its SHA-256 checksum and publishes both as a GitHub release.
rem Needs GitHub's "gh" tool, signed in once with: gh auth login
rem Bump "version" in Cargo.toml before each new release.
setlocal
cd /d "%~dp0"

cargo build --release || exit /b 1

for /f "tokens=2 delims== " %%v in ('findstr /b "version" Cargo.toml') do set "VER=%%~v"
rem certutil prints a header and a footer (both contain ":") around the hash line
for /f "delims=" %%h in ('certutil -hashfile target\release\croc-transfer.exe SHA256 ^| findstr /v ":"') do set "HASH=%%h"
set "HASH=%HASH: =%"
> target\release\croc-transfer.exe.sha256 echo %HASH%  croc-transfer.exe

echo Version: v%VER%
echo SHA-256: %HASH%
if /i "%~1"=="--dry-run" exit /b 0

git push || exit /b 1
gh release create v%VER% target\release\croc-transfer.exe target\release\croc-transfer.exe.sha256 --title "Croc Transfer v%VER%" --notes "Download croc-transfer.exe and double-click it. SHA-256 of croc-transfer.exe: %HASH%" || exit /b 1
echo Released v%VER%.
