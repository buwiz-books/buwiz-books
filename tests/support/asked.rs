#![allow(dead_code)]

use app::models::User;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

use super::shop::{Business, id_of};

/// A question and its state, by its key.
pub type Asked = (String, String);

impl Business {
    /// Presses as the owner, as `press` does. An answer that is not done writes no question and no learned answer either.
    pub async fn press_and_ask(
        &self,
        action: &str,
        key: &str,
        blanks: Value,
        answers: Value,
    ) -> laravel::Result<Value> {
        let before = self.asked_rows().await?;
        let answer = self.press(action, key, blanks, answers).await?;
        if answer["answer"] != "done" {
            assert_eq!(self.asked_rows().await?, before, "{answer}");
        }
        self.assert_the_questions_fit().await?;
        Ok(answer)
    }

    /// Presses, and gives the receipt.
    pub async fn saved(&self, action: &str, key: &str, blanks: Value) -> laravel::Result<String> {
        let answer = self.press_and_ask(action, key, blanks, json!({})).await?;
        assert_eq!(answer["answer"], "done", "{answer}");
        Ok(answer["receipt"]["id"].as_str().expect("a receipt").to_string())
    }

    pub async fn questions(&self) -> laravel::Result<Vec<Asked>> {
        let id = self.id;
        db::query!("SELECT same_key, state FROM questions WHERE workspace_id = {id} ORDER BY same_key")
            .select_as()
            .await
    }

    /// The blanks of an answer to the question with this key.
    pub async fn answer_to(&self, same_key: &str, account_number: &str, holds: &str) -> laravel::Result<Value> {
        let id = self.id;
        let question: Option<Uuid> =
            db::query!("SELECT id FROM questions WHERE workspace_id = {id} AND same_key = {same_key}")
                .scalar()
                .await?;
        Ok(json!({
            "question": question.expect("a question"),
            "account": self.account(account_number).await?,
            "holds": holds,
        }))
    }

    pub async fn account(&self, number: &str) -> laravel::Result<Uuid> {
        let id = self.id;
        let account = db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
            .scalar()
            .await?;
        Ok(account.expect("an account"))
    }

    /// The account of the one cost with exactly these words and this amount.
    pub async fn account_of(&self, what: &str, amount: &str) -> laravel::Result<String> {
        let id = self.id;
        let number: Option<String> = db::query!(
            "SELECT string_agg(a.account_number, ' ') FROM costs c JOIN accounts a ON a.id = c.account_id
             WHERE c.workspace_id = {id} AND c.what = {what} AND c.total = {amount}::text::numeric
               AND c.state = 'counted'"
        )
        .scalar()
        .await?;
        Ok(number.expect("a cost"))
    }

    /// Every question and every learned answer as text.
    pub async fn asked_rows(&self) -> laravel::Result<Vec<String>> {
        let id = self.id;
        db::query!(
            "SELECT to_jsonb(q)::text FROM questions q WHERE workspace_id = {id}
             UNION ALL
             SELECT to_jsonb(l)::text FROM learned_answers l WHERE workspace_id = {id}
             ORDER BY 1"
        )
        .select_as()
        .await
    }

    /// What always holds after an answer of the door:
    /// - a question has an answer, a person and a receipt when it is done, and none of them in every other state;
    /// - each learned answer has one receipt of `question.answer`, and is taken back when that receipt is;
    /// - no question waits about words that an answer with an open account holds always.
    pub async fn assert_the_questions_fit(&self) -> laravel::Result<()> {
        let id = self.id;
        let wrong: Vec<String> = db::query!(
            "SELECT 'answer of ' || same_key FROM questions
             WHERE workspace_id = {id}
               AND num_nonnulls(answer, answered_by, receipt_id) <> CASE state WHEN 'done' THEN 3 ELSE 0 END
             UNION ALL
             SELECT 'receipts of ' || their_words FROM learned_answers l
             WHERE workspace_id = {id}
               AND (SELECT COUNT(*) FROM action_receipts r
                    WHERE r.workspace_id = l.workspace_id AND r.action = 'question.answer'
                      AND r.records->0->>'id' = l.id::text) <> 1
             UNION ALL
             SELECT 'forgotten ' || their_words FROM learned_answers l
             JOIN action_receipts r ON r.workspace_id = l.workspace_id AND r.action = 'question.answer'
                  AND r.records->0->>'id' = l.id::text
             JOIN action_receipts undo ON undo.workspace_id = r.workspace_id AND undo.undoes_receipt_id = r.id
             WHERE l.workspace_id = {id} AND l.taken_back_at IS NULL
             UNION ALL
             SELECT 'asked and known ' || q.same_key FROM questions q
             JOIN learned_answers l ON l.workspace_id = q.workspace_id AND q.same_key = 'cost.word:' || l.words_key
             JOIN accounts a ON a.id = l.account_id
             WHERE q.workspace_id = {id} AND q.state = 'open' AND l.always AND l.taken_back_at IS NULL
               AND a.is_active"
        )
        .select_as()
        .await?;
        assert!(wrong.is_empty(), "{wrong:?}");
        Ok(())
    }

    /// Lets this person into the business, with this role there.
    pub async fn let_in(&self, user: &User, role: &str) -> laravel::Result<()> {
        let (id, user_id) = (self.id, user.id as i64);
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES (gen_random_uuid(), {id}, {user_id}, {role})"
        )
        .insert()
        .await?;
        Ok(())
    }

    /// The page of all businesses of this person. Opening it writes nothing.
    pub async fn all_businesses(&self, user: &User) -> laravel::Result<Value> {
        let before = (self.everything().await?, self.asked_rows().await?);
        let opened = self.app.get("/today").acting_as(user).header("X-Inertia", "true").await;
        opened.assert_status(200);
        assert_eq!((self.everything().await?, self.asked_rows().await?), before);
        let props = opened.json()["props"].clone();
        let asked = self
            .app
            .get("/today")
            .acting_as(user)
            .header("Accept", "application/json")
            .header("X-Books-Person", user.id.to_string())
            .await
            .json();
        for name in ["businesses", "together", "happened", "question", "questions", "taught"] {
            assert_eq!(asked[name], props[name], "{name}");
        }
        // Each other page counts the same as this one shows, unless a business could not be read here.
        let businesses = props["businesses"].as_array().expect("businesses");
        if businesses.iter().all(|business| business["state"] != "not_loaded") {
            let shown = json!({
                "waiting": props["questions"],
                "standing": props["taught"].as_array().expect("answers").len(),
            });
            assert_eq!(props["at_hand"], shown);
            assert_eq!(self.at_hand(user).await, shown);
        }
        Ok(props)
    }

    /// What an open page is told about the questions and the answers of this person.
    pub async fn at_hand(&self, user: &User) -> Value {
        let told = self
            .app
            .get("/today/at-hand")
            .acting_as(user)
            .header("Accept", "application/json")
            .header("X-Books-Person", user.id.to_string())
            .await;
        told.assert_status(200);
        told.json()
    }

    /// What this page says about them when it opens.
    pub async fn at_hand_on(&self, path: &str, user: &User) -> Value {
        let opened = self.app.get(path).acting_as(user).header("X-Inertia", "true").await;
        opened.assert_status(200);
        opened.json()["props"]["at_hand"].clone()
    }
}

pub fn question_id(page: &Value) -> Uuid {
    id_of(&page["question"]["id"])
}
