//! Knocks on phones: the text is locked for one phone (RFC 8291) and signed with the key of this server (RFC 8292).

use aws_lc_rs::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, ECDH_P256, ParsedPublicKey, UnparsedPublicKey};
use aws_lc_rs::encoding::AsBigEndian;
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::hkdf::{HKDF_SHA256, KeyType, Prk, Salt};
use aws_lc_rs::rand::{self, SystemRandom};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::http::client;
use laravel::http::{StatusCode, header};
use laravel::time::ToSpan;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::services::{PushServer, WebPush};
use crate::http::outbound::{send_for_status, validate_outbound_url, verify_outbound_target};

/// The services of the phone makers: of Android and Chrome, of Firefox, of Apple and of Windows.
const HOSTS: [&str; 2] = ["fcm.googleapis.com", "updates.push.services.mozilla.com"];
const HOST_ENDINGS: [&str; 2] = [".push.apple.com", ".notify.windows.com"];

const RECORD_SIZE: u32 = 4096;

/// Whether an address belongs to one of the known push services.
pub fn is_push_address(address: &str) -> bool {
    validate_outbound_url(address, false).is_ok_and(|target| {
        target.port == 443
            && (HOSTS.contains(&target.host.as_str())
                || HOST_ENDINGS.iter().any(|ending| target.host.ends_with(ending)))
    })
}

/// What the browser of a phone gives to lock a text with, in base64url.
#[derive(Clone, Serialize, Deserialize)]
pub struct PhoneKeys {
    pub p256dh: String,
    pub auth: String,
}

impl PhoneKeys {
    /// The public key and the secret of the phone. Nothing when a text can not be locked with them.
    fn bytes(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        let decode = |text: &str| URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok();
        let (public_key, secret) = (decode(&self.p256dh)?, decode(&self.auth)?);
        ParsedPublicKey::try_from(UnparsedPublicKey::new(&ECDH_P256, &public_key)).ok()?;
        (public_key.len() == 65 && secret.len() == 16).then_some((public_key, secret))
    }

    pub fn are_usable(&self) -> bool {
        self.bytes().is_some()
    }
}

/// What a push service said about one knock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// It takes the knock to the phone.
    Rang,
    /// It will never ring again as it was added: the phone does not exist there any more, it was added with another key
    /// of this server, or what is stored of it is of no use. It must be added again.
    Gone,
    /// Nobody knows. The words are for the log and have no address.
    Nothing(String),
}

/// A short text for one phone.
pub struct Knocking<'a> {
    pub address: &'a str,
    pub keys: &'a PhoneKeys,
    pub shown: &'a Value,
    /// Two knocks with the same tag are one on the phone.
    pub tag: &'a str,
    /// After these seconds it is of no use.
    pub seconds: i64,
}

/// The public key that a phone needs before it takes a knock of this server. Nothing when push is off.
pub fn public_key() -> Option<String> {
    let config = laravel::config();
    let server = config.section::<WebPush>().server()?;
    Some(URL_SAFE_NO_PAD.encode(server.keys.public_key()))
}

pub fn is_on() -> bool {
    laravel::config().section::<WebPush>().server().is_some()
}

