//! HTTPatina is an asynchronous HTTP client for the Mandarin browser.
//!
//! It provides a small transport-independent API over a pooled HTTP client.
//! A [`Client`] is cheap to clone and can be shared by concurrent tasks.
//!
//! # Buffered request
//!
//! ```no_run
//! use httpatina::{CancellationToken, Client, Request};
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::builder().build()?;
//! let cancellation = CancellationToken::new();
//! let response = client
//!     .send(Request::get("https://example.com")?, &cancellation)
//!     .await?;
//! let body = response.into_bytes().await?;
//! println!("{} bytes", body.len());
//! # Ok(())
//! # }
//! ```
//!
//! # Streaming request
//!
//! ```no_run
//! use httpatina::{CancellationToken, Client, Request};
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::builder().build()?;
//! let cancellation = CancellationToken::new();
//! let request = Request::get("https://example.com/archive.zip")?.streaming_response();
//! let mut response = client.send(request, &cancellation).await?;
//! while let Some(chunk) = response.next_chunk().await? {
//!     println!("received {} bytes", chunk.progress.received);
//!     // The browser owns the destination file and writes `chunk.bytes` there.
//! }
//! # Ok(())
//! # }
//! ```

use std::pin::Pin;
use std::sync::OnceLock;
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
pub use http::header;
pub use http::header::{HeaderMap, HeaderName, HeaderValue};
pub use http::{Method, StatusCode};
pub use tokio_util::sync::CancellationToken;
pub use url::Url;

use reqwest::redirect::Policy;

/// HTTPatina errors returned while building or executing requests.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The supplied URL is malformed or uses a scheme other than HTTP/HTTPS.
    #[error("invalid HTTP URL: {0}")]
    InvalidUrl(String),
    /// A header name or value is invalid.
    #[error("invalid HTTP header: {0}")]
    InvalidHeader(String),
    /// The request was cancelled by its caller.
    #[error("request cancelled")]
    Cancelled,
    /// The request timed out while waiting for response headers.
    #[error("request timed out after {0:?}")]
    RequestTimeout(Duration),
    /// A Rustls crypto provider was installed before HTTPatina initialized.
    #[error("a Rustls crypto provider was already installed before HTTPatina initialization")]
    TlsProviderAlreadyInstalled,
    /// No response body data arrived before the configured stream idle timeout.
    #[error("response stream idle timeout after {0:?}")]
    StreamIdleTimeout(Duration),
    /// The underlying transport failed.
    #[error("HTTP transport error: {0}")]
    Transport(#[from] reqwest::Error),
}

/// HTTP methods, statuses, and header types accepted by HTTPatina.
pub mod types {
    pub use http::header::{HeaderMap, HeaderName, HeaderValue};
    pub use http::{Method, StatusCode};
    pub use url::Url;
}

/// How a request response should be consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ResponseMode {
    #[default]
    Buffered,
    Streaming,
}

/// An HTTP request ready to be sent by [`Client`].
#[derive(Debug, Clone)]
pub struct Request {
    method: Method,
    url: Url,
    headers: HeaderMap,
    body: Option<Bytes>,
    response_mode: ResponseMode,
}

impl Request {
    /// Create a request from an HTTP method and URL.
    pub fn new(method: Method, url: &str) -> Result<Self, Error> {
        let url = Url::parse(url).map_err(|error| Error::InvalidUrl(error.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Error::InvalidUrl(format!(
                "unsupported URL scheme `{}`",
                url.scheme()
            )));
        }

        Ok(Self {
            method,
            url,
            headers: HeaderMap::new(),
            body: None,
            response_mode: ResponseMode::Buffered,
        })
    }

    /// Create a GET request.
    pub fn get(url: &str) -> Result<Self, Error> {
        Self::new(Method::GET, url)
    }

    /// Create a POST request with a buffered body.
    pub fn post(url: &str, body: impl Into<Bytes>) -> Result<Self, Error> {
        Ok(Self::new(Method::POST, url)?.body(body))
    }

