//! Cooperative lock-order tokens for cross-resource accounting writes.
//!
//! Canonical order for reconciliation, ingestion, migration reference-data/bank-staging, and ordinary
//! reference-data creation writers is:
//!
//! 0. the workspace migration authority state row when an operational journal-writing writer
//!    serializes with migration authority transitions,
//! 1. the statement-extraction row for extraction-scoped commit writers, then the `statement-bridge` token of its file,
//! 2. financial-account scope advisory token (multiple tokens are acquired in key order), then the workspace-keyed
//!    bank-import advisory token,
//! 3. the financial-account row when the account itself is mutated,
//! 4. an existing reconciliation row,
//! 5. the workspace row used by period/currency guards, or as the `FOR NO KEY UPDATE` mutex of the rule domain and of
//!    chart-of-accounts updates, and of journal imports,
//! 6. business-rule rows, then proposal rows/control-plane payload rows,
//! 7. ingestion compatibility and envelope rows,
//! 8. staging-assignment advisory tokens for proposal application/feedback writers,
//! 9. the workspace-keyed party-reference creation advisory token (transaction-scoped),
//! 10. ingestion item, journal, statement-line, target account, or target party rows,
//! 11. number-sequence rows. A number that is taken keeps its row locked until the transaction ends, so a
//!     writer that changes several existing journals locks all of them first, in the order of their IDs. It takes
//!     the reversal sequence before the sequences of the new entries, and those in the order of their keys.
//!     An entry takes its number when it is posted: whoever posts a draft locks its ingestion items before that.
//!
//! A bank import holds the bank-import token and the workspace row `FOR SHARE` until it ends. Another bank import of the
//! workspace waits for the token, so it sees the references of the first one. Other entries of the workspace are saved in
//! the meantime, and closing the books waits. An import that posts its entries takes both of their number sequences
//! before its first row, so only what needs a number of the same kind waits for it.
//!
//! The reservation of an AI call takes the token `ai-usage:{workspace}` after the connection and the model, in a short
//! transaction of its own that locks nothing else. No other writer takes it.
//!
//! Rows of `reconciliation_matches` come after the entries they refer to: every writer that adds, moves or deletes them
//! locks those entries first, in the order of their IDs. A match, its release and the ignoring of a statement line do so
//! `FOR SHARE`, after the reconciliation (a match also after its statement line). So do the finalization of a
//! reconciliation and a change of its period, which only read the matches. An amendment locks the entry it replaces and
//! then moves the matches of that entry without the lock of their reconciliation: while the entry is locked, a match
//! cannot be added or released, and a reconciliation cannot be finalized. Who waited for an entry reads the matches again,
//! because the amendment may have moved one. In that case the locks are given back and taken again for the entries of
//! now, so that they are always taken in the order of the IDs. After three times the request is refused.
//!
//! Writers may skip levels they do not use, but must not acquire a higher-numbered row before
//! a lower-numbered one. Party creation has no database uniqueness invariant, so cooperative
//! writers that create parties acquire the level-9 workspace-keyed advisory token before the
//! insert. Migration reference-data application holds that transaction-scoped token across its
//! canonical duplicate-active check and party insert; ordinary party creation acquires it before
//! its insert. The token does not order reads of existing parties or target-party row locks
//! because those writers do not create reference rows. Within migration reference-data
//! application, the workspace-scoped application advisory token and migration batch/control rows
//! are acquired before this level-9 party token; ordinary party creation does not acquire those
//! migration tokens, so it cannot invert that order. Migration journal/history commit acquires
//! its distinct workspace-keyed journal-history advisory token first, then migration batch/control
//! rows, workspace guard rows, mapped reference-target rows in canonical target-type/target-id order,
//! and finally journal rows. That token serializes only journal-history commit operations
//! for the workspace; it is distinct from the reference-data application token because journal
//! commit has an explicit completed-operation dependency and never holds the reference-application
//! token while posting. Migration bank-transaction staging acquires its own distinct
//! workspace-keyed staging advisory token first, then migration batch/object control rows, then the
//! level-2 financial-account scope tokens in canonical key order before financial-account,
//! ingestion-envelope, and ingestion-item writes. That staging token serializes only bank-staging
//! operations for the workspace; it is distinct because staging has an explicit completed
//! reference-application dependency and never holds the reference-application token while writing
//! ingestion rows. Ordinary journal writers do not acquire migration control-plane tokens,
//! so they cannot invert that migration order. Rule-proposal generation, simulation
//! materialization, and all business-rule mutation writers that lock an existing rule
//! (lifecycle transitions and edits) use workspace-before-business-rule/proposal order, but the
//! workspace lock is always the mutex-strength
//! `FOR NO KEY UPDATE` form rather than full `FOR UPDATE`. Pure proposal mutation writers lock only
//! proposal/control-plane rows and do not explicitly lock the workspace; their transient foreign-key
//! `FOR KEY SHARE` workspace references are compatible with that mutex. That strength still serializes
//! cooperative cross-domain writers while allowing the workspace references emitted by
//! proposal/rule/event child-row writes. No rule, proposal, generation, or feedback writer
//! may hold a full workspace `FOR UPDATE` row lock across child-row writes. A new reconciliation
//! cannot be locked before it exists; creation serializes on the financial-account token first,
//! which is also the token acquired by writers that later lock an existing reconciliation for the
//! same account.
//!
//! Journal creation with an idempotency key takes the action-key advisory token right after the level-0
//! guard and before it looks the key up, so that a repeated request waits and then finds the saved entry.
//! A request that creates several journals takes the tokens of all its keys there, in the order of the tokens,
//! and then creates the journals in the order of their number-sequence keys. It is limited to 500 journals,
//! because each token has a place in the lock table until the transaction ends.
//! Import and migration commits do not take it: they create thousands of keyed journals in one
//! transaction, and the lock table has no room for a token for each.
//!
//! At the door, nothing before the level-2 tokens takes any lock on the workspace row, also not through a foreign key.
//!
//! The door (`actions::door`) takes the level-0 guard, then the member row `FOR SHARE`, so that the role stays as it is
//! until the save ends, then the action-key token of the action and its repeat key, then the row of a shop day `FOR
//! UPDATE`, and then the levels above. A closing of a day, a fix of a day, a rest day, an Undo of a closing or of a
//! fix, a cost, and an Undo of a cost that the drawer of its shop paid take that row. A save makes it when it is not there yet, so that two people who close the
//! same day at the same moment see each other. A cost takes the row of its shop `FOR NO KEY UPDATE` right after these,
//! so that two people who save the same cost at the same moment see each other, and then the level-2 token of the place
//! that it was paid from. A closing of a day, a fix of a day, the first numbers of a shop and an Undo of one of
//! these take the row of the shop there in the same way, then the level-2 tokens of the places that they name, then the level-5 workspace mutex,
//! because they can make accounts and read what a person owes in every shop, and then the level-9 token, because they
//! can make people. A fix also takes the tokens of the places that the saved day names, and then the entries that it
//! takes back. A rest day takes the row of the shop there too. A closing and a rest day take
//! the row of the question of their day as their last one. A shop takes the token `shops` of the workspace there, then its own row when it is changed, then
//! the level-2 tokens of all places of the workspace, then the level-5 workspace mutex, because it can make accounts,
//! and then the row of its income account `FOR SHARE`, so that the account stays active until the save ends. It uses a
//! place only while it holds its token: when a place that it would use was made before it got the workspace row, it
//! gives the level-2 tokens and that row back and takes them again once, with the new place, and is refused when that
//! happens a second time. The removal of a member takes the `shops` token and then the rows of the shops that ask this
//! person, after the member row, and then the messages that wait for them. No other writer takes the `shops` token. The knock
//! takes the row of a shop `FOR SHARE`, so that a save of the day and a removal are over or wait, then the question of the
//! day and its message. The sending of a message takes only its row, and after the sending the rows of the phones in the
//! order in which they were added, and then the message again. Nothing is sent while a row is locked. A person who adds a phone takes their own
//! row of `users` `FOR NO KEY UPDATE` and then the rows of phones, so that their phones are counted one after the other. An Undo takes the
//! action-key token of its receipt, whose ID is its repeat key. An Undo of a cost takes then the row of the shop day,
//! as above, the row of the cost that the receipt saved `FOR NO KEY UPDATE`, and then the level-5 workspace row `FOR
//! SHARE`, and reads only after that. It takes no lock on the receipt. A late repeat of the save takes the token of its
//! own key and only reads, so it does not wait for the Undo. An Undo of a day marks the costs that were saved with that
//! day, and a change or an Undo of the first numbers marks the old bills, while they hold the row of the shop. Such a
//! cost has no receipt of its own, so no Undo of a cost waits for it. A fix of a day, and its Undo, also write the costs
//! with a receipt of their own that the drawer paid on that day, while they hold the row of the day. No other writer takes the row of a cost that is
//! saved. A look at the door writes nothing and takes no lock on the workspace row, no token and no exclusive lock. A
//! look of a day (`day.show`) takes only the member row. An answer (`question.answer`) takes the row of its question `FOR
//! UPDATE` after its action-key token, and after that no lock that another writer waits for. A save with words that nobody
//! taught the app takes the rows of their questions in the same way after everything else, in the order of their keys,
//! and an Undo of an answer takes the one of its question right after the level-5 workspace row `FOR SHARE`. The nightly
//! check of the receipts takes only rows of questions about receipts. A look of a cost takes the level-0 guard and the member row `FOR SHARE`, and a look of a shop takes these two and then
//! the row of its income account `FOR SHARE`.
//!
//! Statement reads have two advisory tokens for each file. An upload takes `statement-upload:{workspace}:{file hash}`
//! right after the level-0 guard, before it looks for a read to reuse and inserts a new one. Three
//! writers take `statement-bridge:{workspace}:{file hash}` right after the level-1 extraction row and before the level-2
//! financial-account token: the staging of a read, its import from the upload card, and the staged reconciliation commit.
//! So each of them sees what the others did with another read of the file. No transaction takes both tokens.
//!
//! The removal of a statement and the cancellation of a reconciliation delete the pictures of its reads too. They lock
//! those reads at level 1, in the order of their IDs, before the reconciliation. A cancellation and a finalization both
//! check the status after they hold the reconciliation, so the first one decides and the other is refused. A replacement
//! of the document finds its reads after it holds the reconciliation, so it does not wait for one that somebody holds,
//! but refuses.
//!
//! Migration onboarding transitions the workspace authority state while holding that level-0 row
//! lock and revalidates the empty-ledger precondition inside the serialization point. Later
//! write-policy and cutover-freeze authority transitions use the same row as their serialization
//! point. Ordinary journal creation, journal mutation, and journal-writing import commits acquire
//! a shared lock on the same row before their canonical write order, so operational writers do not
//! serialize against each other but do serialize against onboarding, parallel-run write-policy, and
//! cutover-freeze authority transitions. Batch ledger mutation entry points preflight that level-0
//! guard before any period-close workspace-row check. Journal mutation methods then acquire the
//! level-5 workspace row before the level-10 journal row; the shared journal fetch-for-update
//! helper owns that ordering, including migration-owned capability-token calls that skip level 0.
//! Migration-owned journal writes use a capability token and do not take the operational-write
//! guard. Once held, writers must not acquire the level-0 row again out of order; reacquisition
//! inside the same journal service, batch ledger mutation, or journal-writing import commit call
//! chain is reentrant because an outer public operational entry point already holds it.
//!
//! These tokens are advisory so validation paths do not take row locks on `financial_accounts`
//! in an order inverse to another bridge. Cooperative financial-account updates, changes of the
//! functional currency, reconciliation creation, envelope scope correction, legacy extraction commit,
//! bank-import commit, and staged reconciliation commit all acquire it before touching dependent rows. Proposal application and
//! feedback writers that interpret or mutate staging assignments acquire item-scoped assignment
//! advisory tokens before ingestion item rows, so negative feedback cannot invert application
//! ordering. Proposal close/recompute paths use the same tokens before any review-state item
//! mutation; application paths already hold them reentrantly, while cancellation/rejection paths
//! acquire them before touching ingestion items. Feedback workspace serialization deliberately
//! uses the same FOR NO KEY UPDATE workspace mutex as generation and business-rule mutation writers:
//! it still serializes feedback writers, but does not conflict with the transient FOR KEY SHARE
//! workspace references acquired by proposal/event foreign-key writes after the assignment advisory
//! token. Extraction-scoped commit writers lock the extraction before that token because legacy
//! extraction commit already uses extraction-first order and statement-line foreign-key checks
//! otherwise acquire the extraction key-share lock too late. Database integrity triggers
//! additionally lock the reconciliation while validating terminal linkage so noncooperative
//! direct SQL serializes fail-closed; those writers do not participate in advisory-token ordering
//! and can be deadlock-aborted, but they cannot make the service paths themselves invert this order.

