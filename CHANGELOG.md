# История изменений

Все заметные изменения проекта Chrome-Rust документируются в этом файле.

Формат основан на [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/),
версии следуют [Semantic Versioning](https://semver.org/lang/ru/).

## [Unreleased]

### Добавлено
- Каркас проекта на Rust (edition 2024), подключение Microsoft Edge WebView2 через `webview2-com`.
- Инфраструктура репозитория: лицензия MIT, `.gitignore`, `.gitattributes`, GitHub Actions для проверки качества, сборки Windows EXE и публикации релизов по тегам.
- Инструкция по выпуску релиза [docs/RELEASE.md](docs/RELEASE.md); CI сверяет тег с версией в `Cargo.toml`,
  собирает артефакт и ассеты релиза под одной версией и вырезает заметки из `CHANGELOG.md` без служебных ссылок.

## [0.1.0] — планируется

Первый рабочий выпуск: нативная панель, вкладки, навигация, история, закладки, сессия,
блокировка рекламы, загрузки WebView2, управление памятью и проверка на реальном приложении.

[Unreleased]: https://github.com/ytkajjj-lang/CHROME-RUST/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.1.0