    /// Add or replace a request header.
    pub fn header(mut self, name: &str, value: &str) -> Result<Self, Error> {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| Error::InvalidHeader(error.to_string()))?;
        let value = HeaderValue::from_str(value)
            .map_err(|error| Error::InvalidHeader(error.to_string()))?;
        self.headers.insert(name, value);
        Ok(self)
    }

    /// Replace all request headers.
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers = headers;
        self
    }

    /// Set a buffered request body.
    pub fn body(mut self, body: impl Into<Bytes>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Use streaming-response timeouts rather than the total page-request timeout.
    ///
    /// The response body then uses the configured idle timeout between chunks and has
    /// no fixed overall time limit. This is intended for downloads.
    pub fn streaming_response(mut self) -> Self {
        self.response_mode = ResponseMode::Streaming;
        self
    }

    /// Return the request method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    /// Return the request URL.
    pub fn url(&self) -> &Url {
        &self.url
    }
}

/// Timeout and client settings.
#[derive(Debug, Clone)]
pub struct ClientBuilder {
    connect_timeout: Duration,
    request_timeout: Duration,
    stream_idle_timeout: Duration,
    redirect_limit: usize,
    user_agent: String,
    cookie_store: bool,
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            stream_idle_timeout: Duration::from_secs(30),
            redirect_limit: 10,
            user_agent: String::from("HTTPatina/0.1"),
            cookie_store: true,
        }
    }
}

impl ClientBuilder {
    /// Set the maximum time allowed to establish a connection.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Set the total timeout for buffered page requests.
    pub fn request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Set the maximum interval with no data between streamed response chunks.
    pub fn stream_idle_timeout(mut self, timeout: Duration) -> Self {
        self.stream_idle_timeout = timeout;
        self
    }

    /// Set the maximum number of redirects to follow.
    pub fn redirect_limit(mut self, limit: usize) -> Self {
        self.redirect_limit = limit;
        self
    }

    /// Set the User-Agent header used when a request does not override it.
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = user_agent.into();
        self
    }

    /// Enable or disable the cookie store shared by clones of this client.
    pub fn cookie_store(mut self, enabled: bool) -> Self {
        self.cookie_store = enabled;
        self
    }

    /// Build a pooled HTTP client.
    ///
    /// The first call installs HTTPatina's experimental RustCrypto TLS provider globally.
    /// If a Rustls provider was installed first, this returns
    /// [`Error::TlsProviderAlreadyInstalled`].
    pub fn build(self) -> Result<Client, Error> {
        ensure_rustls_provider()?;

        let inner = reqwest::Client::builder()
            .connect_timeout(self.connect_timeout)
            .redirect(Policy::limited(self.redirect_limit))
            .user_agent(&self.user_agent)
            .cookie_store(self.cookie_store)
            .build()?;

        Ok(Client {
            inner,
            request_timeout: self.request_timeout,
            stream_idle_timeout: self.stream_idle_timeout,
        })
    }
}

fn ensure_rustls_provider() -> Result<(), Error> {
    static PROVIDER_INSTALLED: OnceLock<bool> = OnceLock::new();

    if *PROVIDER_INSTALLED.get_or_init(|| rustls_rustcrypto::provider().install_default().is_ok()) {
        Ok(())
    } else {
        Err(Error::TlsProviderAlreadyInstalled)
    }
}

/// A pooled HTTP client. Clones share the connection pool and cookie store.
#[derive(Clone)]
pub struct Client {
    inner: reqwest::Client,
    request_timeout: Duration,
    stream_idle_timeout: Duration,
}

impl Client {
    /// Start configuring a client.
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }

    /// Build a client with default settings.
    pub fn new() -> Result<Self, Error> {
        Self::builder().build()
    }

    /// Send a request. Multiple calls on cloned clients may run concurrently.
    ///
    /// Cancelling `cancellation` interrupts connection/response waiting. The returned
    /// response keeps the same token and checks it while reading each body chunk.
    pub async fn send(
        &self,
        request: Request,
        cancellation: &CancellationToken,
    ) -> Result<Response, Error> {
        let response_mode = request.response_mode;
        let mut builder = self
            .inner
            .request(request.method, request.url)
            .headers(request.headers);

        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let send = match response_mode {
            ResponseMode::Buffered => builder.timeout(self.request_timeout).send(),
            ResponseMode::Streaming => builder.send(),
        };

        let response = tokio::select! {
            _ = cancellation.cancelled() => return Err(Error::Cancelled),
            result = tokio::time::timeout(self.request_timeout, send) => match result {
                Err(_) => return Err(Error::RequestTimeout(self.request_timeout)),
                Ok(result) => result?,
            },
        };

        let status = response.status();
        let headers = response.headers().clone();
        let url = response.url().clone();
        let content_length = response.content_length();
        let stream = response.bytes_stream();

        Ok(Response {
            status,
            headers,
            url,
            body: BodyStream {
                stream: Box::pin(stream),
                cancellation: cancellation.clone(),
                idle_timeout: self.stream_idle_timeout,
                content_length,
                received: 0,
                finished: false,
            },
        })
    }
}

