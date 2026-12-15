//! A minimal HTTP/1.1 client over any async byte stream: requests with `Content-Length` bodies, answers by
//! length, chunked framing, or close, and line-by-line streaming bodies (the agent's event stream).
//! The agent is plain HTTP on loopback and the Manager HTTP/1.1 over TLS; both fit this one reader.

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    /// The error text both servers use: `{"error": "..."}`, or an OpenAI-style `{error: {message}}`.
    pub fn error_text(&self) -> String {
        let text = String::from_utf8_lossy(&self.body);
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(e) = v["error"].as_str() {
                return e.to_string();
            }
            if let Some(m) = v["error"]["message"].as_str() {
                return m.to_string();
            }
        }
        let shown: String = text.chars().take(300).collect();
        format!("HTTP {}{}", self.status, if shown.is_empty() { String::new() } else { format!(": {shown}") })
    }

    pub fn json(&self) -> Result<serde_json::Value, String> {
        if !(200..300).contains(&self.status) {
            return Err(self.error_text());
        }
        if self.body.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&self.body).map_err(|e| format!("unreadable answer: {e}"))
    }
}

/// Write one request. A body always carries its length: without one, some servers read no body at all.
pub async fn write_request<S: AsyncWrite + Unpin>(
    stream: &mut S,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<(), String> {
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        head.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.map_err(|e| e.to_string())?;
    if let Some(b) = body {
        stream.write_all(b).await.map_err(|e| e.to_string())?;
    }
    stream.flush().await.map_err(|e| e.to_string())
}

#[derive(Clone, Copy)]
enum Mode {
    Chunked { left: u64, fresh: bool },
    Length(u64),
    Close,
}

/// A buffered response reader: head, then a body read whole or streamed line by line.
pub struct Reader<S> {
    inner: BufReader<S>,
    mode: Mode,
    done: bool,
    line_buf: Vec<u8>,
}

impl<S: AsyncRead + Unpin> Reader<S> {
    pub fn new(stream: S) -> Self {
        Reader { inner: BufReader::new(stream), mode: Mode::Close, done: false, line_buf: Vec::new() }
    }

    /// The status line and headers; sets the body mode from them.
    pub async fn head(&mut self) -> Result<(u16, Vec<(String, String)>), String> {
        let mut line = String::new();
        self.inner.read_line(&mut line).await.map_err(|e| e.to_string())?;
        let status: u16 = line
            .split_whitespace()
            .nth(1)
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| format!("unreadable status line: {}", line.trim()))?;
        let mut headers = Vec::new();
        loop {
            let mut l = String::new();
            let n = self.inner.read_line(&mut l).await.map_err(|e| e.to_string())?;
            if n == 0 || l == "\r\n" || l == "\n" {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        self.mode = if headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("transfer-encoding"))
            .is_some_and(|(_, v)| v.to_ascii_lowercase().contains("chunked"))
        {
            Mode::Chunked { left: 0, fresh: true }
        } else if let Some(len) =
            headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok())
        {
            Mode::Length(len)
        } else {
            Mode::Close
        };
        Ok((status, headers))
    }

    /// The next piece of dechunked body bytes; `None` at the end of the body.
    async fn next_bytes(&mut self, want: usize) -> Result<Option<Vec<u8>>, String> {
        if self.done {
            return Ok(None);
        }
        match self.mode {
            Mode::Length(left) => {
                if left == 0 {
                    self.done = true;
                    return Ok(None);
                }
                let n = (want as u64).min(left) as usize;
                let mut buf = vec![0u8; n];
                let got = self.inner.read(&mut buf).await.map_err(|e| e.to_string())?;
                if got == 0 {
                    self.done = true;
                    return Ok(None);
                }
                buf.truncate(got);
                self.mode = Mode::Length(left - got as u64);
                Ok(Some(buf))
            }
            Mode::Close => {
                let mut buf = vec![0u8; want];
                let got = self.inner.read(&mut buf).await.map_err(|e| e.to_string())?;
                if got == 0 {
                    self.done = true;
                    return Ok(None);
                }
                buf.truncate(got);
                Ok(Some(buf))
            }
            Mode::Chunked { left, fresh } => self.next_chunk_bytes(want, left, fresh).await,
        }
    }

    async fn next_chunk_bytes(
        &mut self,
        want: usize,
        mut left: u64,
        mut fresh: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        loop {
            if left > 0 {
                let n = (want as u64).min(left) as usize;
                let mut buf = vec![0u8; n];
                let got = self.inner.read(&mut buf).await.map_err(|e| e.to_string())?;
                if got == 0 {
                    self.done = true;
                    return Ok(None);
                }
                buf.truncate(got);
                left -= got as u64;
                self.mode = Mode::Chunked { left, fresh: false };
                return Ok(Some(buf));
            }
            if !fresh {
                // the CRLF after chunk data
                let mut crlf = [0u8; 2];
                let _ = self.inner.read_exact(&mut crlf).await;
            }
            let mut line = String::new();
            let n = self.inner.read_line(&mut line).await.map_err(|e| e.to_string())?;
            if n == 0 {
                self.done = true;
                return Ok(None);
            }
            let size = u64::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if size == 0 {
                self.done = true;
                return Ok(None);
            }
            left = size;
            fresh = false;
        }
    }

    /// The whole body, as one response.
    pub async fn read_all(mut self, status: u16, _headers: Vec<(String, String)>) -> Result<Response, String> {
        let mut body = Vec::new();
        while let Some(bytes) = self.next_bytes(8192).await? {
            body.extend_from_slice(&bytes);
        }
        Ok(Response { status, body })
    }

    /// Stream the body as lines (without their endings): each complete line in turn, `None` at the end.
    pub async fn next_line(&mut self) -> Result<Option<String>, String> {
        loop {
            if let Some(at) = self.line_buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.line_buf.drain(..=at).collect();
                let text = String::from_utf8_lossy(&line);
                return Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()));
            }
            match self.next_bytes(4096).await? {
                Some(bytes) => self.line_buf.extend_from_slice(&bytes),
                None => {
                    if self.line_buf.is_empty() {
                        return Ok(None);
                    }
                    let text = String::from_utf8_lossy(&self.line_buf).to_string();
                    self.line_buf.clear();
                    return Ok(Some(text.trim_end_matches(['\r', '\n']).to_string()));
                }
            }
        }
    }
}

