//! The smallest HTTP client the rc API needs (plan contract 5.7): HTTP/1.0 over
//! a unix socket, one request per connection, read to the end of the stream,
//! whole or (M7.5) as a stream.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

/// The read and write timeout on the socket.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Why an rc call did not return a result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Connecting, writing or reading failed or timed out.
    Unreachable(String),
    /// The reply was not an HTTP response with a JSON body.
    Malformed(String),
    /// The daemon answered with a status other than 200. `error` is the rc
    /// error text.
    Status { status: u16, error: String },
}

/// Sends `POST /<command>` with `body` and returns the JSON result.
pub fn post(socket: &Path, command: &str, body: &Value) -> Result<Value, Failure> {
    let raw = exchange(socket, &request(command, body))
        .map_err(|error| Failure::Unreachable(format!("{command}: {error}")))?;
    parse(&raw)
}

/// Sends `POST /<command>` with `body` and hands the body of a 200 reply to
/// `read` as it arrives, so a large reply is never held whole (M7.5).
/// Another status is read whole, as `post` reads it, and is the failure.
pub fn post_streamed<T>(
    socket: &Path,
    command: &str,
    body: &Value,
    read: impl FnOnce(&mut dyn Read) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let unreachable = |error: io::Error| Failure::Unreachable(format!("{command}: {error}"));
    let mut reply = BufReader::new(send(socket, &request(command, body)).map_err(unreachable)?);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if reply.read_until(b'\n', &mut head).map_err(unreachable)? == 0 {
            return Err(Failure::Malformed("no end of headers".to_owned()));
        }
    }
    let (status, length) = status_and_length(&head[..head.len() - 4])?;
    let mut body = reply.take(length.map_or(u64::MAX, |length| length as u64));
    if status != 200 {
        let mut rest = Vec::new();
        body.read_to_end(&mut rest).map_err(unreachable)?;
        return Err(failure(status, &rest));
    }
    read(&mut body)
}

/// Connects, sends `request` and leaves the reply to be read.
fn send(socket: &Path, request: &[u8]) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.write_all(request)?;
    Ok(stream)
}

fn exchange(socket: &Path, request: &[u8]) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    send(socket, request)?.read_to_end(&mut raw)?;
    Ok(raw)
}

/// The bytes of one request.
pub fn request(command: &str, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    let mut bytes = format!(
        "POST /{command} HTTP/1.0\r\nHost: rclone\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

/// Reads one raw HTTP response.
pub fn parse(raw: &[u8]) -> Result<Value, Failure> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| Failure::Malformed("no end of headers".to_owned()))?;
    let (status, length) = status_and_length(&raw[..split])?;
    let mut body = &raw[split + 4..];
    if let Some(length) = length {
        body = body
            .get(..length)
            .ok_or_else(|| Failure::Malformed("body shorter than Content-Length".to_owned()))?;
    }
    if status != 200 {
        return Err(failure(status, body));
    }
    serde_json::from_slice::<Value>(body)
        .map_err(|error| Failure::Malformed(format!("body: {error}")))
}

/// The status code and the `Content-Length`, if any, of the headers `head`
/// (without the blank line that ends them).
fn status_and_length(head: &[u8]) -> Result<(u16, Option<usize>), Failure> {
    let malformed = |what: &str| Failure::Malformed(what.to_owned());
    let head = std::str::from_utf8(head).map_err(|_| malformed("headers not UTF-8"))?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .filter(|line| line.starts_with("HTTP/"))
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| malformed("no status line"))?;
    Ok((status, content_length(lines)?))
}

/// A reply with a status other than 200: the rc error text of its body.
fn failure(status: u16, body: &[u8]) -> Failure {
    let error = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| String::from_utf8_lossy(body).trim().to_owned());
    Failure::Status { status, error }
}

