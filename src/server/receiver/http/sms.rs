use std::collections::{BTreeSet, HashMap};

use super::{AuthenticatedInbound, ProviderConfig, ProviderError};
use crate::server::receiver::{AttachmentRef, Channel};

/// The number a Twilio message was sent to, from the unverified form body.
///
/// Twilio names it `To`; it is the workspace's own Twilio number, which is what
/// routing matches against.
pub(super) fn destinations(body: &[u8]) -> Vec<String> {
    parse_form(body)
        .ok()
        .and_then(|fields| fields.get("To").cloned())
        .into_iter()
        .collect()
}

pub(super) fn authenticate(
    request: &crate::server::http::Request,
    body: &[u8],
    config: &ProviderConfig,
) -> Result<AuthenticatedInbound, ProviderError> {
    if !twilio_url_is_exact(request.url()) {
        return Err(ProviderError::InvalidRequest(
            "Twilio webhook URL must not contain a query string",
        ));
    }
    if config.twilio_auth_token.is_empty() || config.public_base_url.is_empty() {
        return Err(ProviderError::NotConfigured(
            "Twilio security is not configured",
        ));
    }
    let fields = parse_form(body)?;
    let sorted = fields
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let signature = request.header("x-twilio-signature").unwrap_or_default();
    if let Err(failure) = crate::server::security::verify_twilio_detailed(
        &config.twilio_auth_token,
        &super::receiver_webhook_url(&config.public_base_url, Channel::Sms),
        &sorted,
        signature,
    ) {
        crate::logging::log(format!(
            "receiver signature rejected channel=sms reason={}",
            failure.as_str()
        ));
        return Err(ProviderError::InvalidSignature("invalid Twilio signature"));
    }
    let prompt = fields.get("Body").cloned().unwrap_or_default();
    let sender = fields.get("From").cloned().unwrap_or_default();
    let sender = crate::users::normalize_phone(&sender)
        .map_err(|_| ProviderError::SenderNotAllowed("SMS sender is not allowed"))?;
    let attachments = sms_attachments(&fields);
    if prompt.trim().is_empty() && attachments.is_empty() {
        return Err(ProviderError::InvalidRequest(
            "SMS body and media are both empty",
        ));
    }
    let receiving_address = super::canonical_receiving_address(config, Channel::Sms)?;
    Ok(AuthenticatedInbound {
        channel: Channel::Sms,
        sender: sender.clone(),
        prompt,
        participants: vec![sender],
        attachments,
        receiving_address,
        provider_id: fields.get("MessageSid").cloned(),
        email_reply: None,
    })
}

fn twilio_url_is_exact(url: &str) -> bool {
    !url.contains('?')
}

fn sms_attachments(fields: &HashMap<String, String>) -> Vec<AttachmentRef> {
    fields
        .keys()
        .filter_map(|key| key.strip_prefix("MediaUrl"))
        .filter_map(|index| index.parse::<usize>().ok())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|index| {
            Some(AttachmentRef {
                url: fields.get(&format!("MediaUrl{index}"))?.clone(),
                provider_id: None,
                content_type: fields.get(&format!("MediaContentType{index}")).cloned(),
                filename: None,
            })
        })
        .collect()
}

fn parse_form(body: &[u8]) -> Result<HashMap<String, String>, ProviderError> {
    let text = std::str::from_utf8(body)
        .map_err(|_| ProviderError::InvalidRequest("SMS body is not UTF-8"))?;
    Ok(text
        .split('&')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.split_once('='))
        .map(|(key, value)| (decode_form(key), decode_form(value)))
        .collect())
}

