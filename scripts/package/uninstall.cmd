@powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0install.ps1" -Remove %*
@if not defined LLMDESK_QUIET pause
