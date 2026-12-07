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

fn class_for_code(code: Option<i32>) -> CurlFailureClass {
    match code {
        Some(6) => CurlFailureClass::Dns,
        Some(35 | 51 | 58..=60) => CurlFailureClass::Tls,
        Some(28) => CurlFailureClass::Timeout,
        Some(7) => CurlFailureClass::ConnectRefused,
        Some(52 | 55 | 56) => CurlFailureClass::Reset,
        _ => CurlFailureClass::Other,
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
    class_for_code(code)
}

/// Classify a curl failure, falling back to the process exit code when
/// stderr carries no `curl: (<code>)` prefix (for example when `--silent`
/// suppressed it before `--show-error` was added).
#[must_use]
pub fn classify_curl_failure(exit_code: Option<i32>, stderr: &[u8]) -> CurlFailureClass {
    let from_stderr = classify_curl_stderr(stderr);
    if from_stderr != CurlFailureClass::Other {
        return from_stderr;
    }
    class_for_code(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_code_fallback_classifies_without_stderr_prefix() {
        assert_eq!(classify_curl_failure(Some(6), b""), CurlFailureClass::Dns);
        assert_eq!(
            classify_curl_failure(Some(7), b"no prefix here"),
            CurlFailureClass::ConnectRefused
        );
        assert_eq!(
            classify_curl_failure(Some(28), b""),
            CurlFailureClass::Timeout
        );
        assert_eq!(classify_curl_failure(Some(35), b""), CurlFailureClass::Tls);
        assert_eq!(classify_curl_failure(Some(51), b""), CurlFailureClass::Tls);
        assert_eq!(classify_curl_failure(Some(59), b""), CurlFailureClass::Tls);
        assert_eq!(
            classify_curl_failure(Some(52), b""),
            CurlFailureClass::Reset
        );
        assert_eq!(
            classify_curl_failure(Some(56), b""),
            CurlFailureClass::Reset
        );
        assert_eq!(classify_curl_failure(Some(2), b""), CurlFailureClass::Other);
        assert_eq!(classify_curl_failure(None, b""), CurlFailureClass::Other);
    }

    #[test]
    fn stderr_prefix_wins_over_exit_code() {
        assert_eq!(
            classify_curl_failure(Some(7), b"curl: (6) Could not resolve host"),
            CurlFailureClass::Dns
        );
    }
}
