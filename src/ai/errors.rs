use laravel::http::client;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("No AI model is set up for {0}")]
    Unconfigured(&'static str),
    #[error("This use of AI is turned off for this workspace")]
    TurnedOff,
    #[error("The provider rejected the API key")]
    Auth,
    #[error("The server could not read the stored API key")]
    KeyUnreadable,
    #[error("The provider rate-limited the request")]
    RateLimited,
    #[error("The provider timed out")]
    Timeout,
    #[error("The provider could not be reached")]
    Unreachable,
    #[error("The provider URL is blocked: {0}")]
    BlockedUrl(String),
    #[error("The model's reply did not match the expected format")]
    SchemaInvalid,
    #[error("The model's reply was cut off at its token limit")]
    Truncated,
    #[error("The model declined to answer this request")]
    Refused,
    #[error("The provider or model does not support this request")]
    Unsupported,
    #[error("This workspace has used its AI budget for the month")]
    Budget,
    /// The monthly cap on requests, which counts for free models too.
    #[error("This workspace has used its AI budget for the month")]
    RequestCap,
    #[error("The AI has used its money for today. You can type the numbers in the boxes. The AI is back tomorrow")]
    DailyLimit,
    /// The day of the server ends at midnight UTC, so the text does not name tomorrow.
    #[error(
        "The AI on this server has used its money for today. You can type the numbers in the boxes. Try again later"
    )]
    ServerLimit,
    #[error(
        "This is more than the AI may cost in one day here. An admin can raise the limit or pick a cheaper model. You can type the numbers in the boxes"
    )]
    OverDailyLimit,
    #[error(
        "This is more than the AI may cost in one day on this server. An admin can pick a cheaper model. You can type the numbers in the boxes"
    )]
    OverServerLimit,
    #[error(
        "This workspace has a money limit for AI, and no model for this has both token prices. Add them in the AI settings"
    )]
    NoPrice,
    #[error("The AI cannot be called while a database transaction is open")]
    InTransaction,
    #[error("The provider returned HTTP {0}")]
    Provider(u16),
}

impl AiError {
    pub fn class(&self) -> &'static str {
        match self {
            Self::Unconfigured(_) => "unconfigured",
            Self::TurnedOff => "turned_off",
            Self::Auth => "auth",
            Self::KeyUnreadable => "key_unreadable",
            Self::RateLimited => "rate_limited",
            Self::Timeout => "timeout",
            Self::Unreachable => "unreachable",
            Self::BlockedUrl(_) => "blocked_url",
            Self::SchemaInvalid => "schema_invalid",
            Self::Truncated => "truncated",
            Self::Refused => "refused",
            Self::Unsupported => "unsupported",
            Self::Budget | Self::RequestCap => "budget",
            Self::DailyLimit => "daily_limit",
            Self::ServerLimit => "server_limit",
            Self::OverDailyLimit => "over_daily_limit",
            Self::OverServerLimit => "over_server_limit",
            Self::NoPrice => "no_price",
            Self::InTransaction => "in_transaction",
            Self::Provider(_) => "provider",
        }
    }

    /// Whether a model was asked and failed. A model that does not support the request counts as not asked.
    pub fn was_asked(&self) -> bool {
        match self {
            Self::Auth
            | Self::RateLimited
            | Self::Timeout
            | Self::Unreachable
            | Self::SchemaInvalid
            | Self::Truncated
            | Self::Refused
            | Self::Provider(_) => true,
            Self::Unconfigured(_)
            | Self::TurnedOff
            | Self::KeyUnreadable
            | Self::BlockedUrl(_)
            | Self::Unsupported
            | Self::Budget
            | Self::RequestCap
            | Self::DailyLimit
            | Self::ServerLimit
            | Self::OverDailyLimit
            | Self::OverServerLimit
            | Self::NoPrice
            | Self::InTransaction => false,
        }
    }

    /// Whether a limit on money refused the call. A cheaper model may still fit.
    pub fn is_money_limit(&self) -> bool {
        matches!(
            self,
            Self::Budget | Self::DailyLimit | Self::ServerLimit | Self::OverDailyLimit | Self::OverServerLimit
        )
    }

    /// Whether the next model in the fallback chain is worth trying.
    pub fn falls_back(&self) -> bool {
        !matches!(
            self,
            Self::Unconfigured(_) | Self::TurnedOff | Self::RequestCap | Self::NoPrice | Self::InTransaction
        )
    }

    pub(crate) fn from_status(status: u16) -> Self {
        match status {
            401 | 403 => Self::Auth,
            429 => Self::RateLimited,
            400 | 404 | 405 | 415 | 422 => Self::Unsupported,
            408 | 504 => Self::Timeout,
            other => Self::Provider(other),
        }
    }

    pub(crate) fn from_client(error: client::Error) -> Self {
        match error {
            client::Error::Connection(err) if err.is_timeout() => Self::Timeout,
            client::Error::Connection(_) => Self::Unreachable,
            client::Error::Status(response) => Self::from_status(response.status().as_u16()),
            client::Error::Decode(_) => Self::SchemaInvalid,
            _ => Self::Unsupported,
        }
    }
}
