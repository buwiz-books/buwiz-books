use std::str::FromStr;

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
pub struct EveningWords {
    /// A model with made-up answers for tests and pictures. A live server does not read it.
    #[env("BOOKS_EVENING_WORDS_TEST_MODEL")]
    pub test_model: Option<String>,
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
