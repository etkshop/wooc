# Barabachka — оперативный журнал разработки

Дата фиксации: 2026-12-23. Ветка: feature/stage3-document-analysis.
Код текущего блока: `b914ac4` (+ docs-коммит с этим файлом). Полный backlog: ROADMAP.md. Правила: AGENTS.md.

## Последнее подтверждённое состояние
- Предыдущие CI #605–#607 относятся к старым SHA; на новом HEAD GitHub Actions не запускался.
- Локально после изменений 2026-12-23:
  - `node --experimental-strip-types --test tests/mail-hydration.test.mjs tests/mail-pages.test.mjs` — 35/35 pass, exit 0.
  - `npm run typecheck` — exit 0.
  - `cd src-tauri && cargo check --locked` — exit 0 (только существующий warning `find_inns` never used).
  - `cd src-tauri && cargo test --lib --locked` — 162 passed, 0 failed, 2 ignored, exit 0.
- Не перезапускались в этом блоке: `npm run build`, `cargo build --release --locked`, perf_bench, Windows target/CI, реальные IMAP/SMTP/Keychain/профиль. Ручная приёмка не изменилась и остаётся за пользователем.

## Реализовано в коде и проверено локально (2026-12-23)
- Почта / hydration: foreground-приоритет, promotion уже queued background-запроса без дубля, немедленная отмена queued stale-задач и смена локации, LRU/дедупликация/generation сохранены, ограничение фоновой очереди (64, вытеснение старейших stale), fairness burst против starvation. Метрики синтетического стенда: starts_before_promoted_bg 51→1 (только более новый foreground), queued после 40 bg + 20 invalidation 40→20, fg перед первым bg при serial-очереди 40→4, queued после 2000 bg 2000→64.
- Sent refresh/handoff: выделен `src/app/sentState.ts` (stale full/targeted ответы, замена только разрешённых копий, сохранение измеренных размеров вложений, handoff локальной копии с offline body/вложениями и сменой выбора); тесты race full/targeted, handoff, существующая серверная запись, старые ответы.
- CRM 4.1.1 DaData: явный opt-in `crm-dadata-auto-enabled` (по умолчанию выключен) в настройках интеграций; фоновый tick переведён на прямой `dadata::apply_suggestion` без вложенного соединения; частотный лимит 12 с, курсор и восстановление после перезапуска, экспоненциальный backoff ошибок 300→3600 с с повтором той же организации, отрицательный ответ/неоднозначный филиал — review без угадывания, точное совпадение ИНН/КПП, сохранение ручных полей/фактического адреса/связей, без авто-доменов и без авто-MOVE. Удалён старый небезопасный `enrich_clients`/`crm_enrich` (перезаписывал поля). Тесты добавлены.
- Windows-подготовка: `secrets.rs` поддерживает Windows Credential Manager (CredReadW/CredWriteW/CredDeleteW) для DaData, IMAP и SMTP-паролей; macOS Keychain не изменён. Безопасный предпросмотр вложения на Windows через ShellExecuteW только для whitelist документов/изображений (без .exe/скриптов). Код Windows не компилировался локально (нет Windows target), `windows-check` CI не запускался.
- Поиск по документам (этап 5): `search_cache_extended` ищет по `document_blocks`, `document_cells`, структурированным счетам (`invoices`/`invoice_sources`: номер, ИНН/КПП покупателя) и OCR-страницам; ранжирование +900; `SearchPage.sources` возвращает точные источники (account/folder/validity/uid, message_id, attachment/document/extraction, locator, excerpt, kind). Тесты на PDF/Excel-ячейку/счёт/OCR, границы цифровых токенов и исключение failed/rejected.
- OCR (этап 5, частично): миграция 21 (`ocr_runs`, `ocr_pages`, `ocr_blocks`, `ocr_edits`, триггер сброса negative client resolution). Локальный движок Tesseract 5 + pdftoppm: PNG/JPG/JPEG/TIFF и PDF-сканы с `ocr-required`, лимиты размера/страниц/строк/времени, SHA-256 хеш, дедупликация по хешу, версия/язык/движок, lease-recovery, 3 попытки, bounded background queue только для `process`-папок. TSV парсинг с координатами/confidence, ручная проверка `ocr_review_page` с аудитом `ocr_edits`, поиск учитывает только не-rejected текст, OCR участвует в client resolution. Тесты: SHA-векторы, TSV, дедупликация, failure/retry, review/audit. Ограничения: автоповорот только сохраняется в `rotation` (без физического поворота), многостраничный TIFF не делится, бинарники/tessdata не поставляются с приложением (ищутся локально / env `BARABACHKA_TESSERACT`, `BARABACHKA_PDFTOPPM`, `BARABACHKA_TESSDATA`), UI ручной проверки не добавлен, реальные образцы не проверялись.
- AI (этапы 6/7, частично): новый `ai.rs` с единым trait провайдера и только локальным детерминированным mock-провайдером (сеть не используется). Явный opt-in `ai-enabled` (по умолчанию off) в настройках. `ai_draft_reply`: контекст письма/треда/CRM/документов/OCR с источниками, запись в `analysis_runs`, черновик не отправляется автоматически, не выдумывает цены/наличие/сроки. `ai_search_mail`: безопасная детерминированная интерпретация NL-фильтров (даты, непрочитанные, вложения, важные, отправитель), вызов существующего параметризованного поиска, раздельные `facts`/`hypotheses`/`caveats`, точные источники, предупреждение об отсутствии достоверного статуса оплаты. UI: чекбокс AI в настройках интеграций и кнопка AI-черновика в inline-ответе. Тесты на opt-in, источники, отсутствие автоотправки, факты/гипотезы, payment caveat и безопасный ввод. Реальные AI API не подключались; UI AI-поиска не добавлен.

