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

#[derive(Debug, Clone, Section)]
pub struct AiLimits {
    /// The most that the AI may cost all businesses of this server together in one day.
    #[env("BOOKS_AI_SERVER_DAILY_LIMIT_USD", default = Decimal::from(5))]
    pub server_daily_usd: Decimal,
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
