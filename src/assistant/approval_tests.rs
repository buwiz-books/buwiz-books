use laravel::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::time::ToSpan;

use super::*;
use crate::assistant::activity::Fields;
use crate::assistant::tmp::{Approval, Effect, EvidenceKind, Risk, books_registry};
use crate::models::User;

fn restricted() -> Operation {
    let mut op = books_registry().get("ledger.account_activity").unwrap().clone();
    op.id = "test.restricted".into();
    op.preview_only = false;
    op.enabled = true;
    op.verified = true;
    op.evidence = vec![EvidenceKind::InvariantTest];
    op.risk = Risk::High;
    op.approval = Approval::Required;
    op
}

impl AsRef<IntentDraft> for IntentDraft {
    fn as_ref(&self) -> &IntentDraft {
        self
    }
}

impl ApprovalGate<'_> {
    async fn request(self, action: &IntentDraft) -> laravel::Result<Review> {
        with_workspace_context(self.workspace, Some(self.actor), self.role, async move |_| {
            self.request_in_context(action).await
        })
        .await
    }
}

fn snapshot() -> IntentDraft {
    IntentDraft {
        operation: "test.restricted".into(),
        metric_version: 1,
        record_version: Some("record-v1".into()),
        fields: Fields::from([("account".into(), json!("fixture-account"))]),
    }
}

async fn actor(workspace: Uuid, role: WorkspaceRole) -> laravel::Result<i64> {
    let id = str::uuid();
    let password = Password::from(str::random(24));
    let email = format!("{id}@example.com");
    let user: User = create!(User {
        name: "Reviewer",
        email: &email,
        password: &password
    })
    .await?;
    let user_id = user.id as i64;
    let role = role.as_str();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
        VALUES ({id}, {workspace}, {user_id}, {role})"
    )
    .insert()
    .await?;
    Ok(user_id)
}

async fn workspace() -> laravel::Result<Uuid> {
    let id = str::uuid();
    let slug = id.to_string();
    db::query!("INSERT INTO workspaces (id, name, slug) VALUES ({id}, 'Approval test', {slug})")
        .insert()
        .await?;
    Ok(id)
}

async fn gate(registry: &Registry) -> laravel::Result<ApprovalGate<'_>> {
    let workspace = workspace().await?;
    let role = WorkspaceRole::Accountant;
    Ok(ApprovalGate {
        registry,
        workspace,
        actor: actor(workspace, role).await?,
        role,
        thread: str::uuid(),
        turn: str::uuid(),
        action_id: str::uuid(),
    })
}

async fn request(gate: ApprovalGate<'_>) -> laravel::Result<String> {
    let review = gate.request(&snapshot()).await?;
    assert_eq!(json!(&review)["kind"], "approval_required");
    let Review::ApprovalRequired { action_id, nonce, .. } = review else {
        panic!("expected review")
    };
    assert_eq!(action_id, gate.action_id);
    Ok(nonce)
}