fn decode_form(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
        {
            out.push((high << 4) | low);
            index += 3;
            continue;
        }
        out.push(if bytes[index] == b'+' {
            b' '
        } else {
            bytes[index]
        });
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::io::Write as _;
    use std::net::{TcpListener, TcpStream};

    use super::{decode_form, sms_attachments};

    #[test]
    fn twilio_query_strings_are_rejected_before_authentication() {
        assert!(super::twilio_url_is_exact("/sms"));
        assert!(!super::twilio_url_is_exact("/sms?unexpected=1"));
    }

    #[test]
    fn the_signed_url_is_the_one_machine_wide_sms_url() {
        // Twilio signs the literal URL it was configured with, and that URL now
        // names no workspace at all.
        assert_eq!(
            super::super::receiver_webhook_url(
                "https://receiver.example/",
                crate::server::receiver::Channel::Sms,
            ),
            "https://receiver.example/sms"
        );
    }

    #[test]
    fn the_routed_destination_is_the_number_twilio_delivered_to() {
        let destinations = super::destinations(b"Body=hello&From=%2B12125550100&To=%2B13105550111");

        assert_eq!(destinations, ["+13105550111"]);
    }

    #[test]
    fn a_form_without_a_destination_routes_nowhere() {
        assert_eq!(
            super::destinations(b"Body=hello&From=%2B12125550100").len(),
            0
        );
        assert_eq!(super::destinations(b"not a form").len(), 0);
    }

    #[test]
    // Task 3 privacy policy: keep this assertion boolean so failure output never prints private values.
    #[allow(clippy::manual_assert_eq)]
    fn formatted_authenticated_receiver_completes_with_the_canonical_frozen_sender() {
        let config = super::super::ProviderConfig {
            workspace_id: crate::workspace::WorkspaceId::new(),
            twilio_auth_token: "twilio-token".to_owned(),
            twilio_from_number: "(212) 555-0100".to_owned(),
            public_base_url: "https://receiver.example.test".to_owned(),
            resend_signing_secret: String::new(),
            resend_full_access_api_key: String::new(),
            resend_from_email: String::new(),
        };
        let body =
            "Body=canonical+answer&From=%2B13105550100&To=%2B12125550100&MessageSid=SM-canonical";
        let fields = BTreeMap::from([
            ("Body".to_owned(), "canonical answer".to_owned()),
            ("From".to_owned(), "+13105550100".to_owned()),
            ("To".to_owned(), "+12125550100".to_owned()),
            ("MessageSid".to_owned(), "SM-canonical".to_owned()),
        ]);
        let signature = crate::server::security::twilio_signature(
            "twilio-token",
            "https://receiver.example.test/sms",
            &fields,
        );
        let wire = format!(
            "POST /sms HTTP/1.1\r\nHost: localhost\r\nX-Twilio-Signature: {signature}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (mut client, server) = tcp_pair();
        client
            .write_all(wire.as_bytes())
            .expect("write SMS request");
        let mut request = crate::server::http::Request::read(server).expect("parse SMS request");
        let authenticated = super::super::authenticate(
            &mut request,
            body.as_bytes(),
            &config,
            crate::server::receiver::Channel::Sms,
        )
        .expect("authenticate formatted receiver number");

        let proof =
            super::super::completion_fixture::complete_authenticated(authenticated, "+12125550100");

        assert!(proof.accepted_sender_is_canonical);
        assert!(proof.envelope_sender_is_canonical);
        assert!(proof.transcript_advanced);
        assert!(proof.outbox_is_ready);
        assert!(proof.cleanup_count == 1);
        assert!(proof.job_is_answer_ready);
    }

    fn tcp_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("test listener");
        let client = TcpStream::connect(listener.local_addr().expect("test address"))
            .expect("connect request client");
        let (server, _) = listener.accept().expect("accept request client");
        (client, server)
    }

    #[test]
    fn malformed_percent_encoding_is_preserved_without_panicking() {
        assert_eq!(decode_form("%aé"), "%aé");
    }

    #[test]
    fn mms_media_keeps_provider_index_order_and_content_types() {
        let fields = HashMap::from([
            (
                "MediaUrl1".to_owned(),
                "https://api.twilio.test/media/second".to_owned(),
            ),
            ("MediaContentType1".to_owned(), "image/png".to_owned()),
            (
                "MediaUrl0".to_owned(),
                "https://api.twilio.test/media/first".to_owned(),
            ),
            ("MediaContentType0".to_owned(), "image/jpeg".to_owned()),
        ]);

        let attachments = sms_attachments(&fields);

        assert_eq!(attachments.len(), 2);
        assert!(attachments[0].url.ends_with("/first"));
        assert_eq!(attachments[0].content_type.as_deref(), Some("image/jpeg"));
        assert!(attachments[1].url.ends_with("/second"));
        assert_eq!(attachments[1].content_type.as_deref(), Some("image/png"));
    }
}
