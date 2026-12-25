# Setup EXE — Chrome-Rust CEF beta.2

Этот установщик упаковывает **точно** проверенный portable-релиз v0.1.0-beta.2, а не пересобирает другой Chromium. Исходный ZIP имеет SHA256 8e3faa2feb7412a287fb79c6d22c6f63a766036eab15f2372a7f4bacc0ee4fc7; он содержит нативный x64 Rust DLL, оригинальный sandbox bootstrap, CEF 158.0.7, runtime и лицензии. Установщик собирается штатным Inno Setup 6.7.1, уже установленным в Windows CI. Нет загрузки/установки компилятора или принятия SDK EULA.

Мастер интерактивный, без повышения прав, по умолчанию устанавливает эту версию в %LOCALAPPDATA%\Programs\Chrome-Rust\beta.2\browser. Поддерживается русская и английская локализация. Создаёт отдельный ярлык в меню «Пуск»; рабочий стол — по желанию. Не запускает браузер сам, не меняет браузер по умолчанию, не пишет в чужой профиль и не закрывает процессы. Папка должна быть новой пустой, чтобы исключить потерю чужих файлов и смешивание версий CEF.

Удаление версии через штатный деинсталлятор оставляет профиль %LOCALAPPDATA%\ChromeRust и пользовательские загрузки. Установщик содержит полный комплект, отдельные runtime DLL не удалять. Не запускать от администратора. Установщик не подписан.

Команда сборки в Windows PowerShell, установленный Inno Setup 6.7.1: .\installer\BUILD-SETUP.ps1 -Work "$env:TEMP\ChromeRust-Setup-Build" -Output "$PWD\dist\setup"

Публикация Setup EXE допускается только после реальной интерактивной установки на отдельном Windows runner, проверки установленного комплекта тем же native smoke (вкладки/навигация/CEF download SHA256/изолированная сессия), штатного удаления и проверки сохранности тестового профиля и загрузок. См. фактический статус [Installer CI](https://github.com/ytkajjj-lang/CHROME-RUST/actions). Это не ручная проверка YouTube или производительности на ПК пользователя.


## Beta.3 and later validated bundle

One installer template. BUILD-FROM-VERIFIED-ZIP.ps1 accepts a precise, independently verified CI ZIP and its SHA256 sidecar, validates the complete official runtime manifest before compilation, and writes version-specific Setup EXE/checksum. The native build job passes artifact **by exact ID**; a dedicated Windows runner tests the installed bundle and the actual interactive uninstall. The published beta.2 Setup remains tied to its already verified beta.2 portable release, never replaced. beta.3 uses its own versioned AppId, folder, and shortcut.