## Этап 5 — текущий блок (2026-12-23)
- OCR rotation/TIFF/UI (в коде, проверено локально): OSD-определение поворота (`Rotate:`) с попыткой коррекции через sips (macOS) или ImageMagick, многостраничный TIFF обрабатывается Tesseract постранично (TSV `page_num`, размеры страниц), `ocr_attachment_state`/`ocr_review_page` и панель проверки OCR в разделе «Документы» EmailView (просмотр страниц, confidence/поворот, редактирование текста, подтвердить/отклонить/вернуть в авто). `cargo test --lib --locked ocr::` — 6 passed; `npm run typecheck` — exit 0. Реальные образцы и Windows-ротатор не проверялись.
- Классификация/реквизиты/позиции (в коде, проверено локально): миграция 22 (`document_classifications`, `sales_requests.document_id`), новый `document_intel.rs` поверх существующих `document_extractions/document_blocks/document_cells`, OCR и `sales_request_items/sales_request_sources/sales_item_evidence/sales_request_revisions`. Классифицирует заявку/счёт/КП/договор/спецификацию по детерминированным признакам с reasons/confidence; извлекает номер, заказчика, срок поставки, ИНН/КПП/ОГРН только по явным меткам, позиции из таблиц (с cell_id) и текстовых строк (с block_id/excerpt), attributes_json (цена при явном наличии), revisions при изменении; идемпотентность по fingerprint; OCR-only источники без выдуманных block/cell id; команда `document_intel_get`; в EmailView «Документы» добавлена компактная панель «Анализ» (тип, уверенность, реквизиты, позиции и фрагменты-источники). `cargo test --lib --locked` — 167 passed, 0 failed, 2 ignored; `npm run typecheck` — exit 0.
- Источники поиска (в коде, проверено локально): `searchSources.ts` + панель «Источники в документах» в EmailList: файл, тип/локатор (OCR страница/поворот/уверенность, ячейка лист/строка/колонка, счёт номер/дата/ИНН, страница PDF) и excerpt; клик открывает соответствующее письмо; stale/пагинация объединяют источники без дублей. `node --experimental-strip-types --test tests/mail-pages.test.mjs` — 16 passed; typecheck exit 0. Реальные образцы/Windows остаются на приёмку.

## Остаток / следующий блок
1. Завершить этап 5: UI ручной проверки OCR, поворот/многостраничный TIFF, поставка Tesseract/PDFium/tessdata с приложением и проверка на реальных образцах; классификация заявок/КП/договоров/спецификаций и товары/цены/условия; provenance и редакции для коммерческих полей; постоянное локальное хранение важных коммерческих документов по режимам папок с возобновлением/дедупликацией.
2. Этапы 6/7: UI AI-поиска и истории; реальные провайдеры только после отдельного согласия на передачу данных; семантика/эмбеддинги и более полный NL-разбор; не ослаблять запрет автоотправки и выдумывания фактов.
3. Этап 8: безопасный экспорт/импорт/резервное восстановление профиля, CSP/HTML-безопасность, нагрузка 20k/100k, CPU/RAM/UI-метрики, release-сборка.
4. Windows: фактическая сборка/CI `windows-check`, проверка Credential Manager и предпросмотра на Windows; установщик/WebView2/DnD/фоновые сценарии.
5. Ручная приёмка: реальный профиль/миграция 17→18→19→20→21 на копии, Keychain, реальные IMAP/SMTP, провайдеры, Sent восстановление, UI 900/1100/1440/1920, темы, DnD, клавиатура.
6. Не включать без согласования: удаление/архивация/Trash/EXPUNGE, массовый auto-MOVE, POP3, многопользовательский режим, платные AI/DaData запросы в разработке.

## Блокеры / риски
- GitHub Actions на новом HEAD не запускался; Windows-код не проверен компилятором.
- OCR зависит от локальных Tesseract/pdftoppm (на dev macOS установлены); без них очередь фиксирует `ocr-engine-status` и не падает.
- Существующий warning `find_inns` never used не связан с изменениями.

## Формат обновления после блока
- HEAD / дата:
- Задачи и статус: запланировано / в коде / проверено / собрано / принято пользователем.
- Доказательство: команды, exit codes, CI SHA/run; метрики.
- Остаток / блокеры / следующий блок:
