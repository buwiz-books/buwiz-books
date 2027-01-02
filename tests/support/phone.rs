#![allow(dead_code)]

use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, ECDH_P256, UnparsedPublicKey};
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Prk, Salt};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::db;
use laravel::foundation::Application;
use laravel::http::client::{self, Request};
use laravel::str::Uuid;
use laravel::testing::{MakesHttpRequests, TestResponse};
use serde_json::{Value, json};

use app::models::User;

// The keys and the locked text of the example in RFC 8291, section 5 and appendix A.
pub const PHONE_PRIVATE: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
pub const PHONE_PUBLIC: &str =
    "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
pub const PHONE_SECRET: &str = "BTBZMqHH6r4Tts7J_aSIgg";
pub const SERVER_PRIVATE: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
pub const SERVER_PUBLIC: &str =
    "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8";

/// The settings of a server that knocks. Its keys are the published ones of the example.
pub const PUSH_IS_ON: [(&str, &str); 3] = [
    ("WEB_PUSH_PUBLIC_KEY", SERVER_PUBLIC),
    ("WEB_PUSH_PRIVATE_KEY", SERVER_PRIVATE),
    ("WEB_PUSH_CONTACT", "mailto:help@example.com"),
];

/// The public key of one run of `push:keys` and the private key of another one.
pub fn mixed_keys() -> [(&'static str, String); 3] {
    let run = || app::push::new_keys().expect("two keys");
    [
        ("WEB_PUSH_PUBLIC_KEY", run().0),
        ("WEB_PUSH_PRIVATE_KEY", run().1),
        ("WEB_PUSH_CONTACT", "mailto:help@example.com".into()),
    ]
}

pub const ANDROID: &str = "https://fcm.googleapis.com/fcm/send/jen-android";
pub const IPHONE: &str = "https://web.push.apple.com/jen-iphone";

pub fn bytes(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(text).expect("base64url")
}

pub fn phone(address: &str) -> Value {
    json!({ "address": address, "p256dh": PHONE_PUBLIC, "auth": PHONE_SECRET, "phone_name": "Android" })
}

pub async fn add_phone(app: &Application, person: &User, phone: Value) -> TestResponse {
    app.post("/account/phones")
        .acting_as(person)
        .header("X-Books-Person", person.id.to_string())
        .json(phone)
        .await
}

struct Bytes(usize);

impl KeyType for Bytes {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand(secrets: &Prk, info: &[&[u8]], size: usize) -> Result<Vec<u8>, Unspecified> {
    let mut out = vec![0; size];
    secrets.expand(info, Bytes(size))?.fill(&mut out)?;
    Ok(out)
}

/// Opens a locked text as the phone does.
pub fn open(body: &[u8]) -> String {
    let (head, record) = body.split_at(86);
    let (salt, server) = (&head[..16], &head[21..]);
    let phone = agreement::PrivateKey::from_private_key(&ECDH_P256, &bytes(PHONE_PRIVATE)).expect("the key");
    let public = bytes(PHONE_PUBLIC);
    let text = agreement::agree(
        &phone,
        UnparsedPublicKey::new(&ECDH_P256, server),
        Unspecified,
        |shared| {
            let secrets = Salt::new(HKDF_SHA256, &bytes(PHONE_SECRET)).extract(shared);
            let shared = expand(&secrets, &[b"WebPush: info\0", &public, server], 32)?;
            let secrets = Salt::new(HKDF_SHA256, salt).extract(&shared);
            let key = expand(&secrets, &[b"Content-Encoding: aes128gcm\0"], 16)?;
            let nonce = expand(&secrets, &[b"Content-Encoding: nonce\0"], 12)?;
            let mut record = record.to_vec();
            let text = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key)?).open_in_place(
                Nonce::try_assume_unique_for_key(&nonce)?,
                Aad::empty(),
                &mut record,
            )?;
            Ok(text.to_vec())
        },
    );
    let mut text = text.expect("the phone opens it");
    assert_eq!(text.pop(), Some(2), "the mark of the last record");
    String::from_utf8(text).expect("text")
}

