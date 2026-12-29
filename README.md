# Barabachka

Локальный почтовый клиент и CRM для B2B. Tauri 2, Rust, Next.js, SQLite. Основная ветка разработки: `feature/stage3-document-analysis`.

## Запуск разработки

Требуются Node.js 22, Rust 1.92+ и системные зависимости Tauri. На Windows — MSVC Build Tools и WebView2 Runtime, на macOS — Xcode Command Line Tools.

```sh
npm ci
npm exec --yes --package=@tauri-apps/cli@2 -- tauri dev
```

## Проверки

```sh
node --experimental-strip-types --test tests/*.test.mjs
npx next typegen
npm run typecheck
cargo test --manifest-path src-tauri/Cargo.toml --lib --locked
npm run build
```

## Windows x64 (тестовый установщик)

На Windows 11 с установленными средствами разработки:

```powershell
rustup default stable-x86_64-pc-windows-msvc
npm ci
npm exec --yes --package=@tauri-apps/cli@2 -- tauri build --bundles nsis
```

Результат: `src-tauri/target/release/bundle/nsis/`. Сборка без подписи предназначена для внутреннего тестирования, не для публичного распространения. OCR требует Tesseract 5, Poppler, rus/eng/osd traineddata и их DLL; см. `src-tauri/resources/ocr/README.md`. Без комплектных ресурсов проверять OCR отдельно. Секреты хранятся в системном хранилище, заново вводятся на другом компьютере. Базы разных компьютеров пока независимы. Не открывайте одну SQLite по сети.

Документация: [архитектура](ARCHITECTURE.md), [roadmap](ROADMAP.md).

[Приёмочное тестирование Windows](docs/windows-beta-acceptance.md) — установка без среды разработки, проверка рабочих сценариев и правила сохранности данных.
