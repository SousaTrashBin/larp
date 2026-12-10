@echo off
rem Normal -Ports run with larp-bench.exe; the player's place is logged every 5 s (logs\where.log, "where:" lines).
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch.ps1" -Ports -Exe larp-bench.exe -EnvFile "%~dp0bin\where.env" -LogName where.log %*
