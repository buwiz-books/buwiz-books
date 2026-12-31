//! Which account a cost belongs to, from the words of the person.

use laravel::db;
use laravel::str::Uuid;

use crate::accounting::CategoryMappingService;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Meaning {
    /// The account of this `core` mapping.
    Mapping(&'static str),
    /// The account with this subtype, for a cost without a mapping of its own.
    Subtype(&'static str),
}

const WORDS: &[(&[&str], Meaning)] = &[
    (&["market", "palengke"], Meaning::Mapping("default_cogs")),
    (
        &["helper", "helpers", "washer", "washers", "sweldo"],
        Meaning::Mapping("helpers_pay"),
    ),
    (
        &["light", "light bill", "water", "water bill"],
        Meaning::Subtype("utilities"),
    ),
];

/// Decided: a word counts only when it is all that the person wrote, so "water bottles to sell" is not the water bill.
/// The price is that "market, fish" goes to Operating Expenses. The person sees the account before they save.
fn meaning(what: &str) -> Option<Meaning> {
    let what = what.to_lowercase();
    WORDS
        .iter()
        .find(|(words, _)| words.contains(&what.as_str()))
        .map(|(_, meaning)| *meaning)
}

#[derive(Debug, db::FromRow)]
pub(super) struct CostAccount {
    pub id: Uuid,
    pub account_number: String,
    pub name: String,
}

/// The account of a cost: the table of words, then an account with that name, and for every other word Operating
/// Expenses.
///
/// Decided: a name or a subtype counts only when exactly one open cost account has it. With two, nobody knows which one
/// was meant, so it is an "other word". The price is that such a cost is moved by hand later.
pub(super) async fn account_for(workspace_id: Uuid, what: &str) -> laravel::Result<CostAccount> {
    let found = match meaning(what) {
        Some(Meaning::Mapping(source_key)) => mapped(workspace_id, source_key).await?,
        Some(Meaning::Subtype(subtype)) => only_one(
            db::query!(
                "SELECT id, account_number, name FROM accounts
                 WHERE workspace_id = {workspace_id} AND is_active AND account_type = 'expense'
                   AND subtype = {subtype}
                 LIMIT 2"
            )
            .select_as()
            .await?,
        ),
        None => {
            let name = what.to_lowercase();
            let name = name.strip_suffix(" expense").unwrap_or(&name);
            only_one(
                db::query!(
                    "SELECT id, account_number, name FROM accounts
                     WHERE workspace_id = {workspace_id} AND is_active
                       AND account_type IN ('expense', 'cost_of_revenue')
                       AND regexp_replace(lower(name), ' expense$', '') = {name}
                     LIMIT 2"
                )
                .select_as()
                .await?,
            )
        }
    };
    if let Some(account) = found {
        return Ok(account);
    }
    mapped(workspace_id, "default_expense").await?.ok_or_else(|| {
        laravel::Error::msg("This business has no account for its costs. Choose a list of accounts first.")
    })
}

async fn mapped(workspace_id: Uuid, source_key: &str) -> laravel::Result<Option<CostAccount>> {
    let account = CategoryMappingService::find_account(workspace_id, source_key).await?;
    Ok(account.map(|account| CostAccount {
        id: account.id,
        account_number: account.account_number,
        name: account.name,
    }))
}

fn only_one(mut accounts: Vec<CostAccount>) -> Option<CostAccount> {
    if accounts.len() == 1 { accounts.pop() } else { None }
}
