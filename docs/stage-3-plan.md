# Этап 3 — обработка писем и документов

**База:** PR #1, ветка `feature/imap-idle`. Архитектура: Tauri/Rust, React, SQLite. Дизайн не изменять.

## Аудит на 2026-12-14

- Миграция 0002 содержит `mail_messages`, `mail_locations`, `attachments`, `processing_jobs`. Рабочий цикл `process_selected_folders` сейчас выполняет только `mime`.
- Миграция 0003 уже содержит `documents`, `document_extractions`, `document_blocks`, `document_tables`, `document_cells`, `analysis_runs`; новой конкурирующей схемы не создавать.
- Миграция 0004 содержит `organizations`, `own_organizations`, `organization_identification`, `invoices`, `invoice_revisions`, `invoice_items`, `invoice_sources`, `delivery_terms`.
- Папки с `mode=process` обрабатываются фоново, `store` сохраняет полные оригиналы без автоматической обработки, остальные папки — метаданные/индекс. Новую обработку необходимо запускать только для разрешённых `process`-папок. Не расширять сохранение полных MIME без настройки.
- Последний подтверждённый зелёный запуск workflow: 49328509648 (2026-12-14); более новые на момент аудита были queued/in_progress. Run 49329305699 имеет failure при job cancelled: это не диагностированный тестовый регресс.
- Рабочее IMAP-перемещение использует native MOVE; на сервере запрещены Delete/EXPUNGE. Продолжить защищать от удаления/перемещения в Trash.

## Подробный план

1. **Baseline & safety.** Дождаться CI по актуальному HEAD; проверить тесты, миграции, FK integrity, настройки папок, переносы, MIME и отсутствие IMAP Delete/EXPUNGE. При подтверждённом регрессе исправить первым.
2. **ИНН.** Детерминированная проверка контрольных цифр 10/12, поиск в тексте и таблицах без склеивания несвязанных чисел, исключение `own_organizations`, запись кандидатов с происхождением в `organization_identification`. Подтверждение клиента отдельно от обнаружения: собственные реквизиты/несколько клиентов не должны автоматически давать ложного подтверждения.
3. **Извлечение документов.** Поддержать PDF, DOCX, XLSX, DOC, XLS; версионировать алгоритмы в `document_extractions`. Страницы/абзацы — `document_blocks`, таблицы/ячейки — `document_tables` и `document_cells`, locator JSON (лист, страница, строка, колонка). Исключить макросы и запуск содержимого документов; ограничить размеры/decompression, надёжно обрабатывать неверные/зашифрованные файлы. Для PDF без текстового слоя фиксировать OCR-required, НЕ выдумывать текст.
4. **Очередь.** Переиспользовать `processing_jobs` (kind/version/status/attempts/error) для MIME, extraction, identification. Атомарный claim, восстановление зависших running после restart, ограниченные retries/backoff и ручной повтор, запрет параллельной обработки одной версии. Обрабатывать только нужные папки и не удалять оригиналы.
5. **Источник истины.** Инкрементальная обработка уже сохранённых MIME и новых писем; результаты в SQLite с FK, idempotency, ревизиями и происхождением каждого ИНН.
6. **Счета 1С.** Различать входящую заявку и собственный отправленный счёт по контексту/отправителю/реквизитам. Номенклатуру заявок не сохранять. Для собственных счетов — `invoices`, `invoice_revisions`, `invoice_items`, `invoice_sources`, `delivery_terms`. Сохранять историю изменений даты, позиций, условий поставки и источников, не перезаписывать редакции. Не начинать финансовую отчётность.
7. **Передача этапу 4.** Локальный структурированный read-only payload: текст, таблицы, INN+evidence, OCR status, ссылки на attachments и счета. Не включать в payload пароли/секреты.
8. **Приёмка.** Fixtures всех 5 форматов (включая таблицы, сканы, повреждения), 10/12-значных ИНН и собственных организаций, неизвестных/двойственных клиентов, редактируемых счетов; тесты на идемпотентность, перезапуск, очереди, режимы папок, защиту IMAP. Плюс зелёный `cargo test --lib`, `cargo check`, `npx tsc --noEmit`, `npm run build`, macOS release build. До этого этап не считается завершённым.

## Начатая реализация

- В `src-tauri/src/inn.rs` добавлены checksum-валидация и базовое извлечение ИНН с unit-тестами; модуль подключён в `lib.rs`.
- Интеграция с очередью и SQLite, экстракторы и сценарии счетов ещё не выполнены.

