@echo off
set LECTOSCAN_FAKE=1
set LECTOSCAN_FAKE_AUTOSELECT=1
set LECTOSCAN_FAKE_IMAGES=C:\lecto\fakepages
for /d %%d in ("C:\Program Files (x86)\Microsoft\EdgeWebView\Application\1*") do set WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=%%d
start "" C:\lecto\lectoscan-app.exe
