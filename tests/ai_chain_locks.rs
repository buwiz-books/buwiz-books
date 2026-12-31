use app::http::handlers::ai_settings::AiAdmin;
use app::models::{User, WorkspaceRole};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::json;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

#[path = "support/external_database.rs"]
mod external_database;

struct Fixture {
    owner: User,
    ws_id: Uuid,
    connection_id: Uuid,
    model_id: Uuid,
}

async fn fixture(app: &Application, slug: &str) -> laravel::Result<Fixture> {
    let password = Password::from("AiChainLocks!2026");
    let email = format!("{slug}@example.com");
    let owner = create!(User {
        name: "Owner",
        email: &email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": slug,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    let ws_id = resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();

    let resp = app
        .post(format!("/w/{slug}/ai/connections"))
        .acting_as(&owner)
        .json(json!({ "kind": "openai", "label": "OpenAI", "api_key": "sk-test-0123456789abcdefWXYZ" }))
        .await;
    resp.assert_status(201);
    let connection_id: Uuid = resp.json()["connection_id"].as_str().unwrap().parse().unwrap();

    let resp = app
        .post(format!("/w/{slug}/ai/models"))
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id.to_string(),
            "model_id": "gpt-4.1-mini",
            "capabilities": ["text", "vision"],
            "input_price_per_mtok": "0.40",
            "output_price_per_mtok": "1.60",
        }))
        .await;
    resp.assert_status(201);
    let model_id = resp.json()["model_id"].as_str().unwrap().parse().unwrap();

    Ok(Fixture {
        owner,
        ws_id,
        connection_id,
        model_id,
    })
}

/// A change another AI settings transaction has made but not yet committed.
enum Pending {
    ModelDelete(Uuid),
    VisionUndeclared(Uuid),
    KeyReplaced(Uuid),
    ModelInVisionDefault { connection_id: Uuid, model_id: Uuid },
}

