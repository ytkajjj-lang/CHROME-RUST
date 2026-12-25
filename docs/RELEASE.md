# Как выпустить релиз Chrome-Rust

Релиз собирается и публикуется автоматически в GitHub Actions. Вручную собирать EXE и
загружать файлы на GitHub не нужно: достаточно поставить тег `vX.Y.Z` на коммит в `main`.

## Что происходит по тегу `v*`

Workflow [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) запускается на push тега и
последовательно выполняет:

| Задача | Что делает | Результат |
|---|---|---|
| `quality` | `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` на `windows-latest` | без зелёной задачи дальше ничего не пойдёт |
| `build` | сверяет тег с `version` в `Cargo.toml`, собирает `cargo build --release --locked`, пакует zip и считает SHA256 | артефакт `Chrome-Rust-<версия>-windows-x64` |
| `release` | берёт секцию `## [<версия>]` из `CHANGELOG.md` и публикует GitHub Release | релиз с zip и `checksums.txt` |

Состав релиза:

- `Chrome-Rust-<версия>-windows-x64.zip` — `chrome-rust.exe`, `README.md`, `CHANGELOG.md`,
  `LICENSE`, при наличии `TEST_REPORT.md`;
- `checksums.txt` — размер EXE и SHA256 для EXE и ZIP;
- текст релиза — раздел версии из `CHANGELOG.md`.

## Пошагово

### 1. Убедиться, что `main` зелёный

```powershell
gh run list --branch main --limit 5
```

Последний запуск CI на `main` должен быть `completed / success`. Красный CI — стоп: релиз
всё равно не соберётся (задача `build` зависит от `quality`).

### 2. Выбрать версию по SemVer

- `0.x.y` — пока проект в разработке;
- `MAJOR` — несовместимые изменения поведения или формата файлов сессии;
- `MINOR` — новые возможности;
- `PATCH` — исправления без новых возможностей.

### 3. Обновить версию в `Cargo.toml` и `Cargo.lock`

```powershell
# Cargo.toml: version = "0.2.0"
cargo check          # Cargo сам обновит запись о пакете в Cargo.lock
git diff Cargo.toml Cargo.lock
```

`Cargo.lock` обязателен: сборка идёт с `--locked`, и при расхождении версий между
`Cargo.toml` и `Cargo.lock` задача `build` упадёт с ошибкой «the lock file needs to be updated».

### 4. Обновить `CHANGELOG.md`

Перенести накопленное из `## [Unreleased]` в новый раздел, дата — ISO (`ГГГГ-ММ-ДД`):

```markdown
## [Unreleased]

## [0.2.0] — 2026-01-15

### Добавлено
- ...

### Исправлено
- ...
```

И поправить ссылки в конце файла:

```markdown
[Unreleased]: https://github.com/ytkajjj-lang/CHROME-RUST/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/ytkajjj-lang/CHROME-RUST/releases/tag/v0.2.0
```

Заголовок раздела должен быть ровно `## [0.2.0]` (без `v`): из него CI вырезает текст релиза.

### 5. Локально прогнать те же проверки, что в CI

```powershell
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release --locked
.\target\release\chrome-rust.exe
```

### 6. Влить подготовку в `main`

```powershell
git add Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "chore(release): v0.2.0"
git push origin <ветка>
gh pr create --fill --base main
gh pr merge --merge --delete-branch
```

CI на pull request должен быть зелёным до merge.

### 7. Поставить тег на `main` и запушить его

```powershell
git checkout main
git pull --ff-only
git tag -a v0.2.0 -m "Chrome-Rust v0.2.0"
git push origin v0.2.0
```

Именно push тега запускает сборку релиза. Тег должен указывать на коммит, уже лежащий в `main`,
а `version` в `Cargo.toml`/`Cargo.lock` — совпадать с тегом без префикса `v` (CI проверяет это
явно и падает с понятным сообщением при расхождении).

### 8. Дождаться и проверить релиз

```powershell
gh run list --limit 3                 # или: gh run watch <run-id>
gh release view v0.2.0
gh release download v0.2.0 --dir out
Get-FileHash out\Chrome-Rust-0.2.0-windows-x64.zip -Algorithm SHA256
```

Сверьте хеш с `checksums.txt`, распакуйте zip и запустите EXE на чистой Windows 10/11 с
WebView2 Runtime.

## Если что-то пошло не так

| Симптом | Причина и решение |
|---|---|
| `quality` падает на clippy | поправить предупреждения (в CI они ошибки) и перевыпустить тег |
| «Тег v0.2.0 не совпадает с version … в Cargo.toml» | версия в `Cargo.toml`/`Cargo.lock` не обновлена или тег поставлен не на тот коммит |
| «the lock file needs to be updated» | забыли `cargo check` после смены версии → обновить `Cargo.lock` и перевыпустить тег |
| «Unable to find any artifacts» | артефакт собирался другой версией: тег и `Cargo.toml` разошлись |
| Релиз опубликован с неверными заметками | в `CHANGELOG.md` нет заголовка `## [<версия>]` — CI подставил заглушку |

Перевыпуск тега (пока релиз не опубликован):

```powershell
git push origin :refs/tags/v0.2.0     # удалить тег на сервере
git tag -d v0.2.0                     # и локально
git tag -a v0.2.0 -m "Chrome-Rust v0.2.0"
git push origin v0.2.0
```

Если релиз уже опубликован, но в нём ошибка: удалить релиз и тег, исправить, поставить тег
заново.

```powershell
gh release delete v0.2.0 --yes
```

## Чек-лист перед тегом

- [ ] CI на `main` зелёный;
- [ ] `version` в `Cargo.toml` и `Cargo.lock` совпадает с будущим тегом;
- [ ] в `CHANGELOG.md` есть раздел `## [<версия>]` с датой и заполненными пунктами;
- [ ] ссылки `[Unreleased]` и `[<версия>]` в конце `CHANGELOG.md` обновлены;
- [ ] локально пройдены `fmt`, `clippy`, `test`, `build --release --locked`;
- [ ] тег поставлен на коммит в `main` и запушен (`git push origin vX.Y.Z`);
- [ ] после публикации: ассеты на месте, SHA256 сходится, EXE запускается.
