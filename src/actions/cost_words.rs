//! Which account a cost belongs to, from the words of the person.

use laravel::db;
use laravel::str::Uuid;

use super::evening::{LineAccount, in_one};
use super::kinds::name_key;
use crate::accounting::CategoryMappingService;
use crate::models::Account;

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
    let what = name_key(what);
    WORDS
        .iter()
        .find(|(words, _)| words.contains(&what.as_str()))
        .map(|(_, meaning)| *meaning)
}

#[derive(Debug, Clone, db::FromRow)]
pub(super) struct CostAccount {
    pub id: Uuid,
    pub account_number: String,
    pub name: String,
}

impl From<Account> for CostAccount {
    fn from(account: Account) -> Self {
        Self {
            id: account.id,
            account_number: account.account_number,
            name: account.name,
        }
    }
}

/// The account of a cost: first the one open expense account with exactly the typed name, then the table of words, then
/// Operating Expenses.
///
/// Decided: an account that a person named wins over the table, and a step counts only when it gives exactly one open
/// account. With two, nobody knows which one was meant, and the next step decides. The price is that a cost that no step
/// knows is moved by hand later. An account of `held`, which a saved day has already, counts as open.
pub(super) async fn account_for(workspace_id: Uuid, what: &str, held: &[Uuid]) -> laravel::Result<CostAccount> {
    if let Some(account) = by_name(workspace_id, what, held).await? {
        return Ok(account);
    }
    if let Some(account) = by_meaning(workspace_id, what, held).await? {
        return Ok(account);
    }
    if let Some(LineAccount::Known(account)) = LineAccount::held(workspace_id, "default_expense", held).await? {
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

async fn by_meaning(workspace_id: Uuid, what: &str, held: &[Uuid]) -> laravel::Result<Option<CostAccount>> {
    let held = in_one(held);
    let accounts = match meaning(what) {
        Some(Meaning::Mapping(source_key)) => {
            db::query!(
                "SELECT a.id, a.account_number, a.name
                 FROM category_mappings m
                 JOIN accounts a ON a.workspace_id = m.workspace_id AND a.id = m.account_id
                 WHERE m.workspace_id = {workspace_id} AND m.mapping_type = 'core' AND m.source_key = {source_key}
                   AND (a.is_active OR a.id = ANY(string_to_array({held}, ',')::uuid[]))
                   AND a.account_type IN ('expense', 'cost_of_revenue')
                 LIMIT 2"
            )
            .select_as()
            .await?
        }
        Some(Meaning::Subtype(subtype)) => {
            db::query!(
                "SELECT id, account_number, name FROM accounts
                 WHERE workspace_id = {workspace_id} AND account_type = 'expense' AND subtype = {subtype}
                   AND (is_active OR id = ANY(string_to_array({held}, ',')::uuid[]))
                 LIMIT 2"
            )
            .select_as()
            .await?
        }
        None => return Ok(None),
    };
    Ok(only_one(accounts))
}

/// "Rent" is also the name of the account "Rent Expense", when no account is called just "Rent".
async fn by_name(workspace_id: Uuid, what: &str, held: &[Uuid]) -> laravel::Result<Option<CostAccount>> {
    let held = in_one(held);
    let accounts: Vec<CostAccount> = db::query!(
        "SELECT id, account_number, name FROM accounts
         WHERE workspace_id = {workspace_id} AND (is_active OR id = ANY(string_to_array({held}, ',')::uuid[]))
           AND account_type IN ('expense', 'cost_of_revenue')"
    )
    .select_as()
    .await?;
    let without_expense = |name: &str| {
        let name = name_key(name);
        name.strip_suffix(" expense").unwrap_or(&name).to_string()
    };
    let (exact, others): (Vec<_>, Vec<_>) = accounts
        .into_iter()
        .filter(|account| without_expense(&account.name) == without_expense(what))
        .partition(|account| name_key(&account.name) == name_key(what));
    Ok(only_one(if exact.is_empty() { others } else { exact }))
}

fn only_one(mut accounts: Vec<CostAccount>) -> Option<CostAccount> {
    if accounts.len() == 1 { accounts.pop() } else { None }
}