/// One request on an already-connected stream, read whole.
pub async fn request<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    method: &str,
    path: &str,
    host: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
) -> Result<Response, String> {
    write_request(&mut stream, method, path, host, headers, body).await?;
    let mut reader = Reader::new(stream);
    let (status, hdrs) = reader.head().await?;
    reader.read_all(status, hdrs).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    async fn duplex_response(bytes: &'static [u8]) -> Reader<tokio::io::DuplexStream> {
        let (mut a, b) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            let _ = a.write_all(bytes).await;
        });
        Reader::new(b)
    }

    #[tokio::test]
    async fn reads_length_body() {
        let mut r = duplex_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").await;
        let (status, hdrs) = r.head().await.unwrap();
        let resp = r.read_all(status, hdrs).await.unwrap();
        assert_eq!(resp.body, b"hello");
    }

    #[tokio::test]
    async fn reads_chunked_body_lines() {
        let mut r = duplex_response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\ndata:\r\n6\r\nhello\n\r\n0\r\n\r\n",
        )
        .await;
        let _ = r.head().await.unwrap();
        assert_eq!(r.next_line().await.unwrap().as_deref(), Some("data:hello"));
        assert_eq!(r.next_line().await.unwrap(), None);
    }

    #[tokio::test]
    async fn reads_error_json() {
        let resp = Response { status: 409, body: br#"{"error":"nope"}"#.to_vec() };
        assert_eq!(resp.error_text(), "nope");
        assert!(resp.json().is_err());
    }
}
