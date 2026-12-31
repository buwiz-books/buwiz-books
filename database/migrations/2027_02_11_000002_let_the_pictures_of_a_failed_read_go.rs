use laravel::db::{self, Transaction};

/// A failed read can keep the results of its pages after their pictures are removed.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_statement_extraction_page_terminal_immutability()
         RETURNS trigger
         SET search_path = public
         AS $$
         DECLARE
             extraction_status TEXT;
         BEGIN
             SELECT status
               INTO extraction_status
               FROM public.statement_extractions
              WHERE workspace_id = NEW.workspace_id AND id = NEW.extraction_id;

             IF NEW.id IS DISTINCT FROM OLD.id
                OR NEW.workspace_id IS DISTINCT FROM OLD.workspace_id
                OR NEW.extraction_id IS DISTINCT FROM OLD.extraction_id
                OR NEW.page_index IS DISTINCT FROM OLD.page_index
                OR (NEW.png IS DISTINCT FROM OLD.png
                    AND NOT (NEW.png IS NULL AND extraction_status = 'failed'))
                OR NEW.width IS DISTINCT FROM OLD.width
                OR NEW.height IS DISTINCT FROM OLD.height
                OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
                 RAISE EXCEPTION 'statement extraction page evidence identity is immutable';
             END IF;

             IF extraction_status IN ('completed', 'rejected', 'failed') AND (
                 NEW.status IS DISTINCT FROM OLD.status
                 OR NEW.result IS DISTINCT FROM OLD.result
                 OR NEW.model IS DISTINCT FROM OLD.model
             ) THEN
                 RAISE EXCEPTION 'terminal statement extraction page provenance is immutable';
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
