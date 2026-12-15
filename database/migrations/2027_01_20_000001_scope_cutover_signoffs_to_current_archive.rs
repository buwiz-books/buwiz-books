use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION validate_migration_cutover_attestation()
         RETURNS trigger AS $$
         DECLARE
             batch_kind TEXT;
             batch_root UUID;
             artifact_batch UUID;
             artifact_root UUID;
             artifact_batch_kind TEXT;
             artifact_batch_status TEXT;
             artifact_terminal BOOLEAN;
             report_root UUID;
             signer_role TEXT;
             artifact_payload_sha256 TEXT;
             report_batch UUID;
             report_type TEXT;
             report_result TEXT;
             report_batch_kind TEXT;
             state_final_archive_batch_id UUID;
         BEGIN
             SELECT migration_batches.batch_kind, migration_batches.root_batch_id
               INTO batch_kind, batch_root
             FROM migration_batches
             WHERE workspace_id = NEW.workspace_id AND id = NEW.batch_id;
             IF NOT FOUND THEN
                 RAISE EXCEPTION 'cutover attestation batch is missing';
             END IF;
             IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook') THEN
                 IF batch_kind <> 'final_archive' THEN
                     RAISE EXCEPTION 'inventory and runbook attestations must bind a final-archive batch';
                 END IF;
             ELSIF batch_kind <> 'cutover' THEN
                 RAISE EXCEPTION 'cutoff, tax, and reconciliation attestations must bind a cutover batch';
             END IF;

             IF NEW.bound_artifact_id IS NOT NULL THEN
                 SELECT batch_id, payload_sha256, COALESCE((metadata ->> 'terminal_archive') = 'true', FALSE)
                   INTO artifact_batch, artifact_payload_sha256, artifact_terminal
                 FROM migration_source_artifacts
                 WHERE workspace_id = NEW.workspace_id AND id = NEW.bound_artifact_id;
                 SELECT migration_batches.batch_kind, migration_batches.status, migration_batches.root_batch_id
                   INTO artifact_batch_kind, artifact_batch_status, artifact_root
                 FROM migration_batches
                 WHERE workspace_id = NEW.workspace_id AND id = artifact_batch;
                 IF artifact_root IS DISTINCT FROM batch_root THEN
                     RAISE EXCEPTION 'cutover attestation artifact evidence must belong to the same migration root chain';
                 END IF;
                 IF NOT COALESCE(artifact_terminal, FALSE) THEN
                     RAISE EXCEPTION 'cutover attestation artifact evidence must belong to a terminal archive artifact';
                 END IF;
                 IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook')
                    AND artifact_batch IS DISTINCT FROM NEW.batch_id THEN
                     RAISE EXCEPTION 'inventory and runbook attestations must bind exact artifacts from their final-archive batch';
                 END IF;
             END IF;

             IF NEW.bound_verification_report_id IS NOT NULL THEN
                 SELECT batch_id, verification_type, overall_result INTO report_batch, report_type, report_result
                 FROM migration_verification_reports
                 WHERE workspace_id = NEW.workspace_id AND id = NEW.bound_verification_report_id;
                 SELECT migration_batches.root_batch_id, migration_batches.batch_kind INTO report_root, report_batch_kind
                 FROM migration_batches
                 WHERE workspace_id = NEW.workspace_id AND id = report_batch;
                 IF report_root IS DISTINCT FROM batch_root THEN
                     RAISE EXCEPTION 'cutover attestation report evidence must belong to the same migration root chain';
                 END IF;
             END IF;

             SELECT role INTO signer_role
             FROM workspace_members
             WHERE workspace_id = NEW.workspace_id AND user_id = NEW.signer_user_id;
             IF signer_role IS DISTINCT FROM NEW.signer_capability THEN
                 RAISE EXCEPTION 'cutover attestation signer capability must match exact workspace membership';
             END IF;
             IF NEW.attestation_type IN ('terminal_inventory_owner', 'cutoff_no_quickbooks_writes')
                AND NEW.signer_capability <> 'owner' THEN
                 RAISE EXCEPTION 'terminal inventory and cutoff attestations require owner capability';
             END IF;

             IF NEW.attestation_type IN ('terminal_inventory_owner', 'archive_restore_runbook') THEN
                 IF NEW.evidence_json ->> 'archive_payload_sha256' IS DISTINCT FROM artifact_payload_sha256 THEN
                     RAISE EXCEPTION 'archive-scoped attestation evidence must bind the exact artifact payload hash';
                 END IF;
             END IF;

             IF NEW.attestation_type IN (
                 'cutoff_no_quickbooks_writes', 'tax_bir_currency_signoff', 'bank_reconciliation_report_only_signoff'
             ) THEN
                 SELECT final_archive_batch_id INTO state_final_archive_batch_id
                 FROM workspace_migration_states
                 WHERE workspace_id = NEW.workspace_id
                 FOR UPDATE;
                 IF NEW.bound_artifact_id IS NULL OR NEW.bound_verification_report_id IS NULL THEN
                     RAISE EXCEPTION 'cutover signoffs must bind the exact current final-archive artifact and passed verification report';
                 END IF;
                 IF artifact_batch IS DISTINCT FROM state_final_archive_batch_id
                    OR artifact_batch_kind IS DISTINCT FROM 'final_archive'
                    OR artifact_batch_status IS DISTINCT FROM 'verified'
                    OR NOT COALESCE(artifact_terminal, FALSE) THEN
                     RAISE EXCEPTION 'cutover signoffs must bind the exact current verified terminal final-archive artifact';
                 END IF;
                 IF NEW.evidence_json ->> 'archive_payload_sha256' IS DISTINCT FROM artifact_payload_sha256 THEN
                     RAISE EXCEPTION 'cutover signoff evidence must bind the exact current artifact payload hash';
                 END IF;
                 IF report_batch IS DISTINCT FROM state_final_archive_batch_id
                    OR report_type IS DISTINCT FROM 'final_cutover_verification'
                    OR report_result IS DISTINCT FROM 'passed'
                    OR report_batch_kind IS DISTINCT FROM 'final_archive'
                    OR NOT migration_verification_report_row_is_acceptable(NEW.workspace_id, NEW.bound_verification_report_id) THEN
                     RAISE EXCEPTION 'cutover signoffs must bind the exact acceptable passed final-archive verification report for the current terminal archive';
                 END IF;
             END IF;
             IF NEW.attestation_type = 'cutoff_no_quickbooks_writes' THEN
                 IF NEW.evidence_json ->> 'cutoff_at' IS NULL AND NEW.evidence_json ->> 'cutoff_date' IS NULL THEN
                     RAISE EXCEPTION 'cutoff acknowledgment evidence must include cutoff_at or cutoff_date';
                 END IF;
             END IF;
             RETURN NEW;
         END;
         $$ LANGUAGE plpgsql"
    )
    .statement()
    .await?;

    Ok(())
}
