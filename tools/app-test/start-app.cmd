@echo off
set ONYXSCAN_FAKE=1
set ONYXSCAN_FAKE_AUTOSELECT=1
set ONYXSCAN_FAKE_IMAGES=C:\onyx\fakepages
for /d %%d in ("C:\Program Files (x86)\Microsoft\EdgeWebView\Application\1*") do set WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=%%d
start "" C:\onyx\onyxscan-app.exe
