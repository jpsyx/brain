//! A receiver message through the binary (plan unit M5.10): the workspace
//! takes SMS, and a test posts one signed the way Twilio signs it to the
//! shared server the TUI elected.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use hmac::{Hmac, Mac as _};
use sha1::Sha1;

use brain::users::{PhoneIdentity, USERS_SCHEMA_VERSION, User, UserId, Users, UsersStore};
use brain::workspace::{RegistryStore, WorkspaceContext, WorkspaceId, WorkspaceName};

use super::support::{Mac, WORKSPACE, WORKSPACE_ID, edit_record};

const PUBLIC_URL: &str = "https://receiver.example.test";
const TOKEN: &str = "fixture-twilio-token";
const WORKSPACE_PHONE: &str = "+13105550111";
const MEMBER_PHONE: &str = "+12125550100";

/// Lets `mac`'s workspace take SMS from its member.
pub fn enable(mac: &Mac) {
    edit_record(mac, |record| {
        record.receiver_enabled = true;
        record
            .env
            .insert("twilio_auth_token".to_owned(), TOKEN.into());
        record
            .env
            .insert("twilio_from_number".to_owned(), WORKSPACE_PHONE.into());
    });
    let path = mac.config.join("brain/env.json");
    let mut registry = RegistryStore::load_from(&path).expect("the registry");
    registry
        .env
        .insert("brain_receiver_public_url".to_owned(), PUBLIC_URL.into());
    RegistryStore::from_path(path)
        .replace(&registry)
        .expect("the registry");
    let workspace = WorkspaceContext::new(
        &mac.home,
        WorkspaceId::parse(WORKSPACE_ID).expect("the workspace UUID"),
        WorkspaceName::parse(WORKSPACE).expect("the workspace name"),
        &mac.root,
        "pablo",
        &mac.home,
    )
    .expect("the workspace");
    UsersStore::save(
        &workspace,
        &Users {
            schema_version: USERS_SCHEMA_VERSION,
            users: vec![User {
                id: UserId::parse("pablo").expect("a user ID"),
                name: "Pablo".to_owned(),
                phones: vec![PhoneIdentity {
                    value: MEMBER_PHONE.to_owned(),
                    inbound_allowed: true,
                }],
                emails: Vec::new(),
                response_email: None,
            }],
        },
    )
    .expect("the users");
}

/// The port of the shared server `mac`'s TUI elected, once it has one.
pub fn server_port(mac: &Mac) -> Option<u16> {
    let record = std::fs::read(mac.home.join(".cache/brain/server/process.json")).ok()?;
    let record: serde_json::Value = serde_json::from_slice(&record).ok()?;
    record["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
}

/// Posts `prompt` from the member to the shared server on `port` and
/// returns the raw HTTP response.
pub fn post_sms(port: u16, message_id: &str, prompt: &str) -> String {
    let fields = BTreeMap::from([
        ("Body", prompt),
        ("From", MEMBER_PHONE),
        ("MessageSid", message_id),
        ("To", WORKSPACE_PHONE),
    ]);
    let mut signed = format!("{PUBLIC_URL}/sms");
    for (key, value) in &fields {
        signed.push_str(key);
        signed.push_str(value);
    }
    let mut mac = Hmac::<Sha1>::new_from_slice(TOKEN.as_bytes()).expect("an HMAC key");
    mac.update(signed.as_bytes());
    let signature = STANDARD.encode(mac.finalize().into_bytes());
    let body = format!(
        "Body={}&From={}&MessageSid={message_id}&To={}",
        prompt.replace(' ', "+"),
        MEMBER_PHONE.replace('+', "%2B"),
        WORKSPACE_PHONE.replace('+', "%2B"),
    );
    let request = format!(
        "POST /sms HTTP/1.1\r\nHost: localhost\r\nX-Twilio-Signature: {signature}\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the shared server");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("a read timeout");
    stream.write_all(request.as_bytes()).expect("the request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("the response");
    response
}
