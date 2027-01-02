use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::config::Section;
use laravel::numeric::Decimal;

use crate::http::outbound::validate_outbound_url;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

#[derive(Debug, Clone, Section)]
pub struct Assistant {
    #[env("BOOKS_ACTIVITY_PILOT", default = false)]
    pub activity_pilot: bool,
    #[env("BOOKS_ASSISTANT_PLANNING", default = true)]
    pub planning_enabled: bool,
    #[env("BOOKS_ASSISTANT_DRAFT_WRITES", default = false)]
    pub draft_writes_enabled: bool,
    #[env("BOOKS_ASSISTANT_CHAT")]
    pub chat: Option<bool>,
}

/// An amount in USD that is never below zero.
#[derive(Debug, Clone)]
pub struct UsdLimit(Decimal);

impl FromStr for UsdLimit {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse()
            .ok()
            .filter(|amount| *amount >= Decimal::from(0))
            .map(Self)
            .ok_or("it must be an amount in USD, 0 or more")
    }
}

#[derive(Debug, Clone, Section)]
pub struct AiLimits {
    /// The most that the AI may cost all businesses of this server together in one day.
    #[env("BOOKS_AI_SERVER_DAILY_LIMIT_USD", default = UsdLimit(Decimal::from(5)))]
    server_daily: UsdLimit,
    /// The most that one business may use in one day, whatever its admins type.
    #[env("BOOKS_AI_BUSINESS_DAILY_MAX_USD", default = UsdLimit(Decimal::from(1)))]
    business_daily_max: UsdLimit,
}

impl AiLimits {
    pub fn for_server(&self) -> Decimal {
        self.server_daily.0.clone()
    }

    /// The most that this server lets one business use in one day.
    pub fn for_business(&self) -> Decimal {
        self.business_daily_max.0.clone().min(self.for_server())
    }

    /// The most that this server lets one business use in one day of the server, which touches at most two days
    /// of a business.
    pub fn for_business_in_server_day(&self) -> Decimal {
        self.business_daily_max.0.clone() * Decimal::from(2)
    }
}

#[derive(Debug, Clone, Section)]
pub struct SignUp {
    #[env("BOOKS_SIGN_UP")]
    pub mode: Option<String>,
    #[env("BOOKS_FOUNDERS", separator = ",")]
    pub founders: Vec<String>,
}

#[derive(Debug, Clone, Section)]
pub struct QuickbooksMigration {
    #[env("BOOKS_QUICKBOOKS_MIGRATION", default = false)]
    pub enabled: bool,
}

/// A key of this server for knocks on phones, as `push:keys` prints it: `SIZE` bytes in base64url.
#[derive(Clone)]
pub struct PushKey<const SIZE: usize>(pub [u8; SIZE]);

impl<const SIZE: usize> FromStr for PushKey<SIZE> {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let bytes = URL_SAFE_NO_PAD.decode(text).ok();
        bytes
            .and_then(|bytes| bytes.try_into().ok())
            .map(Self)
            .ok_or("it must be a key that push:keys printed")
    }
}

impl<const SIZE: usize> fmt::Debug for PushKey<SIZE> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("PushKey(hidden)")
    }
}

/// Whether the makers of phones can reach somebody there: a mail address or a page, on a domain that everybody finds.
pub fn is_public_contact(contact: &str) -> bool {
    let is_public = |page: &str| {
        validate_outbound_url(page, false)
            .ok()
            .filter(|target| target.host.trim_end_matches('.').contains('.') && target.host.parse::<IpAddr>().is_err())
    };
    match contact.strip_prefix("mailto:").map(|address| address.rsplit_once('@')) {
        Some(Some((name, domain))) => {
            let is_name = !name.is_empty() && !name.contains(|letter: char| letter.is_whitespace() || letter == '@');
            is_name
                && is_public(&format!("https://{domain}"))
                    .is_some_and(|target| target.host.eq_ignore_ascii_case(domain))
        }
        Some(None) => false,
        None => is_public(contact).is_some(),
    }
}

#[derive(Debug, Clone, Section)]
pub struct WebPush {
    #[env("WEB_PUSH_PUBLIC_KEY")]
    public_key: Option<PushKey<65>>,
    #[env("WEB_PUSH_PRIVATE_KEY")]
    private_key: Option<PushKey<32>>,
    #[env("WEB_PUSH_CONTACT")]
    contact: Option<String>,
}

/// What a knock is signed with.
pub struct PushServer<'a> {
    pub keys: EcdsaKeyPair,
    pub contact: &'a str,
}

impl WebPush {
    /// Nothing while one of the three values is empty, the two keys do not belong together, or the contact is on no public
    /// domain: then push is off.
    ///
    /// Decided: settings that the makers of phones refuse count as none, because no phone would take a knock. The price is
    /// that only the log says why, and everybody is asked by mail.
    pub fn server(&self) -> Option<PushServer<'_>> {
        let (public, private) = (self.public_key.as_ref()?, self.private_key.as_ref()?);
        let contact = self.contact.as_deref()?;
        if !is_public_contact(contact) {
            tracing::warn!("WEB_PUSH_CONTACT is no mailto: or https: address on a public domain, so push is off");
            return None;
        }
        let keys =
            EcdsaKeyPair::from_private_key_and_public_key(&ECDSA_P256_SHA256_FIXED_SIGNING, &private.0, &public.0)
                .inspect_err(|_| {
                    tracing::warn!("WEB_PUSH_PUBLIC_KEY and WEB_PUSH_PRIVATE_KEY are no pair, so push is off");
                })
                .ok()?;
        Some(PushServer { keys, contact })
    }
}