/// A response containing metadata and a one-shot body stream.
pub struct Response {
    status: StatusCode,
    headers: HeaderMap,
    url: Url,
    body: BodyStream,
}

impl Response {
    /// Return the HTTP status.
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// Return response headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// Return the final URL after redirects.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// Return the response body length, if known.
    pub fn content_length(&self) -> Option<u64> {
        self.body.content_length
    }

    /// Read the body into memory. Intended for page content and small responses.
    pub async fn into_bytes(mut self) -> Result<Bytes, Error> {
        let mut body = BytesMut::new();
        while let Some(chunk) = self.next_chunk().await? {
            body.extend_from_slice(&chunk.bytes);
        }
        Ok(body.freeze())
    }

    /// Read the next body chunk and report cumulative progress.
    pub async fn next_chunk(&mut self) -> Result<Option<BodyChunk>, Error> {
        self.body.next_chunk().await
    }
}

/// A response body chunk and its cumulative download progress.
#[derive(Debug, Clone)]
pub struct BodyChunk {
    /// Data to write or process.
    pub bytes: Bytes,
    /// Total bytes received after this chunk.
    pub progress: Progress,
}

/// Cumulative response progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// Number of response bytes received so far.
    pub received: u64,
    /// Total response length from `Content-Length`, if present.
    pub total: Option<u64>,
}

impl Progress {
    /// Return a fraction from 0.0 to 1.0 when the total length is known.
    pub fn fraction(self) -> Option<f64> {
        self.total.map(|total| {
            if total == 0 {
                1.0
            } else {
                (self.received as f64 / total as f64).min(1.0)
            }
        })
    }
}

/// One-shot response body reader. Drop it to stop consuming the response body.
pub struct BodyStream {
    stream: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    cancellation: CancellationToken,
    idle_timeout: Duration,
    content_length: Option<u64>,
    received: u64,
    finished: bool,
}

impl BodyStream {
    /// Read one chunk, returning `None` once the body is complete.
    pub async fn next_chunk(&mut self) -> Result<Option<BodyChunk>, Error> {
        if self.finished {
            return Ok(None);
        }

        let cancellation = self.cancellation.clone();
        let idle_timeout = self.idle_timeout;
        let mut stream = self.stream.as_mut();
        let next = tokio::time::timeout(idle_timeout, stream.next());

        let result = tokio::select! {
            _ = cancellation.cancelled() => {
                self.finished = true;
                return Err(Error::Cancelled);
            }
            result = next => result,
        };

        match result {
            Err(_) => {
                self.finished = true;
                Err(Error::StreamIdleTimeout(idle_timeout))
            }
            Ok(None) => {
                self.finished = true;
                Ok(None)
            }
            Ok(Some(Err(error))) => {
                self.finished = true;
                Err(Error::Transport(error))
            }
            Ok(Some(Ok(bytes))) => {
                self.received += bytes.len() as u64;
                Ok(Some(BodyChunk {
                    bytes,
                    progress: Progress {
                        received: self.received,
                        total: self.content_length,
                    },
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_rejects_non_http_schemes() {
        let error = Request::get("file:///tmp/page.html").unwrap_err();
        assert!(matches!(error, Error::InvalidUrl(_)));
    }

    #[test]
    fn progress_fraction_is_bounded() {
        let progress = Progress {
            received: 12,
            total: Some(10),
        };
        assert_eq!(progress.fraction(), Some(1.0));
        assert_eq!(
            Progress {
                received: 4,
                total: None
            }
            .fraction(),
            None
        );
    }

    #[tokio::test]
    async fn a_cancelled_request_does_not_start() {
        let client = Client::new().unwrap();
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let error = client
            .send(Request::get("http://127.0.0.1:1").unwrap(), &cancellation)
            .await
            .err()
            .unwrap();
        assert!(matches!(error, Error::Cancelled));
    }
}