/// Makes `pending` in an AI settings transaction on a second session and commits it once released.
fn hold(
    app: Application,
    admin: AiAdmin,
    pending: Pending,
) -> (
    JoinHandle<laravel::Result<()>>,
    oneshot::Receiver<()>,
    oneshot::Sender<()>,
) {
    let (made_tx, made_rx) = oneshot::channel::<()>();
    let (release_tx, release_rx) = oneshot::channel::<()>();
    let ws_id = admin.ws_id;
    let holder = tokio::spawn(async move {
        app.scope(async move || {
            admin
                .run(async move || {
                    match pending {
                        Pending::ModelDelete(model_id) => {
                            db::query!("DELETE FROM ai_models WHERE workspace_id = {ws_id} AND id = {model_id}")
                                .delete()
                                .await?;
                        }
                        Pending::VisionUndeclared(model_id) => {
                            db::query!(
                                "UPDATE ai_models
                                 SET capabilities = '[\"text\"]'::jsonb,
                                     verified_capabilities = verified_capabilities - 'vision'
                                 WHERE workspace_id = {ws_id} AND id = {model_id}"
                            )
                            .update()
                            .await?;
                        }
                        Pending::KeyReplaced(connection_id) => {
                            db::query!(
                                "UPDATE ai_connections SET api_key_encrypted = 'another' WHERE id = {connection_id}"
                            )
                            .update()
                            .await?;
                        }
                        Pending::ModelInVisionDefault {
                            connection_id,
                            model_id,
                        } => {
                            db::query!(
                                "INSERT INTO ai_models (id, workspace_id, connection_id, model_id, capabilities)
                                 VALUES ({model_id}, {ws_id}, {connection_id}, 'late-model', '[\"vision\"]'::jsonb)"
                            )
                            .insert()
                            .await?;
                            let id = str::uuid();
                            db::query!(
                                "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
                                 VALUES ({id}, {ws_id}, 'vision', jsonb_build_array({model_id}::text))"
                            )
                            .insert()
                            .await?;
                        }
                    }
                    let _ = made_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await
        })
        .await
    });
    (holder, made_rx, release_tx)
}

async fn wait_until_queued_behind_the_holder(app: &Application) -> laravel::Result<()> {
    app.scope(async move || {
        let conn = db::default_connection()?.outside_transaction();
        for _ in 0..500 {
            let waiting: bool = db::query!(
                conn.clone(),
                "SELECT EXISTS(
                    SELECT 1 FROM pg_stat_activity
                    WHERE datname = current_database()
                      AND wait_event_type = 'Lock'
                      AND wait_event = 'advisory'
                )"
            )
            .scalar()
            .await?
            .unwrap_or(false);
            if waiting {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Err(laravel::Error::msg(
            "the request never waited for the other AI settings transaction",
        ))
    })
    .await
}

async fn stored_default_chains(app: &Application, ws_id: Uuid) -> laravel::Result<i64> {
    app.scope(async move || {
        let count: Option<i64> =
            db::query!("SELECT COUNT(*)::bigint FROM ai_capability_defaults WHERE workspace_id = {ws_id}")
                .scalar()
                .await?;
        Ok(count.unwrap_or(0))
    })
    .await
}

fn joined<T>(result: Result<laravel::Result<T>, tokio::task::JoinError>) -> laravel::Result<T> {
    result.map_err(|error| laravel::Error::msg(error.to_string()))?
}

#[laravel::test]
async fn saving_a_chain_waits_for_a_model_delete_and_refuses_the_deleted_model(
    _app: Application,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("ai_chain_locks").await?;
    let result = async {
        let fixture_app = external_app.clone();
        let Fixture {
            owner, ws_id, model_id, ..
        } = external_app
            .scope(async move || fixture(&fixture_app, "chain-save-lock").await)
            .await?;

        let admin = AiAdmin {
            ws_id,
            user_id: owner.id as i64,
            role: WorkspaceRole::Owner,
        };
        let (holder, made, release) = hold(external_app.clone(), admin, Pending::ModelDelete(model_id));
        made.await
            .map_err(|_| laravel::Error::msg("the model delete never started"))?;

        let save_app = external_app.clone();
        let save = tokio::spawn(async move {
            let app = save_app.clone();
            save_app
                .scope(async move || {
                    let resp = app
                        .put("/w/chain-save-lock/ai/defaults/text")
                        .acting_as(&owner)
                        .json(json!({ "model_ids": [model_id.to_string()] }))
                        .await;
                    Ok::<u16, laravel::Error>(resp.status().as_u16())
                })
                .await
        });
        wait_until_queued_behind_the_holder(&external_app).await?;
        let _ = release.send(());
        joined(holder.await)?;

        assert_eq!(joined(save.await)?, 422);
        assert_eq!(stored_default_chains(&external_app, ws_id).await?, 0);
        Ok(())
    }
    .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}

#[laravel::test]
async fn deleting_a_connection_waits_for_a_model_insert_and_prunes_that_model(
    _app: Application,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("ai_chain_locks").await?;
    let result = async {
        let fixture_app = external_app.clone();
        let Fixture {
            owner,
            ws_id,
            connection_id,
            ..
        } = external_app
            .scope(async move || fixture(&fixture_app, "connection-delete-lock").await)
            .await?;

        let admin = AiAdmin {
            ws_id,
            user_id: owner.id as i64,
            role: WorkspaceRole::Owner,
        };
        let late_model = Pending::ModelInVisionDefault {
            connection_id,
            model_id: str::uuid(),
        };
        let (holder, made, release) = hold(external_app.clone(), admin, late_model);
        made.await
            .map_err(|_| laravel::Error::msg("the model insert never started"))?;

        let delete_app = external_app.clone();
        let delete = tokio::spawn(async move {
            let app = delete_app.clone();
            delete_app
                .scope(async move || {
                    let resp = app
                        .delete(format!("/w/connection-delete-lock/ai/connections/{connection_id}"))
                        .acting_as(&owner)
                        .await;
                    Ok::<u16, laravel::Error>(resp.status().as_u16())
                })
                .await
        });
        wait_until_queued_behind_the_holder(&external_app).await?;
        let _ = release.send(());
        joined(holder.await)?;

        assert_eq!(joined(delete.await)?, 200);
        assert_eq!(stored_default_chains(&external_app, ws_id).await?, 0);
        Ok(())
    }
    .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}

#[laravel::test]
async fn a_verification_that_outlives_its_capability_leaves_no_badge(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("ai_chain_locks").await?;
    let result = async {
        let fixture_app = external_app.clone();
        let Fixture {
            owner, ws_id, model_id, ..
        } = external_app
            .scope(async move || fixture(&fixture_app, "verification-outlived").await)
            .await?;

        let admin = AiAdmin {
            ws_id,
            user_id: owner.id as i64,
            role: WorkspaceRole::Owner,
        };
        let (holder, made, release) = hold(external_app.clone(), admin, Pending::VisionUndeclared(model_id));
        made.await
            .map_err(|_| laravel::Error::msg("the capability change never started"))?;

        let verify_app = external_app.clone();
        let verify = tokio::spawn(async move {
            let app = verify_app.clone();
            verify_app
                .scope(async move || {
                    let answer = r#"{"code":"K7P3Q","rows":[{"description":"Office rent","amount":"18,500.00"},{"description":"Internet bill","amount":"2,199.00"},{"description":"Client payment","amount":"45,000.00"}]}"#;
                    let _http = client::fake()
                        .with(
                            "api.openai.com/v1/chat/completions",
                            json!({
                                "choices": [{ "message": { "content": answer }, "finish_reason": "stop" }],
                                "usage": { "prompt_tokens": 12, "completion_tokens": 5 }
                            }),
                        )
                        .prevent_stray_requests();
                    let resp = app
                        .post(format!("/w/verification-outlived/ai/models/{model_id}/verifications"))
                        .acting_as(&owner)
                        .json(json!({ "capability": "vision" }))
                        .await;
                    Ok::<u16, laravel::Error>(resp.status().as_u16())
                })
                .await
        });
        wait_until_queued_behind_the_holder(&external_app).await?;
        let _ = release.send(());
        joined(holder.await)?;

        assert_eq!(joined(verify.await)?, 200);
        let verified: Option<String> = external_app
            .scope(async move || {
                db::query!("SELECT verified_capabilities::text FROM ai_models WHERE id = {model_id}")
                    .scalar()
                    .await
            })
            .await?;
        assert_eq!(verified.as_deref(), Some("[]"));
        Ok(())
    }
    .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}

#[laravel::test]
async fn a_verification_that_outlives_its_api_key_leaves_no_badge(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("ai_chain_locks").await?;
    let result = async {
        let fixture_app = external_app.clone();
        let Fixture {
            owner,
 ws_id,
 connection_id,
 model_id,
        } = external_app
            .scope(async move || fixture(&fixture_app, "verification-old-key").await)
            .await?;

        let admin = AiAdmin {
            ws_id,
            user_id: owner.id as i64,
            role: WorkspaceRole::Owner,
        };
        let (holder, made, release) = hold(external_app.clone(), admin, Pending::KeyReplaced(connection_id));
        made.await
            .map_err(|_| laravel::Error::msg("the key change never started"))?;

        let verify_app = external_app.clone();
        let verify = tokio::spawn(async move {
            let app = verify_app.clone();
            verify_app
                .scope(async move || {
                    let answer = r#"{"code":"K7P3Q","rows":[{"description":"Office rent","amount":"18,500.00"},{"description":"Internet bill","amount":"2,199.00"},{"description":"Client payment","amount":"45,000.00"}]}"#;
                    let _http = client::fake()
                        .with(
                            "api.openai.com/v1/chat/completions",
                            json!({
                                "choices": [{ "message": { "content": answer }, "finish_reason": "stop" }],
                                "usage": { "prompt_tokens": 12, "completion_tokens": 5 }
                            }),
                        )
                        .prevent_stray_requests();
                    let resp = app
                        .post(format!("/w/verification-old-key/ai/models/{model_id}/verifications"))
                        .acting_as(&owner)
                        .json(json!({ "capability": "vision" }))
                        .await;
                    Ok::<u16, laravel::Error>(resp.status().as_u16())
                })
                .await
        });
        wait_until_queued_behind_the_holder(&external_app).await?;
        let _ = release.send(());
        joined(holder.await)?;

        assert_eq!(joined(verify.await)?, 200);
        let verified: Option<String> = external_app
            .scope(async move || {
                db::query!("SELECT verified_capabilities::text FROM ai_models WHERE id = {model_id}")
                    .scalar()
                    .await
            })
            .await?;
        assert_eq!(verified.as_deref(), Some("[]"));
        Ok(())
    }
    .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}
