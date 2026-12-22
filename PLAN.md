# План разработки HTTPatina

## Цель проекта

HTTPatina — асинхронный Rust HTTP-клиент/Engine для браузера Mandarin. Версия 0.1 предназначена для Windows x86_64 и должна поддерживать конкурентные запросы, отмену и потоковые HTTP-загрузки с прогрессом.

Код проекта пишется на Rust. Публичный API HTTPatina скрывает внутренний transport, чтобы backend можно было заменить после сравнительных тестов.

## Архитектурный контекст

Репозиторий Mandarin содержит прямой сетевой путь браузера в `mandarin/src/engine/navigation.rs`; сейчас он использует блокирующий `rsurl`. Первый целевой путь интеграции — этот модуль.

Отдельный Argus net-service использует Unix-ориентированные process/IPC API и не готов к целевой Windows-платформе. Его интеграция не входит в 0.1; вернуться к ней можно после Windows-порта process/IPC слоя.

## Принятые решения

- Целевая платформа 0.1 — Windows x86_64. Windows ARM64 и другие ОС пока не входят в объём.
- Лицензия — MIT; пользователь подтвердил её сохранение.
- Публичный API HTTPatina асинхронный и пригоден для конкурентного использования.
- HTTP-загрузки поддерживают потоковое чтение чанков и прогресс. Обычные страницы можно буферизовать.
- Запрос можно отменить. Отмена загрузки закрывает файл и удаляет неполный результат на стороне браузера; сам HTTPatina не пишет файлы.
- Таймауты: 10 секунд на соединение; 30 секунд общего времени для обычного запроса; 30 секунд бездействия для потоковой загрузки без общего ограничения длительности.
- Cookie store можно держать в общем экземпляре клиента HTTPatina. HTTP-кэш остаётся у браузера.
- Первая интеграция — прямой сетевой путь Mandarin. Unix-only Argus net-service пока не менять.
- По строгому требованию PureRust выбран экспериментальный `rustls-rustcrypto` без native C-кода. Пользователь принял его статус и ограничения для прототипа.

## TLS backend и его ограничения

Используются Reqwest 0.13.5 с `rustls-no-provider` и зафиксированный `rustls-rustcrypto = 0.1.0-pre.0`. RustCrypto provider автоматически устанавливается глобально при первом `ClientBuilder::build()`. Если Rustls provider уже установлен, HTTPatina возвращает `TlsProviderAlreadyInstalled`.

Это прототип, не production-рекомендация: upstream provider прямо предупреждает о неполной реализации и не рекомендует production usage; cipher suites ограничены, поэтому отдельные сайты могут не соединяться. Effective MSRV поднят до Rust 1.87. HTTPS probe к `https://example.com` завершился статусом 200 OK, но это только один endpoint и не доказывает широкую совместимость.

Windows x86_64 GNU и MSVC dependency trees проверены: в них отсутствуют `aws-lc-sys`, `aws-lc-rs`, `ring`, `openssl-sys`, `openssl`, `native-tls`, `cc` и `cmake`. Это проверка выбранных target/features; перед выпуском нужен повторный audit полного production graph и Windows runtime.

## Текущий статус реализации

Создан библиотечный crate с `Client`, `Request`, `Response`, заголовками, HTTP-ошибками, буферизованным и потоковым чтением, накопленным прогрессом, cancellation token, redirect policy, cookie store и таймаутами.

Проходят 3 unit-теста, 6 integration-тестов с локальным TCP HTTP-сервером и 2 doctest-примера; `cargo fmt --check` и `cargo clippy --all-targets --all-features -- -D warnings` проходят. `cargo check` прошёл для `x86_64-pc-windows-gnu` и `x86_64-pc-windows-msvc`; линковка тестовых бинарников прошла для GNU target. Windows-бинарники в Linux-среде не запускались.

## Этапы

### 1. Создать Cargo crate — готово

Создан библиотечный crate с MIT-лицензией, manifest, README и тестовыми проверками. MSRV — Rust 1.87. Windows x86_64 GNU и MSVC cross-check прошёл на уровне компиляции; тестовые бинарники слинкованы под GNU.

### 2. Реализовать Request/Response API — базовая реализация готова

Реализованы типы запроса и ответа, заголовки, status, ошибки, buffered body и streaming chunks. Есть примеры и тесты; расширенное покрытие методов и валидации заголовков остаётся полезным.

### 3. Добавить transport и управление запросами — реализовано, остаётся runtime-проверка

Подключён Reqwest/Rustls с experimental RustCrypto provider. Реализованы конкурентное выполнение, redirect policy, общий cookie store, connect/request/stream-idle timeouts и cancellation token. Локальные HTTP-сценарии проходят; один HTTPS handshake к публичному endpoint также проходит. Нужны дополнительные TLS-совместимость-тесты и реальный запуск на Windows.

### 4. Добавить потоковые загрузки и измерения — частично готово

Передаются chunks и накопленный прогресс; файловая система и UI остаются браузеру. Тесты проверяют известную и неизвестную длину, idle timeout и отмену. Benchmark против `rsurl` ещё не выполнен.

### 5. Подключить HTTPatina к Mandarin — не начато

Добавить crate как зависимость прямого сетевого слоя `mandarin/src/engine/navigation.rs`. Перевести загрузку страниц и форм поэтапно; сохранить обработку URL, charset, cookie sessions и пользовательские сообщения об ошибках. HTTP-cache и файловую запись загрузок не переносить в HTTPatina.

**Готово, когда:** навигация и загрузки работают в Windows-сборке Mandarin без изменения пользовательского поведения.

### 6. Подготовить выпуск — не начато

Документировать API, таймауты, отмену, cookie handling, TLS и Windows target. Решение о публикации в crates.io принять после стабилизации API и подтверждения TLS compatibility.

## Состав версии 0.1

- Async `Client` и `Request`/`Response` API для Windows x86_64.
- HTTP/HTTPS transport через Rustls и экспериментальный pure-Rust crypto provider.
- Конкурентные запросы через общий cloneable client.
- Буферизованное тело для страниц и потоковые chunks с прогрессом для загрузок.
- Per-request cancellation.
- Таймаут соединения 10 секунд; обычного запроса 30 секунд; бездействия потока 30 секунд.
- Redirects и опциональный общий cookie store.
- Тесты на локальном сервере и benchmark против `rsurl`.
- Интеграция сначала в прямой сетевой путь Mandarin.

## Не включать в MVP

- WASM, Fetch API и веб-страницы как целевую среду.
- Windows ARM64, Linux и macOS как целевые продукты (Linux используется для разработки и проверки).
- Собственную реализацию HTTP/1.1, HTTP/2 или TLS до сравнительных тестов.
- Перенос файловой системы и HTTP-кэша браузера в HTTPatina.
- Переписывание Unix-only IPC/process layer Argus под Windows.

## Остаётся решить — по одному вопросу

1. Публиковать ли crate в crates.io после стабилизации API?

## Следующие практические шаги

1. Расширить HTTPS compatibility tests минимум на разные типы сертификатных цепочек и cipher suites; отдельно проверить native Windows runtime.
2. Подготовить и выполнить интеграцию в Mandarin.
3. Сравнить производительность с `rsurl` и затем вернуться к решению о публикации.