**Статус:** IN PROGRESS. Переход на этап 4 только после полного CI и проверки функциональных требований.


## Актуализация 2026-12-16

- HEAD стабилизированной ветки: `d915124`. CI workflow run 49725889598 завершился success (pull_request, 2026-12-16).
- Создана рабочая ветка `feature/stage3-document-analysis` непосредственно от `d915124`, без merge устаревшей ветки и без изменений main.
- Из draft PR #2 перенесены только новые модуль `identification.rs` и включение в существующий MIME worker; существующие SQLite migrations 0002/0003/0004 и `inn.rs` сохранены.
- Дополнительно добавлен тест с SQLite in-memory: только `mode=process`, исключение собственной организации, отсутствие дублей при повторном запуске и статус pending.
- Следующий блок: проверить новый CI, затем extraction queue для документов (PDF/DOC/DOCX/XLS/XLSX), структуры blocks/tables/cells, ограничения безопасности и OCR-required; после экстракции расширить identification на вложения.
- Известные ограничения: текущая identification ищет ИНН только в text/plain MIME; выбор кандидата/контрагента не подтверждается автоматически. Новая ветка не считается протестированной, пока её собственный CI не завершится успешно.

### Spreadsheet extraction, first increment
CI #280 passed. Added calamine XLS/XLSX extraction with sheet and one-based cell coordinates, atomic persistence, selected-folder filtering, version deduplication and corrupt-file tests. Limits: 16 MiB compressed input and 200,000 cells checked after parsing; decompression and parser memory limits are not yet guaranteed. Failed extraction is terminal for this version until retry support is added. Formula metadata, typed values, real workbook fixtures, PDF/DOC/DOCX remain pending. Cargo.lock was later regenerated from GitHub Actions and committed in `89bcb70`; Rust CI now uses `--locked` (`1520531`).

## DOCX integration (2026-12-16)

- The DOCX extractor is registered as `docx`, with its own version `1`. Excel remains `spreadsheet` version `2`, and PDF remains version `1`.
- Only attachments in user-selected `mode=process` folders are extracted; `mode=store` does not automatically process documents.
- Retained attachments are read from `attachments`, and extraction results use existing `documents`, `document_extractions`, `document_blocks`, `document_tables` and `document_cells`. Word paragraph/table body order is recorded in locator JSON; cells retain one-based row/column coordinates and string values, including leading zeroes.
- A separate bounded document worker is scheduled outside the MIME work loop. Parsing occurs outside the database write transaction. Persisted extraction status and error are versioned, and a transactional eligibility check prevents repeated inserts for the same document/extractor/version under the single-worker model.
- Unit and integration coverage includes Cyrillic paragraphs and tables, empty paragraphs, Word line breaks, malformed/missing ZIP parts, oversized XML/content, selected-folder opt-in, repeated extraction, version upgrades, and SQLite foreign-key integrity.
- The initial DOCX parser and integration commits passed GitHub Actions (for example workflow [49736452945](https://github.com/etkshop/wooc/actions/runs/49736452945)); workflow [49736713698](https://github.com/etkshop/wooc/actions/runs/49736713698) also completed successfully. These runs precede the latest parser refinements and newly pinned lockfile.
- `Cargo.lock` regenerated from the CI runner and committed at `89bcb70`; `cargo check`, `cargo test --lib` and release build now use `--locked` from `1520531`. Final CI for this combined HEAD remains to be verified.

### Remaining limitations / next implementation blocks

1. Legacy binary DOC extraction is not implemented. Investigate lightweight local OLE/Word binary parsing before adding dependencies; do not invoke external programs or Office suites.
2. PDF text recovery requires validation against real Cyrillic PDFs. Table reconstruction and OCR are not implemented; blank pages only carry OCR-required metadata.
3. No durable attachment-level claim/retry/backoff scheduler exists yet. The document selector is persistent and versioned, but failed extraction records are terminal until a new algorithm version or explicit retry mechanism. Database-level uniqueness across extractors/versions should be enforced by an additive migration after checking existing duplicates.
4. DOCX parser does not resolve nested tables, merged cells, drawings or embedded objects. Its current behavior rejects nested tables rather than producing unreliable structured output.
5. Tests for actual legacy XLS samples, real Russian-language customer documents, larger mixed archives, and restart/recovery behavior remain outstanding.
6. Extend INN discovery to document text/cells and then implement deterministic commercial document classification and 1C invoice extraction. No LLM/external document analysis or automatic product-catalog insertion on stage 3.

`main` and stabilized IMAP branches remain untouched; new code is confined to the stage-3 feature branch.
