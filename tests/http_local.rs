use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use httpatina::{CancellationToken, Client, Error, Request};

fn serve_once(handler: impl FnOnce(TcpStream) + Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind local server");
    let address = listener.local_addr().expect("get local address");

    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));

        let mut request = Vec::new();
        let mut buffer = [0_u8; 512];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match stream.read(&mut buffer) {
                Ok(0) | Err(_) => return,
                Ok(count) => request.extend_from_slice(&buffer[..count]),
            }
        }
        handler(stream);
    });

    format!("http://{address}")
}

fn write_response(mut stream: TcpStream, body: &'static [u8]) {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .expect("write response headers");
    stream.write_all(body).expect("write response body");
}

#[tokio::test]
async fn buffered_get_reads_status_and_body() {
    let url = serve_once(|stream| write_response(stream, b"hello"));
    let client = Client::new().unwrap();
    let cancellation = CancellationToken::new();

    let response = client
        .send(Request::get(&url).unwrap(), &cancellation)
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(&response.into_bytes().await.unwrap()[..], b"hello");
}

#[tokio::test]
async fn cloned_client_can_run_requests_concurrently() {
    let first_url = serve_once(|stream| write_response(stream, b"one"));
    let second_url = serve_once(|stream| write_response(stream, b"two"));
    let client = Client::new().unwrap();
    let cancellation = CancellationToken::new();

    let (first, second) = tokio::join!(
        client.send(Request::get(&first_url).unwrap(), &cancellation),
        client.send(Request::get(&second_url).unwrap(), &cancellation),
    );

    assert_eq!(&first.unwrap().into_bytes().await.unwrap()[..], b"one");
    assert_eq!(&second.unwrap().into_bytes().await.unwrap()[..], b"two");
}

#[tokio::test]
async fn streaming_response_reports_cumulative_progress() {
    let url = serve_once(|mut stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhe")
            .unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(40));
        stream.write_all(b"llo").unwrap();
        stream.flush().unwrap();
    });
    let client = Client::builder()
        .stream_idle_timeout(Duration::from_secs(1))
        .build()
        .unwrap();
    let cancellation = CancellationToken::new();
    let request = Request::get(&url).unwrap().streaming_response();
    let mut response = client.send(request, &cancellation).await.unwrap();

    let mut received = Vec::new();
    let mut last_progress = 0;
    while let Some(chunk) = response.next_chunk().await.unwrap() {
        assert!(chunk.progress.received > last_progress);
        assert_eq!(chunk.progress.total, Some(5));
        last_progress = chunk.progress.received;
        received.extend_from_slice(&chunk.bytes);
    }
    assert_eq!(received, b"hello");
    assert_eq!(last_progress, 5);
}

#[tokio::test]
async fn streaming_response_without_content_length_has_unknown_total() {
    let url = serve_once(|mut stream| {
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
            )
            .unwrap();
        stream.flush().unwrap();
    });
    let client = Client::new().unwrap();
    let cancellation = CancellationToken::new();
    let request = Request::get(&url).unwrap().streaming_response();
    let mut response = client.send(request, &cancellation).await.unwrap();

    assert_eq!(response.content_length(), None);
    let chunk = response.next_chunk().await.unwrap().unwrap();
    assert_eq!(chunk.progress.received, 5);
    assert_eq!(chunk.progress.total, None);
    assert!(response.next_chunk().await.unwrap().is_none());
}

#[tokio::test]
async fn streaming_response_times_out_when_body_is_idle() {
    let url = serve_once(|mut stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\nConnection: close\r\n\r\n")
            .unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(250));
    });
    let client = Client::builder()
        .stream_idle_timeout(Duration::from_millis(40))
        .build()
        .unwrap();
    let cancellation = CancellationToken::new();
    let request = Request::get(&url).unwrap().streaming_response();
    let mut response = client.send(request, &cancellation).await.unwrap();

    assert!(matches!(
        response.next_chunk().await,
        Err(Error::StreamIdleTimeout(_))
    ));
}

#[tokio::test]
async fn cancellation_interrupts_stream_reading() {
    let url = serve_once(|mut stream| {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nx")
            .unwrap();
        stream.flush().unwrap();
        thread::sleep(Duration::from_millis(250));
    });
    let client = Client::new().unwrap();
    let cancellation = CancellationToken::new();
    let request = Request::get(&url).unwrap().streaming_response();
    let mut response = client.send(request, &cancellation).await.unwrap();

    assert!(response.next_chunk().await.unwrap().is_some());
    cancellation.cancel();
    assert!(matches!(response.next_chunk().await, Err(Error::Cancelled)));
}