fn content_length<'a>(lines: impl Iterator<Item = &'a str>) -> Result<Option<usize>, Failure> {
    lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| {
            value
                .trim()
                .parse()
                .map_err(|_| Failure::Malformed("bad Content-Length".to_owned()))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parses_a_response_with_a_body() {
        let raw = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nX-Rclone-Jobid: 35\r\nContent-Length: 13\r\n\r\n{\"jobid\": 7}\n";
        assert_eq!(parse(raw), Ok(json!({"jobid": 7})));
    }

    #[test]
    fn reports_a_non_200_status_with_the_error_text() {
        let body = r#"{"error":"object not found","input":{},"path":"operations/deletefile","status":404}"#;
        let raw = format!(
            "HTTP/1.0 404 Not Found\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(
            parse(raw.as_bytes()),
            Err(Failure::Status {
                status: 404,
                error: "object not found".to_owned()
            })
        );
    }

    #[test]
    fn a_truncated_body_is_malformed() {
        let raw = b"HTTP/1.0 200 OK\r\nContent-Length: 40\r\n\r\n{\"jobid\": 7}";
        assert!(matches!(parse(raw), Err(Failure::Malformed(_))));
    }

    #[test]
    fn the_request_is_http_1_0_with_a_length() {
        let bytes = request("rc/noop", &json!({"a": 1}));
        assert_eq!(
            String::from_utf8(bytes).expect("ASCII"),
            "POST /rc/noop HTTP/1.0\r\nHost: rclone\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}"
        );
    }

    /// Answers one connection on a socket in `dir` with `reply`, or gives up
    /// when no client connects within the liveness limit.
    fn serve(dir: &Path, reply: String) -> (std::path::PathBuf, std::thread::JoinHandle<()>) {
        let socket = dir.join("rc.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        let server = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() > deadline {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept: {error}"),
                }
            };
            stream.set_nonblocking(false).expect("blocking");
            let mut request = [0_u8; 4_096];
            let _ = stream.read(&mut request).expect("read the request");
            stream.write_all(reply.as_bytes()).expect("reply");
        });
        (socket, server)
    }

    fn read_text(body: &mut dyn Read) -> Result<String, Failure> {
        let mut text = String::new();
        body.read_to_string(&mut text)
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        Ok(text)
    }

    #[test]
    fn a_streamed_reply_reaches_its_reader_with_or_without_a_length() {
        let body = "{\"finished\": true}\n";
        let replies = [
            format!(
                "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}ignored",
                body.len()
            ),
            format!("HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}"),
        ];
        for reply in replies {
            let dir = tempfile::tempdir().expect("scratch");
            let (socket, server) = serve(dir.path(), reply);
            let got = post_streamed(&socket, "job/status", &json!({"jobid": 1}), read_text);
            server.join().expect("the server");
            assert_eq!(got.as_deref(), Ok(body));
        }
    }

    #[test]
    fn a_streamed_call_answered_with_another_status_fails_with_its_error_text() {
        let body =
            r#"{"error":"job not found","input":{"jobid":9},"path":"job/status","status":500}"#;
        let reply = format!(
            "HTTP/1.0 500 Internal Server Error\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let dir = tempfile::tempdir().expect("scratch");
        let (socket, server) = serve(dir.path(), reply);
        let got = post_streamed(&socket, "job/status", &json!({"jobid": 9}), read_text);
        server.join().expect("the server");
        assert_eq!(
            got,
            Err(Failure::Status {
                status: 500,
                error: "job not found".to_owned()
            })
        );
        let missing = post_streamed(
            &dir.path().join("none.sock"),
            "rc/noop",
            &json!({}),
            read_text,
        );
        assert!(matches!(missing, Err(Failure::Unreachable(_))));
    }

    #[test]
    fn a_missing_socket_is_unreachable() {
        let dir = tempfile::tempdir().expect("scratch");
        let failure = post(&dir.path().join("none.sock"), "rc/noop", &json!({}));
        assert!(matches!(failure, Err(Failure::Unreachable(_))));
    }
}
