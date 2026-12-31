#![allow(dead_code)]

use app::actions::receipts::misfits;
use laravel::db;
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Value, json};

use super::shop::{Business, shop, with};

/// How many rows a business has: entries, their lines, costs, money lines, receipts and bridge rows.
pub type Counts = [i64; 6];

/// Every line and every entry as text, without the two fields of an entry that name the entry that took it back.
#[derive(Debug, PartialEq)]
pub struct Journal(Vec<(Uuid, String)>);

impl Business {
    /// The Carinderia with its shop. Today is January 20, 2027.
    pub async fn with_shop(
        app: &laravel::foundation::Application,
        slug: &'static str,
    ) -> laravel::Result<(Self, Uuid)> {
        let jen = Self::without_vat(app, slug).await?;
        let shop_id = jen.save_shop("shop-key-1", shop("The Carinderia")).await;
        Ok((jen, shop_id))
    }

    /// Saves a cost, and gives the ID of its receipt.
    pub async fn cost(&self, key: &str, blanks: Value) -> String {
        let answer = self.act("cost.save", key, blanks).await;
        assert_eq!(answer["answer"], "done", "{answer}");
        answer["receipt"]["id"].as_str().expect("a receipt").to_string()
    }

    /// Looks and presses Undo as the owner. The invariants hold after it, whatever the answer is.
    pub async fn undo(&self, receipt: &str, answers: Value) -> laravel::Result<Value> {
        let (counts, journal) = (self.counts().await?, self.journal().await?);
        let body = undo_body(receipt, answers);
        let answer = self.look_then_save(body.clone()).await;
        if answer["answer"] != "done" {
            assert_eq!(self.counts().await?, counts, "{answer}");
        }
        self.assert_undo_kept_the_books(&journal, body).await?;
        Ok(answer)
    }

    /// The lines and entries of `before` are byte for byte the same, every entry of a card and every receipt fits the
    /// bridge, and the same Undo again writes nothing.
    pub async fn assert_undo_kept_the_books(&self, before: &Journal, body: Value) -> laravel::Result<()> {
        self.assert_lines_stay(before).await?;
        assert_eq!(misfits().await?, []);

        let counts = self.counts().await?;
        let again = self
            .knock(&self.owner, with(body, json!({ "save": true })))
            .await
            .json();
        assert_ne!(again["answer"], "done", "{again}");
        assert_eq!(self.counts().await?, counts, "{again}");
        Ok(())
    }

    /// The lines and entries of `before` are byte for byte the same.
    pub async fn assert_lines_stay(&self, before: &Journal) -> laravel::Result<()> {
        let after = self.journal().await?;
        for row in &before.0 {
            assert!(after.0.contains(row), "changed or deleted: {row:?}");
        }
        Ok(())
    }

    pub async fn journal(&self) -> laravel::Result<Journal> {
        let id = self.id;
        let rows = db::query!(
            "SELECT id, to_jsonb(l)::text FROM journal_lines l WHERE workspace_id = {id}
             UNION ALL
             SELECT id, (to_jsonb(h) - 'reversed_by_journal_id' - 'updated_at')::text
             FROM journal_headers h WHERE workspace_id = {id}
             ORDER BY 1"
        )
        .select_as()
        .await?;
        Ok(Journal(rows))
    }

    pub async fn counts(&self) -> laravel::Result<Counts> {
        let id = self.id;
        let counts: Option<(i64, i64, i64, i64, i64, i64)> = db::query!(
            "SELECT (SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM journal_lines WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM costs WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM money_lines WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM action_receipts WHERE workspace_id = {id}),
                    (SELECT COUNT(*) FROM entry_sources WHERE workspace_id = {id})"
        )
        .select_one_as()
        .await?;
        let (entries, lines, costs, money_lines, receipts, bridge) = counts.expect("six counts");
        Ok([entries, lines, costs, money_lines, receipts, bridge])
    }

    pub async fn closed_until(&self, day: &str) -> laravel::Result<()> {
        let id = self.id;
        db::query!("UPDATE workspaces SET books_closed_through = {day}::text::date WHERE id = {id}")
            .update()
            .await?;
        Ok(())
    }

    pub fn today_is(&self, day: &str) -> laravel::Result<()> {
        // Noon in Manila.
        self.app.travel_to(format!("{day}T04:00:00Z").parse::<Timestamp>()?);
        Ok(())
    }
}

/// The body of an Undo. Its key is the ID of the receipt.
pub fn undo_body(receipt: &str, answers: Value) -> Value {
    json!({
        "action": "undo",
        "version": 1,
        "repeat_key": receipt,
        "save": false,
        "blanks": { "receipt": receipt },
        "answers": answers,
    })
}