/// Sends one knock. Call it outside a transaction, because it waits for another server.
///
/// Decided: everything that goes wrong is the answer of this one phone and never an error, so that no phone stops
/// another. The price is that the reason is only in the log of the message.
///
/// Decided: 401 and 403 mean that the phone was added with another key of this server. The price is that a server whose
/// clock is wrong loses its phones, and a mail asks until they are added again.
pub async fn send(knocking: Knocking<'_>) -> Heard {
    let config = laravel::config();
    let Some(server) = config.section::<WebPush>().server() else {
        return Heard::Nothing("Push is off".into());
    };
    let Knocking {
        address,
        keys,
        shown,
        tag,
        seconds,
    } = knocking;
    if !is_push_address(address) || !keys.are_usable() {
        return Heard::Gone;
    }
    let Ok(target) = verify_outbound_target(address, false).await else {
        return Heard::Nothing("The push service was not found".into());
    };
    let Ok(body) = lock_for(keys, shown.to_string().as_bytes()) else {
        return Heard::Nothing("No text was locked".into());
    };
    let Ok(authorization) = authorization(&server, &format!("https://{}", target.host)) else {
        return Heard::Nothing("No knock was signed".into());
    };
    let topic = URL_SAFE_NO_PAD.encode(&Sha256::digest(tag)[..24]);
    let request = client::post(address)
        .redact_url()
        .header(header::AUTHORIZATION.as_str(), authorization)
        .header("TTL", seconds.max(0).to_string())
        .header("Urgency", "high")
        .header("Topic", topic)
        .header(header::CONTENT_ENCODING.as_str(), "aes128gcm")
        .body(body, "application/octet-stream");
    match send_for_status(request, &target).await {
        Ok(status) if status.is_success() => Heard::Rang,
        Ok(StatusCode::NOT_FOUND | StatusCode::GONE | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => Heard::Gone,
        Ok(status) => Heard::Nothing(format!("The push service said {}", status.as_u16())),
        Err(_) => Heard::Nothing("The push service did not answer".into()),
    }
}

/// Says to a push service who sends, for the next 12 hours.
fn authorization(server: &PushServer<'_>, audience: &str) -> laravel::Result<String> {
    let encode = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let until = laravel::now().timestamp().checked_add(12.hours())?.as_second();
    let signed = format!(
        "{}.{}",
        encode(json!({ "typ": "JWT", "alg": "ES256" })),
        encode(json!({ "aud": audience, "exp": until, "sub": server.contact })),
    );
    let signature = server
        .keys
        .sign(&SystemRandom::new(), signed.as_bytes())
        .map_err(|_| laravel::Error::msg("No knock was signed"))?;
    Ok(format!(
        "vapid t={signed}.{}, k={}",
        URL_SAFE_NO_PAD.encode(signature),
        URL_SAFE_NO_PAD.encode(server.keys.public_key())
    ))
}

fn lock_for(keys: &PhoneKeys, text: &[u8]) -> Result<Vec<u8>, Unspecified> {
    let (phone, secret) = keys.bytes().ok_or(Unspecified)?;
    let mut salt = [0; 16];
    rand::fill(&mut salt)?;
    lock(
        text,
        &phone,
        &secret,
        &agreement::PrivateKey::generate(&ECDH_P256)?,
        salt,
    )
}

/// Locks a text with the keys of a phone, in one record (RFC 8188). `mine` and `salt` are for this text only.
pub fn lock(
    text: &[u8],
    phone: &[u8],
    secret: &[u8],
    mine: &agreement::PrivateKey,
    salt: [u8; 16],
) -> Result<Vec<u8>, Unspecified> {
    let public = mine.compute_public_key()?;
    let info = [b"WebPush: info\0".as_slice(), phone, public.as_ref()];
    let shared: [u8; 32] = agreement::agree(mine, UnparsedPublicKey::new(&ECDH_P256, phone), Unspecified, |shared| {
        expand(&Salt::new(HKDF_SHA256, secret).extract(shared), &info)
    })?;
    let secrets = Salt::new(HKDF_SHA256, &salt).extract(&shared);
    let key: [u8; 16] = expand(&secrets, &[b"Content-Encoding: aes128gcm\0"])?;
    let nonce: [u8; 12] = expand(&secrets, &[b"Content-Encoding: nonce\0"])?;

    // 2 marks the last record.
    let mut record = [text, &[2]].concat();
    LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key)?).seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::empty(),
        &mut record,
    )?;
    let size = RECORD_SIZE.to_be_bytes();
    Ok([&salt, size.as_slice(), &[65], public.as_ref(), &record].concat())
}

struct Bytes(usize);

impl KeyType for Bytes {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand<const SIZE: usize>(secrets: &Prk, info: &[&[u8]]) -> Result<[u8; SIZE], Unspecified> {
    let mut out = [0; SIZE];
    secrets.expand(info, Bytes(SIZE))?.fill(&mut out)?;
    Ok(out)
}

/// A new public and private key for a server, in base64url.
pub fn new_keys() -> laravel::Result<(String, String)> {
    let failed = |_: Unspecified| laravel::Error::msg("No key was made");
    let pair = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING).map_err(failed)?;
    let private = pair.private_key().as_be_bytes().map_err(failed)?;
    Ok((
        URL_SAFE_NO_PAD.encode(pair.public_key()),
        URL_SAFE_NO_PAD.encode(private.as_ref()),
    ))
}