use laravel::db;
use laravel::str::Uuid;
use sha2::{Digest, Sha256};

/// Serializes cooperative rule/proposal/feedback workspace writers, chart-of-accounts updates, and journal
/// imports without blocking the foreign-key `FOR KEY SHARE` references emitted by child-row writes.
pub(crate) async fn lock_workspace_no_key_update(workspace_id: Uuid) -> laravel::Result<()> {
    db::query!("SELECT id FROM workspaces WHERE id = {workspace_id} FOR NO KEY UPDATE")
        .statement()
        .await?;
    Ok(())
}

fn scope_lock_key(workspace_id: Uuid, financial_account_id: Uuid) -> i64 {
    let mut bytes = b"books.financial-account-scope.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    bytes.extend_from_slice(financial_account_id.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

pub(crate) async fn lock_financial_account_scope(
    workspace_id: Uuid,
    financial_account_id: Uuid,
) -> laravel::Result<()> {
    let key = scope_lock_key(workspace_id, financial_account_id);
    db::query!("SELECT pg_advisory_xact_lock({key})").statement().await?;
    Ok(())
}

pub(crate) async fn lock_financial_account_scopes(
    workspace_id: Uuid,
    financial_account_ids: impl IntoIterator<Item = Uuid>,
) -> laravel::Result<()> {
    let ids = financial_account_ids
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let mut keyed = ids
        .into_iter()
        .map(|id| (scope_lock_key(workspace_id, id), id))
        .collect::<Vec<_>>();
    keyed.sort();
    for (_, id) in keyed {
        lock_financial_account_scope(workspace_id, id).await?;
    }
    Ok(())
}

fn bank_import_lock_key(workspace_id: Uuid) -> i64 {
    let mut bytes = b"books.bank-import.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

/// Makes a bank import wait for another one of the workspace, for any bank account: a reference is compared with the
/// entries of all accounts.
pub(crate) async fn lock_bank_imports(workspace_id: Uuid) -> laravel::Result<()> {
    let key = bank_import_lock_key(workspace_id);
    db::query!("SELECT pg_advisory_xact_lock({key})").statement().await?;
    Ok(())
}

fn action_lock_key(workspace_id: Uuid, key: &str) -> i64 {
    let mut bytes = b"books.action-key.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    bytes.extend_from_slice(key.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

/// Makes a request wait for another one of the workspace with the same idempotency key.
pub(crate) async fn lock_action_key(workspace_id: Uuid, key: &str) -> laravel::Result<()> {
    let key = action_lock_key(workspace_id, key);
    db::query!("SELECT pg_advisory_xact_lock({key})").statement().await?;
    Ok(())
}

/// Takes the tokens of several idempotency keys in one order, so that requests with the same keys wait for each other.
pub(crate) async fn lock_action_keys(workspace_id: Uuid, keys: &[&str]) -> laravel::Result<()> {
    let tokens: std::collections::BTreeSet<i64> = keys.iter().map(|key| action_lock_key(workspace_id, key)).collect();
    for token in tokens {
        db::query!("SELECT pg_advisory_xact_lock({token})").statement().await?;
    }
    Ok(())
}

fn shops_lock_key(workspace_id: Uuid) -> i64 {
    let mut bytes = b"books.shops.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

/// Makes the saves of the shops of a workspace run one after another, because they share accounts and places.
pub(crate) async fn lock_shops(workspace_id: Uuid) -> laravel::Result<()> {
    let key = shops_lock_key(workspace_id);
    db::query!("SELECT pg_advisory_xact_lock({key})").statement().await?;
    Ok(())
}

fn party_reference_creation_lock_key(workspace_id: Uuid) -> i64 {
    let mut bytes = b"books.party-reference-creation.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

pub(crate) async fn lock_party_reference_creation(workspace_id: Uuid) -> laravel::Result<()> {
    let key = party_reference_creation_lock_key(workspace_id);
    db::query!("SELECT pg_advisory_xact_lock({key})").statement().await?;
    Ok(())
}
