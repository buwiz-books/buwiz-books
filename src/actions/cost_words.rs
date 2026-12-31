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
/// Decided: each step counts only when it gives exactly one open cost account, and else the next step decides. With two,
/// nobody knows which one was meant. The price is that a cost that no step knows is moved by hand later.
pub(super) async fn account_for(workspace_id: Uuid, what: &str) -> laravel::Result<CostAccount> {
    if let Some(account) = by_meaning(workspace_id, what).await? {
        return Ok(account);
    }
    if let Some(account) = by_name(workspace_id, what).await? {
        return Ok(account);
    }
    let account = CategoryMappingService::find_account(workspace_id, "default_expense")
        .await?
        .ok_or_else(|| {
            laravel::Error::msg("This business has no account for its costs. Choose a list of accounts first.")
        })?;
    Ok(CostAccount {
        id: account.id,
        account_number: account.account_number,
        name: account.name,
    })
}

async fn by_meaning(workspace_id: Uuid, what: &str) -> laravel::Result<Option<CostAccount>> {
    let accounts = match meaning(what) {
        Some(Meaning::Mapping(source_key)) => {
            db::query!(
                "SELECT a.id, a.account_number, a.name
                 FROM category_mappings m
                 JOIN accounts a ON a.workspace_id = m.workspace_id AND a.id = m.account_id
                 WHERE m.workspace_id = {workspace_id} AND m.mapping_type = 'core' AND m.source_key = {source_key}
                   AND a.is_active AND a.account_type IN ('expense', 'cost_of_revenue')
                 LIMIT 2"
            )
            .select_as()
            .await?
        }
        Some(Meaning::Subtype(subtype)) => {
            db::query!(
                "SELECT id, account_number, name FROM accounts
                 WHERE workspace_id = {workspace_id} AND is_active AND account_type = 'expense'
                   AND subtype = {subtype}
                 LIMIT 2"
            )
            .select_as()
            .await?
        }
        None => return Ok(None),
    };
    Ok(only_one(accounts))
}

async fn by_name(workspace_id: Uuid, what: &str) -> laravel::Result<Option<CostAccount>> {
    let name = what.to_lowercase();
    let name = name.strip_suffix(" expense").unwrap_or(&name);
    let accounts = db::query!(
        "SELECT id, account_number, name FROM accounts
         WHERE workspace_id = {workspace_id} AND is_active
           AND account_type IN ('expense', 'cost_of_revenue')
           AND regexp_replace(lower(name), ' expense$', '') = {name}
         LIMIT 2"
    )
    .select_as()
    .await?;
    Ok(only_one(accounts))
}

fn only_one(mut accounts: Vec<CostAccount>) -> Option<CostAccount> {
    if accounts.len() == 1 { accounts.pop() } else { None }
}