async fn rejected(gate: ApprovalGate<'_>, nonce: &str, live: Option<IntentDraft>) -> laravel::Result<()> {
    let result: Option<()> = gate
        .approve_and_invoke(
            nonce,
            async move |_, _| Ok(live),
            async |_, _| panic!("denied action ran"),
        )
        .await?;
    assert!(result.is_none());
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn only_registered_permitted_restricted_reads_can_request_consent() -> laravel::Result<()> {
    let base = gate(books_registry()).await?;
    for op in books_registry().all() {
        let action = IntentDraft {
            operation: op.id.clone(),
            ..snapshot()
        };
        assert!(matches!(base.request(&action).await?, Review::Denied));
    }
    assert!(matches!(base.request(&snapshot()).await?, Review::Denied));
    let registry = Registry::new(vec![restricted()]).unwrap();
    let permitted = ApprovalGate {
        registry: &registry,
        ..base
    };
    let mut invalid = snapshot();
    invalid.record_version = None;
    assert!(matches!(permitted.request(&invalid).await?, Review::Denied));
    let mut forged = snapshot();
    forged.fields.insert("user_approved".into(), json!(true));
    assert!(matches!(permitted.request(&forged).await?, Review::Denied));
    let mut ordinary = restricted();
    ordinary.risk = Risk::Low;
    ordinary.approval = Approval::NotRequired;
    let disabled = Operation {
        enabled: false,
        ..restricted()
    };
    let write = Operation {
        effect: Effect::DraftWrite,
        ..restricted()
    };
    assert!(Registry::new(vec![write]).is_err());
    for op in [ordinary, disabled] {
        let registry = Registry::new(vec![op]).unwrap();
        let gate = ApprovalGate {
            registry: &registry,
            ..base
        };
        assert!(matches!(gate.request(&snapshot()).await?, Review::Denied));
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn one_matching_invocation_and_safe_audit_only() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let nonce = request(gate).await?;
    let action_id = gate.action_id;
    let stored: String =
        db::query!("SELECT row_to_json(a)::text FROM assistant_approvals a WHERE action_id={action_id}")
            .scalar()
            .await?
            .unwrap();
    assert!(!stored.contains(&nonce) && !stored.contains("fixture-account"));
    let review_id = serde_json::from_str::<serde_json::Value>(&stored)?["review_id"].clone();
    assert!(review_id.is_string());
    let result = gate
        .approve_and_invoke(
            &nonce,
            async |ctx, id| {
                assert_eq!(ctx.user_id, Some(gate.actor));
                assert_eq!(id, action_id);
                Ok(Some(snapshot()))
            },
            async |ctx, action| {
                assert_eq!(ctx.workspace_id, gate.workspace);
                Ok(action.fields)
            },
        )
        .await?;
    assert_eq!(result, Some(snapshot().fields));
    rejected(gate, &nonce, Some(snapshot())).await?;
    let logs = db::query!(
        "SELECT metadata::text AS meta FROM activity_logs
        WHERE action='assistant.approval' AND entity_id={action_id}"
    )
    .select()
    .await?;
    assert_eq!(logs.len(), 3);
    let mut events = Vec::new();
    for row in logs {
        let meta: String = row.try_get("meta")?;
        assert!(!meta.contains(&nonce) && !meta.contains("fixture-account"));
        let log: serde_json::Value = serde_json::from_str(&meta)?;
        if log["outcome"] != "rejected" {
            assert_eq!(log["review_id"], review_id);
            assert_eq!(log["operation"], "test.restricted");
        }
        events.push(log["outcome"].as_str().unwrap().to_owned());
    }
    events.sort();
    assert_eq!(events, ["invoked", "rejected", "requested"]);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn wrong_actor_workspace_action_or_nonce_cannot_read_or_consume() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let nonce = request(gate).await?;
    let other_workspace = workspace().await?;
    let other_actor = actor(gate.workspace, gate.role).await?;
    let user = gate.actor;
    let id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
        VALUES ({id}, {other_workspace}, {user}, 'accountant')"
    )
    .insert()
    .await?;
    for other in [
        ApprovalGate {
            actor: other_actor,
            ..gate
        },
        ApprovalGate {
            workspace: other_workspace,
            ..gate
        },
    ] {
        with_workspace_context(other.workspace, Some(other.actor), other.role, async |_| {
            assert_eq!(
                db::query!("SELECT COUNT(*) FROM assistant_approvals")
                    .scalar::<i64>()
                    .await?,
                Some(0)
            );
            Ok(())
        })
        .await?;
        rejected(other, &nonce, Some(snapshot())).await?;
    }
    rejected(
        ApprovalGate {
            action_id: str::uuid(),
            ..gate
        },
        &nonce,
        Some(snapshot()),
    )
    .await?;
    rejected(gate, "wrong", Some(snapshot())).await?;
    rejected(
        ApprovalGate {
            turn: str::uuid(),
            ..gate
        },
        &nonce,
        Some(snapshot()),
    )
    .await?;
    rejected(
        ApprovalGate {
            thread: str::uuid(),
            ..gate
        },
        &nonce,
        Some(snapshot()),
    )
    .await?;
    assert!(gate.revoke(&nonce).await?);
    assert!(!gate.revoke(&nonce).await?);
    rejected(gate, &nonce, Some(snapshot())).await
}

#[laravel::test(app = crate::testing::create)]
async fn edits_replacements_and_policy_changes_invalidate_reviews() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let old = request(gate).await?;
    let new = request(gate).await?;
    rejected(gate, &old, Some(snapshot())).await?;
    assert!(gate.revoke(&new).await?);
    for changed in [
        None,
        Some(IntentDraft {
            fields: Fields::new(),
            ..snapshot()
        }),
        Some(IntentDraft {
            record_version: Some("record-v3".into()),
            ..snapshot()
        }),
        Some(IntentDraft {
            operation: "other.action".into(),
            ..snapshot()
        }),
    ] {
        let nonce = request(gate).await?;
        rejected(gate, &nonce, changed).await?;
        rejected(gate, &nonce, Some(snapshot())).await?;
    }
    for op in [
        Operation {
            metric_version: 2,
            ..restricted()
        },
        Operation {
            enabled: false,
            ..restricted()
        },
        Operation {
            id: restricted().id,
            ..books_registry().get("journals.update_draft").unwrap().clone()
        },
    ] {
        let nonce = request(gate).await?;
        let updated = Registry::new(vec![op]).unwrap();
        rejected(
            ApprovalGate {
                registry: &updated,
                ..gate
            },
            &nonce,
            Some(snapshot()),
        )
        .await?;
        rejected(gate, &nonce, Some(snapshot())).await?;
    }
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn downgrade_and_removed_membership_block_invocation() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let user = gate.actor;
    let nonce = request(gate).await?;
    db::query!("UPDATE workspace_members SET role='viewer' WHERE user_id={user}")
        .update()
        .await?;
    rejected(gate, &nonce, Some(snapshot())).await?;
    let viewer = ApprovalGate {
        role: WorkspaceRole::Viewer,
        ..gate
    };
    assert!(matches!(viewer.request(&snapshot()).await?, Review::Denied));
    db::query!("UPDATE workspace_members SET role='accountant' WHERE user_id={user}")
        .update()
        .await?;
    rejected(gate, &nonce, Some(snapshot())).await?;
    let nonce = request(gate).await?;
    db::query!("DELETE FROM workspace_members WHERE user_id={user}")
        .delete()
        .await?;
    rejected(gate, &nonce, Some(snapshot())).await
}

