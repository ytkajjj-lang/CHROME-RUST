# Chrome-Rust · beta

Это постоянная страница beta-канала. Все выпуски имеют собственные версии и теги; предыдущие файлы не заменяются. Актуальная запись канала для автоматической проверки: [release-channel.json](release-channel.json).

**Текущий опубликованный и проверенный выпуск:** [0.1.0-beta.7](https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0-beta.7).
- Windows x64: [Setup EXE](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/Chrome-Rust-CEF-0.1.0-beta.7-Setup-x64.exe) · [ZIP](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/Chrome-Rust-CEF-0.1.0-beta.7-windows-x64.zip)
- Windows x86 (32-битное приложение): [Setup EXE](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/Chrome-Rust-CEF-0.1.0-beta.7-Setup-x86.exe) · [ZIP](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/Chrome-Rust-CEF-0.1.0-beta.7-windows-x86.zip)

- Linux x86_64/X11: [preview tar.gz](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/Chrome-Rust-CEF-0.1.0-beta.7-linux-x64-preview.tar.gz) · [SHA-256](https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.7/SHA256SUMS-linux-x64.txt) · [инструкции](LINUX-PREVIEW.md). Проверен на Ubuntu 24.04 X11 с нативными настройками/закладками/локальной opt-in историей; без полного паритета Windows. Linux обновляется вручную, JSON содержит только Windows пакеты.

Windows beta.7 исправляет отдельную верхнюю системную полосу. Проверены настоящие x64/x86 пакеты на Windows Server 2022 и 2025, реальная установка/удаление, 0 px верхнего nonclient отступа в обычном окне. Физические Windows 10/11 и смешанный DPI мониторов в облаке не проверены.

Для других ОС и архитектур проверенных публичных beta-пакетов пока нет. Список тестов и ограничения находятся в [TEST_REPORT.md](TEST_REPORT.md). Архив прежних версий: [Releases](https://github.com/ytkajjj-lang/CHROME-RUST/releases).

Перед запуском сверьте SHA-256 скачанного файла с записью канала и опубликованным SHA-256 соответствующего релиза. Сверка хеша не удостоверяет личность издателя; beta может быть неподписанной. Не отключайте системную защиту ради её запуска. Браузер проверяет только метаданные и файл контрольной суммы по явной команде либо с согласия при запуске. Он не загружает и не запускает установщик автоматически.

Новый тег и файлы публикуются только после проверки точных артефактов каждой заявленной платформы. Обновляйте эту страницу и JSON после публикации, а не до неё. Не переносите теги и не переписывайте ранее опубликованные файлы.
