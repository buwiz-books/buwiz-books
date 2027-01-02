use laravel::db::{self, Transaction};

/// What the app asks the people of a business, and what they taught it. The app never deletes either.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // The receipt of an answer is written after the answer, in the same transaction.
    db::query!(
        tx,
        "CREATE TABLE questions (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             kind TEXT NOT NULL,
             action TEXT NOT NULL,
             blanks JSONB NOT NULL DEFAULT '{{}}',
             missing TEXT[] NOT NULL DEFAULT '{{}}',
             words TEXT NOT NULL,
             why TEXT,
             choices JSONB NOT NULL DEFAULT '[]',
             proofs JSONB NOT NULL DEFAULT '[]',
             same_key TEXT NOT NULL,
             seen_hash TEXT,
             for_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
             for_right TEXT,
             state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'later', 'done', 'gone')),
             later_until TIMESTAMPTZ,
             answer JSONB,
             answered_by BIGINT REFERENCES users(id),
             receipt_id UUID,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             UNIQUE (workspace_id, same_key),
             FOREIGN KEY (workspace_id, receipt_id)
                 REFERENCES action_receipts (workspace_id, id) ON DELETE RESTRICT
                 DEFERRABLE INITIALLY DEFERRED
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_questions_ws_state_created
         ON questions (workspace_id, state, created_at)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE learned_answers (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             topic TEXT NOT NULL CHECK (topic IN ('person', 'account', 'place')),
             their_words TEXT NOT NULL CHECK (length(their_words) BETWEEN 1 AND 80),
             words_key TEXT NOT NULL CHECK (length(words_key) BETWEEN 1 AND 80),
             shop_id UUID,
             account_id UUID,
             person_id UUID,
             place_id UUID,
             always BOOLEAN NOT NULL,
             starts_on DATE NOT NULL,
             answered_by BIGINT NOT NULL REFERENCES users(id),
             taken_back_at TIMESTAMPTZ,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             CHECK (num_nonnulls(account_id, person_id, place_id) = 1),
             UNIQUE (workspace_id, id),
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, account_id) REFERENCES accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, person_id) REFERENCES parties (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, place_id) REFERENCES financial_accounts (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_learned_answers_one_always
         ON learned_answers (
             workspace_id, topic, words_key, COALESCE(shop_id, '00000000-0000-0000-0000-000000000000'::uuid)
         )
         WHERE taken_back_at IS NULL AND always"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE questions ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE questions FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_questions ON questions
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE learned_answers ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(tx, "ALTER TABLE learned_answers FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;
    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_learned_answers ON learned_answers
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "REVOKE DELETE ON questions, learned_answers FROM app_runtime")
        .statement()
        .await?;

    Ok(())
}
