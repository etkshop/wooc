# Barabachka — фактическое состояние проекта

**Дата аудита:** 2026-12-17  
**Репозиторий:** https://github.com/etkshop/wooc  
**Рабочая ветка:** `feature/stage3-document-analysis`  
**Базовый проанализированный HEAD:** `6fa3d36bf0572ba7bcd16ad3f9f5a5ebe5b1fc53` (до исправлений аудита).  
**Статус:** этап 3 выполняется; готовность к продолжению с расширением функциональности заблокирована красным CI. Оценка по чтению кода и логам CI, не по локальному macOS E2E.

## Назначение и ограничения

Local-first почтовый B2B-клиент, CRM и обработчик документов для «ЭнергоТехКомплект». Почта является центром работы; клиенты, документы, история, полнотекстовый поиск и будущие AI-функции связаны с перепиской. Нельзя автоматически отправлять AI-черновики, выдумывать цены или удалять письма на IMAP-сервере без согласования. Секреты хранятся в macOS Keychain, остальные данные — в SQLite. Существующие локальные пользовательские данные и незакоммиченные правки не удалять.

## Стек и основные точки входа

- Tauri 2 + Rust (`src-tauri/src/lib.rs`), async IMAP, SMTP/lettre, rusqlite SQLite WAL, Keychain.
- Next.js 16 / React 19 / TypeScript (`src/app/page.tsx`, `src/app/components`); UI взаимодействует с backend через Tauri commands.
- SQLite: начальная схема и обновления до `PRAGMA user_version=16` находятся в `open_cache` в `lib.rs`, дополнительные миграции: `src-tauri/migrations/0002_mail_identity.sql`, `0003_document_analysis.sql`, `0004_organizations_invoices.sql`. Некоторые guards/очереди создаются при работе document worker, а не отдельной миграцией.
- Фоновые процессы: IMAP listener, MIME identification, document extraction, outgoing Sent reconciliation, client enrichment. Состояния UI и настройки сохраняются в SQLite, имеются миграции с legacy localStorage.
- CI: `.github/workflows/imap-check.yml`, macOS runner, Node 22, Rust, TS typecheck, cargo check/test, Next build, Rust release build.

## Наблюдаемые подсистемы (статус в коде, не пользовательская приёмка)

| Функция | Состояние / ограничения |
| --- | --- |
| IMAP, SMTP, многопочтовый UI | Реализовано; функциональная регрессия не выполнена в этом аудите |
| Флаги read/star/answered, IMAP IDLE, серверные MOVE | Реализовано; требуется проверка на mail.ru/Jino; защита от DELETE/EXPUNGE обязательна |
| Отправка, черновики, журнал операций | Реализовано; `outgoing_operations` хранит SMTP status, восстановление не выполняет повторную SMTP-отправку |
| Немедленное локальное отображение исходящих | Реализовано в коде, несовпадение `local-sent` с типом Folder исправляется отдельно |
| IMAP Sent reconciliation / APPEND | Реализовано; требуются серверные тесты на отсутствие повторных копий и устойчивость к таймаутам |
| Список писем, разговоры, панели, DnD | Реализованы базово; требуется ручная UX-приёмка |
| Папки: навигация, группировка, перетаскивание | Реализовано частично; серверный CRUD проверить отдельно |
| Поиск/FTS, пагинация | Существуют; полноценные комбинированные фильтры этапа 3 проверить |
| Карточка клиента / контакты | Реализовано частично; полноценная организация-центричная CRM этапа 4 не завершена |
| PDF | Текст страниц, optional local `pdftotext -layout`, OCR-required metadata; полноценного OCR нет |
| XLS/XLSX | Парсер calamine, таблицы/ячейки/формулы и ограничение размеров; реальные файлы требуют проверки |
| DOCX | Извлечение параграфов/таблиц; вложенные таблицы не поддерживаются |
| DOC (старый бинарный формат) | Нет подтверждённого extractor |
| Детерминированная идентификация ИНН | Реализована частично; требует контроля происхождения и ручного подтверждения |
| Счета 1С | Узкий PDF parser/revision storage; не считать универсальным распознаванием |
| HTML-редактор, HTML-подписи, шаблоны, правила | Не подтверждены как завершённые |
| AI Auto-Drafts / AI Search | Целевые этапы 6/7; нет подтверждения готовых конечных функций |

## Аудит CI (точный результат)

