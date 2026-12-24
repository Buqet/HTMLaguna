# HTMLaguna

Асинхронная Rust HTTP-библиотека для браузера Mandarin. Первая версия ориентирована на Windows x86_64 и предоставляет конкурентные HTTP/HTTPS-запросы, отмену запросов и потоковое чтение ответов для загрузок.

HTMLaguna использует общий пул соединений; клонированные `Client` можно использовать из нескольких Tokio tasks. Обычный ответ можно буферизовать, а загрузки читать по chunks с накопленным прогрессом.

TLS backend — Reqwest `rustls-no-provider` с pure-Rust провайдером `rustls-rustcrypto` (`0.1.0-pre.0`). Провайдер устанавливается глобально при первом `ClientBuilder::build()`; если Rustls provider уже установлен, сборка клиента вернёт `TlsProviderAlreadyInstalled`.

**TLS остаётся экспериментальным.** Сам upstream предупреждает не использовать текущую версию в production: набор cipher suites неполный, поэтому совместимость с сайтами не гарантируется. Графы зависимостей для Windows x86_64 GNU и MSVC проверены на отсутствие AWS-LC, ring, OpenSSL, native-tls и C/C++ build tools; запуск на Windows пока не проверен.

## Быстрый старт

```rust,no_run
use HTMLaguna::{CancellationToken, Client, Request};

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let client = Client::builder().build()?;
let cancellation = CancellationToken::new();
let response = client
    .send(Request::get("https://example.com")?, &cancellation)
    .await?;
let status = response.status();
let body = response.into_bytes().await?;
println!("status: {status}, body: {} bytes", body.len());
# Ok(())
# }
```

## Потоковая загрузка

Для загрузки большого файла отметьте запрос как потоковый. HTMLaguna не пишет на диск: браузер обрабатывает chunks, сохраняет их и при необходимости отображает прогресс.

```rust,no_run
use HTMLaguna::{CancellationToken, Client, Request};

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let client = Client::builder().build()?;
let cancellation = CancellationToken::new();
let request = Request::get("https://example.com/archive.zip")?.streaming_response();
let mut response = client.send(request, &cancellation).await?;
while let Some(chunk) = response.next_chunk().await? {
    println!("{} bytes received; total: {:?}", chunk.progress.received, chunk.progress.total);
    // Write chunk.bytes to the destination file.
}
# Ok(())
# }
```

Чтобы прервать запрос, вызовите `cancel()` на том же `CancellationToken`. Отмена работает как при ожидании ответа, так и при чтении тела.

## Таймауты по умолчанию

- Установление соединения: 10 секунд.
- Обычный запрос: 30 секунд общего времени.
- Потоковый ответ: 30 секунд без новых данных; общего лимита времени нет.

Все значения можно переопределить через `Client::builder()`.

Минимальная версия Rust (MSRV): 1.87.

## Разработка

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
```

Локально проходят `fmt`, Clippy, 3 unit-теста, 6 интеграционных тестов и 2 теста документации. `cargo check` прошёл для `x86_64-pc-windows-gnu` и `x86_64-pc-windows-msvc`; тестовые бинарники слинкованы для GNU target. Windows-бинарники в Linux-среде не запускались.

Отдельный HTTPS probe через HTMLaguna к `https://example.com` прошёл (200 OK); это подтверждает handshake только с одним endpoint и не является тестом совместимости с широким набором серверов.

HTMLaguna распространяется под лицензией MIT. Поддерживаемая платформа версии 0.1 — Windows x86_64.
