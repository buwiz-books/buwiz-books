use laravel::{db, str::Uuid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::attachments::{Snapshot, decode_images, validate_snapshots};
use super::periods::{Calendar, Period, Range, valid_ranges};
use super::tmp::{Operation, Parameter, Registry, TokenKind};
use crate::accounting::{LedgerQueryFilter, PHILIPPINES};
use crate::models::WorkspaceRole;
use crate::tenancy::WorkspaceContext;

const REPORTS: &[(&str, &str)] = &[
    ("profit-loss", "Profit & Loss"),
    ("trial-balance", "Trial Balance"),
    ("balance-sheet", "Balance Sheet"),
    ("cash-flow", "Cash Flow"),
    ("general-ledger", "General Ledger"),
    ("tax-summary", "Tax Summary"),
];

#[derive(Serialize, Deserialize, db::FromRow)]
pub struct Candidate {
    pub value: String,
    pub label: String,
    pub detail: String,
    pub version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    pub kind: TokenKind,
    pub query: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Lookup {
    Text(String),
    Id { id: Uuid },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "page", rename_all = "snake_case", deny_unknown_fields)]
pub enum View {
    Dashboard {},
    Ledger {
        filter: Box<LedgerQueryFilter>,
    },
    Category {
        id: Uuid,
        period: Range,
        include_children: bool,
        tab: String,
    },
    Accounts {
        id: Option<Uuid>,
        search: Option<String>,
        status: Vec<String>,
        types: Vec<String>,
        subtypes: Vec<String>,
    },
    Financials {
        report: String,
        period: Range,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case", deny_unknown_fields)]
pub enum Token {
    Account(Lookup),
    Category(Lookup),
    Party(Lookup),
    Department(Lookup),
    Location(Lookup),
    Journal(Lookup),
    Report(String),
    Period(Period),
    View(View),
    File(Vec<String>),
    Snapshot(Vec<Snapshot>),
    Boolean(bool),
    Enum(String),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub(crate) operation: String,
    pub(crate) field: String,
}

pub(crate) fn check_range_count(count: usize, op: &Operation) -> laravel::Result<()> {
    let limit = op.limits.max_ranges;
    if count > limit {
        laravel::abort!(422, "Too many date ranges: this field accepts at most {limit}")
    }
    Ok(())
}

impl Binding {
    fn operation<'a>(&self, registry: &'a Registry, role: WorkspaceRole) -> laravel::Result<&'a Operation> {
        let Some(op) = registry.fillable_for_role(role).find(|op| op.id == self.operation) else {
            laravel::abort!(403, "Operation unavailable")
        };
        Ok(op)
    }

    pub fn parameter<'a>(
        &self,
        registry: &'a Registry,
        role: WorkspaceRole,
        kind: TokenKind,
    ) -> laravel::Result<&'a Parameter> {
        let op = self.operation(registry, role)?;
        let Some(p) = op.parameters.iter().find(|p| p.name == self.field && p.kind == kind) else {
            laravel::abort!(422, "Invalid operation field")
        };
        Ok(p)
    }
}