Workflow run [49968719285](https://github.com/etkshop/wooc/actions/runs/49968719285) на `6fa3d36` — `failure`:
1. `npx tsc --noEmit`: `src/app/page.tsx` не проходит типизацию из-за `folder: "local-sent"`, которого нет в `Folder` (`TS2322`, `TS2367`).
2. `cargo check --locked`: GitHub Actions сообщает, что `src-tauri/Cargo.lock` требует обновления. Компиляция и тесты Rust не стартовали.
3. `cargo test --lib --locked`, `npm run build`, `cargo build --release --locked` пропущены из-за ранних ошибок. Публиковать результат как «проверено/собрано» нельзя.

## Риски, требующие отдельной проверки

- **P0:** красный CI / несогласованный Cargo.lock; раздельно исправлять TS и lock, без массового обновления зависимостей.
- **P0:** отправка и восстановление: один SMTP call на операцию, недопустима повторная отправка, проверить точную сверку Message-ID и повторный APPEND на нестабильном IMAP.
- **P1:** `open_cache` выполняет инкрементальные миграции в `lib.rs`; некоторые новые таблицы создаются при старте workers. Проверить атомарность, версии, FK, индексирование и путь обновления с реальной БД.
- **P1:** быстрый `open_cache` при `user_version=16` пропускает отдельную валидацию runtime-created tables. Проверить старт после прерывания миграции.
- **P1:** `reclaim_storage` физически удаляет локальные оригиналы после серверной сверки. Операция должна оставаться исключительно явной и безопасной, без автоматического вызова.
- **P1:** document worker использует ограничение числа файлов и время lease, но гарантию ограниченной памяти всех парсеров и полноценную retry/backoff политику требуется проверить.
- **P1:** отправленные и серверные письма могут временно существовать одновременно; проверить логику dedup и принадлежность аккаунту.
- **P2:** крупные монолиты `src-tauri/src/lib.rs` (~176 KiB) и `src/app/page.tsx` (~70 KiB) увеличивают стоимость безопасных изменений. Рефакторить только по тестируемым границам.
- **P2:** CSP = null в Tauri config; до принятия HTML-редактора и AI-контента провести отдельную оценку изоляции HTML/iframe.
- **P2:** в README ещё исходный шаблон Next.js; документацию ориентировать на PROJECT/ROADMAP.

## Критерии готовности к дальнейшему этапу 3

1. Зелёный CI на **актуальном HEAD**, включая `tsc`, `cargo check --locked`, `cargo test --lib --locked`, `next build`, `cargo build --release --locked`.
2. Regression smoke: IMAP multi-account, flags and MOVE; отправка, draft и Sent с однократной SMTP-отправкой; отсутствие серверного удаления.
3. SQLite integrity: `PRAGMA integrity_check`, `PRAGMA foreign_key_check`, миграция старой базы; тесты очередей, дублей и restart.
4. На macOS проверить отображение, один скролл письма, диалог/панель клиента, редактирование настроек.
5. Только затем расширять этап 3 (папки, правила, метки, HTML-редактор/подписи, шаблоны, поиск), не дублируя существующий код.

## Локальные команды

```bash
git status --short
git switch feature/stage3-document-analysis
git pull --ff-only origin feature/stage3-document-analysis
npm ci
npx next typegen
npm run typecheck
npm run build
cd src-tauri
cargo check --locked
cargo test --lib --locked
cd ..
npm run tauri dev
```

**Важно:** при локальном изменении `src-tauri/Cargo.lock` сначала сохранить/сравнить diff, не выполнять `git reset --hard` и не затирать пользовательские изменения.  
См. также [ROADMAP.md](ROADMAP.md), [CHANGELOG.md](CHANGELOG.md), [docs/stage-3-plan.md](docs/stage-3-plan.md).

## Результат исправления CI — 2026-12-17

Коммит [`4a18da49`](https://github.com/etkshop/wooc/commit/4a18da49bb55152a701266e4a56fc73a95ed845e): исправлены тип `local-sent` в `Sidebar.tsx` и рассогласование `Cargo.lock`/`Cargo.toml` (удалён устаревший `tauri-plugin-log`, внесён точно установленный Cargo resolver diff). Workflow [49979437048](https://github.com/etkshop/wooc/actions/runs/49979437048) **success** на `4a18da49`: `npx tsc --noEmit`, `cargo check --locked`, `cargo test --lib --locked`, `npm run build`, `cargo build --release --locked` успешно. Это статическая/сборочная проверка на macOS CI, **не** E2E-проверка реальных почтовых серверов или миграции пользовательской базы. Указанный ранее CI failure относится к исходному HEAD и устранён на этом проверенном коммите. Любой последующий коммит документации или кода требует собственной проверки CI для нового HEAD.
