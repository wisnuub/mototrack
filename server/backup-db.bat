@echo off
set PGPASSWORD=mototrack_local_dev
for /f %%i in ('powershell -NoProfile -Command "Get-Date -Format yyyy-MM-dd_HHmmss"') do set STAMP=%%i
"C:\Program Files\PostgreSQL\16\bin\pg_dump.exe" -U mototrack_app -h 127.0.0.1 -d mototrack -F c -f "C:\Users\Wisnu\mototrack\server\backups\mototrack_%STAMP%.dump"
forfiles /p "C:\Users\Wisnu\mototrack\server\backups" /m *.dump /d -14 /c "cmd /c del @path" 2>nul
