use laravel::config::Section;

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
}
