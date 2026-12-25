use laravel::db::{self, Transaction};

/// A superseded or removed item is never booked, so it does not hold the currency of its scope. It keeps its own.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_ingestion_item_currency_scope()
         RETURNS trigger
         SET search_path = public
         AS $$
         BEGIN
             IF TG_OP = 'UPDATE'
                AND NEW.ingestion_state IN ('superseded', 'removed')
                AND NEW.currency_code = OLD.currency_code
                AND NEW.envelope_id = OLD.envelope_id THEN
                 RETURN NEW;
             END IF;
             PERFORM public.assert_ingestion_item_currency_scope(NEW.workspace_id, NEW.envelope_id, NEW.currency_code, TG_OP = 'INSERT');
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_financial_account_ingestion_currency_scope()
         RETURNS trigger
         SET search_path = public
         AS $$
         DECLARE
             locked_item RECORD;
         BEGIN
             IF NEW.currency_code IS DISTINCT FROM OLD.currency_code THEN
                 FOR locked_item IN
                     SELECT item.id, item.currency_code
                       FROM public.ingestion_envelopes envelope
                       JOIN public.ingestion_items item
                         ON item.workspace_id = envelope.workspace_id
                        AND item.envelope_id = envelope.id
                      WHERE envelope.workspace_id = NEW.workspace_id
                        AND envelope.financial_account_id = NEW.id
                        AND item.ingestion_state NOT IN ('superseded', 'removed')
                      ORDER BY item.id
                      FOR NO KEY UPDATE OF item
                 LOOP
                     IF locked_item.currency_code IS DISTINCT FROM NEW.currency_code THEN
                         RAISE EXCEPTION 'ingestion_item_currency_scope_mismatch';
                     END IF;
                 END LOOP;
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_workspace_ingestion_currency_scope()
         RETURNS trigger
         SET search_path = public
         AS $$
         DECLARE
             locked_item RECORD;
         BEGIN
             IF NEW.functional_currency IS DISTINCT FROM OLD.functional_currency THEN
                 FOR locked_item IN
                     SELECT item.id, item.currency_code
                       FROM public.ingestion_envelopes envelope
                       JOIN public.ingestion_items item
                         ON item.workspace_id = envelope.workspace_id
                        AND item.envelope_id = envelope.id
                      WHERE envelope.workspace_id = NEW.id
                        AND envelope.financial_account_id IS NULL
                        AND item.ingestion_state NOT IN ('superseded', 'removed')
                      ORDER BY item.id
                      FOR NO KEY UPDATE OF item
                 LOOP
                     IF locked_item.currency_code IS DISTINCT FROM NEW.functional_currency THEN
                         RAISE EXCEPTION 'ingestion_item_currency_scope_mismatch';
                     END IF;
                 END LOOP;
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