impl Token {
    fn kind(&self) -> TokenKind {
        match self {
            Self::Account(_) => TokenKind::Account,
            Self::Category(_) => TokenKind::Category,
            Self::Party(_) => TokenKind::Party,
            Self::Department(_) => TokenKind::Department,
            Self::Location(_) => TokenKind::Location,
            Self::Journal(_) => TokenKind::Journal,
            Self::Report(_) => TokenKind::Report,
            Self::Period(_) => TokenKind::Period,
            Self::View(_) => TokenKind::View,
            Self::File(_) => TokenKind::File,
            Self::Snapshot(_) => TokenKind::Snapshot,
            Self::Boolean(_) => TokenKind::Boolean,
            Self::Enum(_) => TokenKind::Enum,
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Resolution {
    Resolved {
        kind: TokenKind,
        label: String,
        data: Value,
        provenance: &'static str,
    },
    Ambiguous {
        candidates: Vec<Candidate>,
    },
    NotMapped,
    Denied,
    Unverified {
        kind: TokenKind,
        count: usize,
    },
}

fn check_text(text: &str) -> laravel::Result<()> {
    if text.len() > 512 || text.chars().any(char::is_control) {
        laravel::abort!(422, "Invalid token text");
    }
    Ok(())
}

pub struct Resolver<'a> {
    pub context: WorkspaceContext,
    pub calendar: Calendar,
    pub registry: &'a Registry,
    pub binding: Option<Binding>,
}

pub(crate) trait TokenResolver {
    async fn candidates(&self, input: Completion) -> laravel::Result<Vec<Candidate>>;
    async fn resolve(&self, token: Token) -> laravel::Result<Resolution>;
}

impl TokenResolver for Resolver<'_> {
    async fn candidates(&self, input: Completion) -> laravel::Result<Vec<Candidate>> {
        if let Some(binding) = &self.binding {
            binding.parameter(self.registry, self.context.role, input.kind)?;
        }
        let query = input.query.as_deref().unwrap_or_default().trim();
        check_text(query)?;
        match input.kind {
            TokenKind::Report => Ok(self.reports(query, false).await?),
            TokenKind::Period => Ok([("this_month", "This month"), ("this_quarter", "This quarter")]
                .into_iter()
                .filter(|(_, label)| label.to_lowercase().contains(&query.to_lowercase()))
                .map(|(key, label)| Candidate {
                    value: key.into(),
                    label: label.into(),
                    detail: format!("Through {}", self.calendar.today),
                    version: self.calendar.today.to_string(),
                })
                .collect()),
            TokenKind::Account
            | TokenKind::Category
            | TokenKind::Journal
            | TokenKind::Party
            | TokenKind::Location
            | TokenKind::Department => self.records(input.kind, query, None, false).await,
            _ => laravel::abort!(422, "No completion for this token kind"),
        }
    }

    async fn resolve(&self, token: Token) -> laravel::Result<Resolution> {
        use TokenKind as K;
        let kind = token.kind();
        let parameter = self
            .binding
            .as_ref()
            .map(|b| b.parameter(self.registry, self.context.role, kind))
            .transpose()?;
        let (kind, lookup) = match token {
            Token::Account(v) => (K::Account, v),
            Token::Category(v) => (K::Category, v),
            Token::Journal(v) => (K::Journal, v),
            Token::Party(v) => (K::Party, v),
            Token::Department(v) => (K::Department, v),
            Token::Location(v) => (K::Location, v),
            Token::Report(v) => (K::Report, Lookup::Text(v)),
            Token::Period(period) => {
                let Some(ranges) = period.resolve(self.calendar) else {
                    laravel::abort!(422, "Invalid, overlapping or excessive period")
                };
                if let Some(binding) = &self.binding {
                    check_range_count(ranges.len(), binding.operation(self.registry, self.context.role)?)?;
                }
                let label = match ranges.as_slice() {
                    [r] if r.from == r.to => r.from.to_string(),
                    [r] => format!("{} – {}", r.from, r.to),
                    _ => format!("{} ranges", ranges.len()),
                };
                return Ok(Resolution::Resolved {
                    kind: K::Period,
                    label,
                    data: json!({"period":period,"ranges":ranges,"calendar":self.calendar}),
                    provenance: "workspace_calendar",
                });
            }
            Token::View(view) => return self.view(view).await,
            Token::File(images) => {
                if images.is_empty() {
                    laravel::abort!(422, "Missing image")
                }
                decode_images(&images)?;
                return Ok(Resolution::Unverified {
                    kind,
                    count: images.len(),
                });
            }
            Token::Snapshot(snapshots) => {
                if snapshots.is_empty() {
                    laravel::abort!(422, "Missing snapshot")
                }
                validate_snapshots(&snapshots)?;
                return Ok(Resolution::Unverified {
                    kind,
                    count: snapshots.len(),
                });
            }
            Token::Enum(value) => {
                if !parameter.is_some_and(|p| p.values.contains(&value)) {
                    laravel::abort!(422, "Unsupported choice")
                }
                return Ok(Resolution::Resolved {
                    kind,
                    label: value.clone(),
                    data: json!(value),
                    provenance: "catalog",
                });
            }
            Token::Boolean(value) => {
                if parameter.is_none() {
                    laravel::abort!(422, "Missing field")
                }
                return Ok(Resolution::Resolved {
                    kind,
                    label: if value { "Yes" } else { "No" }.into(),
                    data: json!(value),
                    provenance: "catalog",
                });
            }
        };
        let (text, id) = match lookup {
            Lookup::Id { id } => (String::new(), Some(id)),
            Lookup::Text(s) => (s.trim().to_owned(), None),
        };
        check_text(&text)?;
        if text.is_empty() && id.is_none() {
            laravel::abort!(422, "Enter a token value")
        }
        let mut matches = if kind == K::Report {
            self.reports(&text, true).await?
        } else {
            self.records(kind, &text, id, true).await?
        };
        Ok(match matches.len() {
            0 if id.is_some() => Resolution::Denied,
            0 => Resolution::NotMapped,
            1 => {
                let record = matches.remove(0);
                Resolution::Resolved {
                    kind,
                    label: record.label.clone(),
                    data: json!(record),
                    provenance: if kind == K::Report {
                        "catalog"
                    } else {
                        "workspace_record"
                    },
                }
            }
            _ => Resolution::Ambiguous { candidates: matches },
        })
    }
}

impl Resolver<'_> {
    async fn records(
        &self,
        kind: TokenKind,
        text: &str,
        id: Option<Uuid>,
        exact: bool,
    ) -> laravel::Result<Vec<Candidate>> {
        let ws = self.context.workspace_id;
        let source = match kind {
            TokenKind::Account | TokenKind::Category => "account",
            TokenKind::Party => "party",
            TokenKind::Department => "department",
            TokenKind::Location => "location",
            TokenKind::Journal => "journal",
            _ => laravel::abort!(422, "Unsupported record kind"),
        };
        // Exact matching happens before the limit. A truncated prefix list is never proof of uniqueness.
        db::query!(
            "WITH records AS (
                SELECT a.id, a.name, a.account_number AS code, a.updated_at,
                       concat_ws(' · ', a.account_number, p.name, CASE WHEN NOT a.is_active THEN 'Inactive' END) AS detail
                FROM accounts a LEFT JOIN accounts p ON p.id=a.parent_id AND p.workspace_id=a.workspace_id
                WHERE a.workspace_id={ws} AND {source}='account'
                UNION ALL
                SELECT id,name,NULL,updated_at,concat_ws(' · ',party_type,CASE WHEN NOT is_active THEN 'Inactive' END)
                FROM parties WHERE workspace_id={ws} AND {source}='party'
                UNION ALL
                SELECT id,name,code,updated_at,concat_ws(' · ',code,CASE WHEN NOT is_active THEN 'Inactive' END)
                FROM dimensions WHERE workspace_id={ws} AND dimension_type={source} AND {source} IN ('department','location')
                UNION ALL
                SELECT id,COALESCE(entry_number,'Draft'),CASE WHEN entry_number IS NULL THEN description END,
                       updated_at,concat_ws(' · ',entry_date,status)
                FROM journal_headers WHERE workspace_id={ws} AND {source}='journal'
            )
            SELECT id::text AS value, name AS label, detail, updated_at::text AS version
            FROM records
            WHERE CASE WHEN {id}::uuid IS NOT NULL THEN id={id}
                       WHEN {exact} THEN lower(name)=lower({text}) OR lower(code)=lower({text})
                       ELSE strpos(lower(name),lower({text}))>0 OR strpos(lower(code),lower({text}))>0 END
            ORDER BY CASE WHEN lower(code)=lower({text}) OR lower(name)=lower({text}) THEN 0
                          WHEN starts_with(lower(name),lower({text})) THEN 1 ELSE 2 END,
                     lower(name), code, id LIMIT 20"
        ).select_as().await
    }

    /// The tax summary is a BIR report, so only a workspace in the Philippines has it.
    async fn reports(&self, query: &str, exact: bool) -> laravel::Result<Vec<Candidate>> {
        let mut found = reports(query, exact);
        if found.iter().any(|report| report.value == "tax-summary") {
            let workspace_id = self.context.workspace_id;
            let country: Option<String> = db::query!("SELECT country_code FROM workspaces WHERE id = {workspace_id}")
                .scalar::<Option<String>>()
                .await?
                .flatten();
            if country.as_deref() != Some(PHILIPPINES) {
                found.retain(|report| report.value != "tax-summary");
            }
        }
        Ok(found)
    }

    async fn view(&self, view: View) -> laravel::Result<Resolution> {
        use TokenKind as K;
        let mut refs = Vec::new();
        let (page, valid) = match &view {
            View::Dashboard {} => ("Dashboard", true),
            View::Financials { report, period } => (
                "Financials",
                REPORTS.iter().any(|(key, _)| *key == report) && valid_ranges(&[*period]),
            ),
            View::Category { id, period, tab, .. } => {
                refs.push((K::Category, *id));
                (
                    "Category",
                    valid_ranges(&[*period]) && matches!(tab.as_str(), "transactions" | "subcategories"),
                )
            }
            View::Accounts {
                id,
                search,
                status,
                types,
                subtypes,
            } => {
                refs.extend(id.map(|v| (K::Account, v)));
                check_text(search.as_deref().unwrap_or_default())?;
                (
                    "Accounts",
                    allowed(status, &["active", "deactivated"])
                        && allowed(
                            types,
                            &[
                                "asset",
                                "liability",
                                "equity",
                                "revenue",
                                "expense",
                                "cost_of_revenue",
                                "other_income",
                                "other_expense",
                            ],
                        )
                        && subtypes.len() <= 64
                        && subtypes.iter().all(|s| s.len() <= 128 && !s.is_empty()),
                )
            }
            View::Ledger { filter: f } => {
                refs.extend(f.account_id.map(|v| (K::Account, v)));
                for (kind, ids) in [
                    (K::Account, &f.account_ids),
                    (K::Party, &f.party_ids),
                    (K::Location, &f.location_ids),
                    (K::Department, &f.department_ids),
                ] {
                    refs.extend(ids.iter().map(|id| (kind, *id)));
                }
                check_text(f.q.as_deref().unwrap_or_default())?;
                (
                    "Ledger",
                    matches!((f.date_from,f.date_to),(Some(from),Some(to)) if valid_ranges(&[Range{from,to}]))
                        && !matches!((&f.amount_min,&f.amount_max),(Some(min),Some(max)) if min>max)
                        && allowed(&f.statuses, &["draft", "posted", "void", "voided"])
                        && allowed(&f.types, &["pay_in", "pay_out", "transfer", "journal"])
                        && allowed(&f.matched, &["matched", "unmatched"])
                        && allowed(
                            &f.sources,
                            &["manual", "import", "invoice", "bill", "reconciliation", "system"],
                        ),
                )
            }
        };
        if !valid || refs.len() > 10 {
            laravel::abort!(422, "Unsupported view or filters")
        }
        let mut records = Vec::new();
        for (kind, id) in refs {
            let Some(candidate) = self.records(kind, "", Some(id), true).await?.pop() else {
                return Ok(Resolution::Denied);
            };
            records.push(candidate);
        }
        Ok(Resolution::Resolved {
            kind: K::View,
            label: page.into(),
            data: json!({"view":view,"references":records}),
            provenance: "validated_input",
        })
    }
}

fn allowed(values: &[String], choices: &[&str]) -> bool {
    values.len() <= choices.len() && values.iter().all(|v| choices.contains(&v.as_str()))
}

fn reports(query: &str, exact: bool) -> Vec<Candidate> {
    let q = query.to_lowercase();
    REPORTS
        .iter()
        .filter(|(key, label)| {
            if exact {
                *key == q || label.to_lowercase() == q
            } else {
                key.contains(&q) || label.to_lowercase().contains(&q)
            }
        })
        .map(|(key, label)| Candidate {
            value: key.to_string(),
            label: label.to_string(),
            detail: "Report".into(),
            version: "1".into(),
        })
        .collect()
}
