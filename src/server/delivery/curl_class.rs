//! Safe transport classification for bounded curl stderr.

/// Safe transport class for a curl failure. Never carries raw stderr text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurlFailureClass {
    Dns,
    Tls,
    Timeout,
    ConnectRefused,
    Reset,
    Other,
}

impl CurlFailureClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dns => "dns",
            Self::Tls => "tls",
            Self::Timeout => "timeout",
            Self::ConnectRefused => "connect-refused",
            Self::Reset => "reset",
            Self::Other => "other",
        }
    }
}

/// Map bounded curl stderr to a safe transport class by exit-code prefix.
#[must_use]
pub fn classify_curl_stderr(stderr: &[u8]) -> CurlFailureClass {
    let text = String::from_utf8_lossy(stderr);
    let code = text
        .split("curl: (")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|digits| digits.trim().parse::<i32>().ok());
    match code {
        Some(6) => CurlFailureClass::Dns,
        Some(35 | 51 | 58..=60) => CurlFailureClass::Tls,
        Some(28) => CurlFailureClass::Timeout,
        Some(7) => CurlFailureClass::ConnectRefused,
        Some(52 | 55 | 56) => CurlFailureClass::Reset,
        _ => CurlFailureClass::Other,
    }
}