#[laravel::test(app = crate::testing::create)]
async fn expiry_checked_even_after_waiting_for_resolution(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let nonce = request(gate).await?;
    app.travel(5.minutes());
    rejected(gate, &nonce, Some(snapshot())).await?;
    let nonce = request(gate).await?;
    let result: Option<()> = gate
        .approve_and_invoke(
            &nonce,
            async |_, _| {
                app.travel(6.minutes());
                Ok(Some(snapshot()))
            },
            async |_, _| panic!("expired while resolving"),
        )
        .await?;
    assert!(result.is_none());
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn competing_decisions_have_one_winner() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let nonce = request(gate).await?;
    let approve = || gate.approve_and_invoke(&nonce, async |_, _| Ok(Some(snapshot())), async |_, _| Ok(()));
    let (first, second) = tokio::join!(approve(), approve());
    assert_ne!(first?.is_some(), second?.is_some());
    let nonce = request(gate).await?;
    let approve = gate.approve_and_invoke(&nonce, async |_, _| Ok(Some(snapshot())), async |_, _| Ok(()));
    let (approved, revoked) = tokio::join!(approve, gate.revoke(&nonce));
    assert_ne!(approved?.is_some(), revoked?);
    Ok(())
}

#[laravel::test(app = crate::testing::create)]
async fn handler_failure_does_not_restore_consent() -> laravel::Result<()> {
    let registry = Registry::new(vec![restricted()]).unwrap();
    let gate = gate(&registry).await?;
    let nonce = request(gate).await?;
    let result = gate
        .approve_and_invoke::<(), _>(
            &nonce,
            async |_, _| Ok(Some(snapshot())),
            async |_, _| Err(laravel::Error::msg("fixture failure")),
        )
        .await;
    assert_eq!(result.unwrap_err().to_string(), "fixture failure");
    rejected(gate, &nonce, Some(snapshot())).await
}
