use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use laravel::config::Section;
use laravel::numeric::Decimal;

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

/// Where the makers of phones can reach the people who run this server.
#[derive(Debug, Clone)]
pub struct PushContact(pub String);

impl FromStr for PushContact {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.starts_with("mailto:") || text.starts_with("https://") {
            Ok(Self(text.into()))
        } else {
            Err("it must start with mailto: or https://")
        }
    }
}

#[derive(Debug, Clone, Section)]
pub struct WebPush {
    #[env("WEB_PUSH_PUBLIC_KEY")]
    public_key: Option<PushKey<65>>,
    #[env("WEB_PUSH_PRIVATE_KEY")]
    private_key: Option<PushKey<32>>,
    #[env("WEB_PUSH_CONTACT")]
    contact: Option<PushContact>,
}

/// What a knock is signed with.
#[derive(Debug, Clone, Copy)]
pub struct PushServer<'a> {
    pub public_key: &'a [u8],
    pub private_key: &'a [u8],
    pub contact: &'a str,
}

impl WebPush {
    /// Nothing while one of the three values is empty: then push is off.
    pub fn server(&self) -> Option<PushServer<'_>> {
        Some(PushServer {
            public_key: &self.public_key.as_ref()?.0,
            private_key: &self.private_key.as_ref()?.0,
            contact: &self.contact.as_ref()?.0,
        })
    }
}