/// What a knock shows.
pub fn shown(request: &Request) -> Value {
    serde_json::from_str(&open(request.body())).expect("JSON")
}

/// What always holds after the app asked or sent something:
/// - everybody who is due is asked: see `assert_everybody_is_asked`;
/// - a person has one message for a knock by each way, and a mail beside a push only when no phone answered;
/// - a knock that is sent is sent by one way, and only a sent one says when;
/// - no message was tried more than 4 times, and one that was never tried was not sent;
/// - nothing waits for a person who is not in the business;
/// - a day has one question, and a day that is saved or a rest day has none that is open;
/// - every message belongs to a question, whose key its own key begins with;
/// - every sent push is one knock on the phone: `knocks` counts the ones that a service took.
pub async fn assert_the_knocks_fit(workspace_id: Uuid, knocks: usize) -> laravel::Result<()> {
    let wrong: Vec<(String, String)> = db::query!(
        "SELECT 'two ways', subject_key FROM messages_out
         WHERE workspace_id = {workspace_id} AND state <> 'not_needed'
         GROUP BY subject_key, to_user_id
         HAVING COUNT(*) > 1 AND COUNT(*) FILTER (WHERE way = 'push' AND state = 'failed') <> 1
         UNION ALL
         SELECT 'sent', subject_key FROM messages_out
         WHERE workspace_id = {workspace_id}
           AND ((state = 'sent') <> (sent_at IS NOT NULL) OR (state = 'sent' AND tries = 0) OR tries > 4)
         UNION ALL
         SELECT 'waits for nobody', subject_key FROM messages_out m
         WHERE m.workspace_id = {workspace_id} AND m.state = 'waiting' AND NOT EXISTS (
             SELECT 1 FROM workspace_members wm
             WHERE wm.workspace_id = m.workspace_id AND wm.user_id = m.to_user_id
         )
         UNION ALL
         SELECT 'open', q.same_key FROM questions q
         JOIN shop_days d ON d.workspace_id = q.workspace_id AND d.shop_id::text = q.blanks->>'shop'
                         AND d.day::text = q.blanks->>'day'
         WHERE q.workspace_id = {workspace_id} AND q.kind = 'day_close' AND q.state = 'open'
           AND d.state IN ('saved', 'rest')
         UNION ALL
         SELECT 'another question', m.subject_key FROM messages_out m
         LEFT JOIN questions q ON q.workspace_id = m.workspace_id AND q.id = m.question_id
         WHERE m.workspace_id = {workspace_id}
           AND m.subject_key NOT IN (COALESCE(q.same_key, '') || ':evening', COALESCE(q.same_key, '') || ':morning')"
    )
    .select_as()
    .await?;
    assert_eq!(wrong, []);
    let sent: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM messages_out WHERE workspace_id = {workspace_id} AND way = 'push' AND state = 'sent'"
    )
    .scalar()
    .await?;
    assert_eq!(
        sent,
        Some(i64::try_from(knocks)?),
        "sent pushes, and what the phone got"
    );
    assert_everybody_is_asked().await
}

/// The rule "Everybody who is due is asked by some way", for every message of every business: a knock that no message
/// waits for any more was sent by one way, or it was not needed. It counts while the mail server takes mails.
pub async fn assert_everybody_is_asked() -> laravel::Result<()> {
    let forgotten: Vec<(String, i64)> = db::query!(
        "SELECT subject_key, to_user_id FROM messages_out
         GROUP BY workspace_id, subject_key, to_user_id
         HAVING NOT bool_or(state IN ('waiting', 'sent', 'not_needed'))"
    )
    .select_as()
    .await?;
    assert_eq!(forgotten, [], "nobody asked them");
    Ok(())
}

/// How many requests a push service took.
pub fn taken(http: &client::HttpFake) -> usize {
    let recorded = http.recorded();
    recorded
        .iter()
        .filter(|(_, answer)| answer.status().is_success())
        .count()
}
