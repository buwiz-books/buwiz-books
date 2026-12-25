use laravel::db::{self, Transaction};

/// An approved revision can close while its rule keeps its status and its live version.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE OR REPLACE FUNCTION enforce_business_rule_lifecycle()
         RETURNS trigger AS $$
         DECLARE
             approval_row business_rule_version_approvals%ROWTYPE;
         BEGIN
             IF TG_OP = 'DELETE' THEN
                 RAISE EXCEPTION 'business rules are never deleted';
             END IF;
             IF TG_OP = 'INSERT' THEN
                 IF NEW.status NOT IN ('learned', 'suggested', 'draft') THEN
                     RAISE EXCEPTION 'business rules must start learned, suggested, or draft';
                 END IF;
                 IF NEW.current_enabled_version_id IS NULL AND NEW.status = 'enabled' THEN
                     RAISE EXCEPTION 'enabled business rule requires an enabled version pointer';
                 END IF;
                 IF NEW.current_enabled_version_id IS NOT NULL AND NEW.status <> 'enabled' THEN
                     RAISE EXCEPTION 'only enabled business rules may retain an enabled version pointer';
                 END IF;
                 IF NEW.status = 'enabled'
                    AND NEW.current_enabled_version_id IS DISTINCT FROM NEW.approved_version_id THEN
                     RAISE EXCEPTION 'enabled business rules must enable their approved version';
                 END IF;
                 IF NEW.status IN ('approved', 'enabled')
                    AND nullif(current_setting('app.current_user_id', true), '') IS NULL THEN
                     RAISE EXCEPTION 'business rule approval and enablement require an explicit user actor';
                 END IF;
                 RETURN NEW;
             END IF;
             IF NEW.workspace_id IS DISTINCT FROM OLD.workspace_id
                OR NEW.rule_origin IS DISTINCT FROM OLD.rule_origin
                OR NEW.creation_actor_type IS DISTINCT FROM OLD.creation_actor_type
                OR NEW.creation_actor_user_id IS DISTINCT FROM OLD.creation_actor_user_id
                OR NEW.agent_provenance IS DISTINCT FROM OLD.agent_provenance
                OR NEW.correlation_id IS DISTINCT FROM OLD.correlation_id
                OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
                 RAISE EXCEPTION 'business rule creation identity is immutable';
             END IF;
             IF NEW.current_enabled_version_id IS NULL AND NEW.status = 'enabled' THEN
                 RAISE EXCEPTION 'enabled business rule requires an enabled version pointer';
             END IF;
             IF NEW.current_enabled_version_id IS NOT NULL AND NEW.status <> 'enabled' THEN
                 RAISE EXCEPTION 'only enabled business rules may retain an enabled version pointer';
             END IF;
             IF NEW.status = 'enabled'
                AND NEW.current_enabled_version_id IS DISTINCT FROM NEW.approved_version_id THEN
                 RAISE EXCEPTION 'enabled business rules must enable their approved version';
             END IF;
             IF NEW.status IS DISTINCT FROM OLD.status AND NOT (
                 (OLD.status = 'learned' AND NEW.status IN ('suggested', 'rejected'))
                 OR (OLD.status = 'suggested' AND NEW.status IN ('draft', 'rejected'))
                 OR (OLD.status = 'draft' AND NEW.status IN ('pending_approval', 'rejected'))
                 OR (OLD.status = 'pending_approval' AND NEW.status IN ('approved', 'rejected'))
                 OR (OLD.status = 'approved' AND NEW.status IN ('enabled', 'disabled'))
                 OR (OLD.status = 'enabled' AND NEW.status IN ('disabled', 'superseded'))
                 OR (OLD.status = 'disabled' AND NEW.status IN ('enabled', 'superseded'))
                 OR (OLD.status = 'rejected' AND NEW.status = 'draft')
             ) THEN
                 RAISE EXCEPTION 'invalid business rule lifecycle transition';
             END IF;
             IF NEW.status IN ('approved', 'enabled')
                AND NEW.status IS DISTINCT FROM OLD.status
                AND nullif(current_setting('app.current_user_id', true), '') IS NULL THEN
                 RAISE EXCEPTION 'business rule approval and enablement require an explicit user actor';
             END IF;
             IF NEW.status IN ('approved', 'enabled', 'disabled', 'superseded')
                AND NEW.approved_version_id IS NULL THEN
                 RAISE EXCEPTION 'business rule approval states require an approved version';
             END IF;
             IF NEW.approved_version_id IS NOT NULL THEN
                 IF NEW.approved_by IS NULL OR NEW.approved_at IS NULL THEN
                     RAISE EXCEPTION 'approved business rules require approval actor metadata';
                 END IF;
                 SELECT * INTO approval_row
                 FROM business_rule_version_approvals
                 WHERE workspace_id = NEW.workspace_id
                   AND rule_id = NEW.id
                   AND rule_version_id = NEW.approved_version_id;
                 IF NOT FOUND THEN
                     RAISE EXCEPTION 'approved business rule versions require an immutable approval record';
                 END IF;
                 IF NEW.approved_by IS DISTINCT FROM approval_row.approved_by
                    OR NEW.approved_at IS DISTINCT FROM approval_row.approved_at THEN
                     RAISE EXCEPTION 'business rule approval metadata must match the immutable approval record';
                 END IF;
             END IF;
             IF NEW.approved_version_id IS DISTINCT FROM OLD.approved_version_id
                AND NOT (
                    (OLD.status = 'pending_approval'
                     AND NEW.status = 'approved'
                     AND OLD.revision_version_id IS NULL
                     AND NEW.revision_version_id IS NULL)
                    OR (OLD.revision_version_id IS NOT NULL
                        AND OLD.revision_version_id = NEW.approved_version_id
                        AND OLD.revision_status IN ('approved', 'disabled')
                        AND NEW.status = 'enabled'
                        AND NEW.current_enabled_version_id = NEW.approved_version_id
                        AND NEW.revision_version_id IS NULL
                        AND NEW.revision_status IS NULL)
                ) THEN
                 RAISE EXCEPTION 'business rule approved pointer moves only through approval or revision activation fencing';
             END IF;
             IF OLD.status = 'rejected' AND NEW.status = 'draft'
                AND nullif(current_setting('app.current_user_id', true), '') IS NULL THEN
                 RAISE EXCEPTION 'rejected business rules return to draft only through an explicit user actor';
             END IF;
             IF (NEW.revision_version_id IS NULL) <> (NEW.revision_status IS NULL) THEN
                 RAISE EXCEPTION 'business rule revision version and status must be present together';
             END IF;
             IF (NEW.revision_version_id IS DISTINCT FROM OLD.revision_version_id
                 OR NEW.revision_status IS DISTINCT FROM OLD.revision_status)
                AND nullif(current_setting('app.current_user_id', true), '') IS NULL THEN
                 RAISE EXCEPTION 'business rule revision lifecycle requires an explicit user actor';
             END IF;
             IF NEW.revision_version_id IS NOT NULL
                AND NEW.revision_version_id IS DISTINCT FROM OLD.revision_version_id
                AND NEW.revision_status <> 'draft' THEN
                 RAISE EXCEPTION 'new business rule revisions must start as draft';
             END IF;
             IF NEW.revision_version_id IS NOT NULL
                AND OLD.revision_version_id IS NOT NULL
                AND NEW.revision_version_id IS DISTINCT FROM OLD.revision_version_id
                AND OLD.revision_status NOT IN ('draft', 'rejected') THEN
                 RAISE EXCEPTION 'business rule revisions in flight cannot be replaced before closure';
             END IF;
             IF NEW.revision_version_id IS NOT NULL
                AND OLD.revision_version_id IS NOT NULL
                AND NEW.revision_version_id = OLD.revision_version_id
                AND NEW.revision_status IS DISTINCT FROM OLD.revision_status
                AND NOT (
                    (OLD.revision_status = 'draft' AND NEW.revision_status IN ('pending_approval', 'rejected'))
                    OR (OLD.revision_status = 'pending_approval' AND NEW.revision_status IN ('approved', 'rejected'))
                    OR (OLD.revision_status = 'approved' AND NEW.revision_status = 'disabled')
                    OR (OLD.revision_status = 'rejected' AND NEW.revision_status = 'draft')
                ) THEN
                 RAISE EXCEPTION 'invalid business rule revision lifecycle transition';
             END IF;
             IF OLD.revision_version_id IS NOT NULL AND NEW.revision_version_id IS NULL THEN
                 IF NOT (
                     (NEW.status = 'enabled'
                      AND NEW.current_enabled_version_id = OLD.revision_version_id
                      AND OLD.revision_status IN ('approved', 'disabled'))
                     OR (OLD.revision_status IN ('draft', 'pending_approval')
                         AND (NEW.status = 'rejected' OR NEW.status = OLD.status))
                     OR (OLD.revision_status = 'approved' AND NEW.status = OLD.status)
                     OR (OLD.revision_status = 'disabled'
                         AND (NEW.status = 'superseded' OR NEW.status = OLD.status))
                 ) THEN
                     RAISE EXCEPTION 'business rule revisions can close only by enablement, rejection, or supersession';
                 END IF;
             END IF;
             IF NEW.revision_status = 'approved' THEN
                 IF NOT EXISTS(
                     SELECT 1 FROM business_rule_version_approvals
                     WHERE workspace_id = NEW.workspace_id
                       AND rule_id = NEW.id
                       AND rule_version_id = NEW.revision_version_id
                 ) THEN
                     RAISE EXCEPTION 'approved business rule revisions require an immutable approval record';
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
