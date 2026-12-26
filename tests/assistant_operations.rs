use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::json;

#[laravel::test]
async fn tokens_require_membership_and_current_policy(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-roles").await?;
    let (_, outsider) = workspace_with_owner(&app, "tmp-visitor").await?;
    let viewer = add_member(ws, "viewer").await?;
    let bookkeeper = add_member(ws, "bookkeeper").await?;
    let accountant = add_member(ws, "accountant").await?;
    let admin = add_member(ws, "admin").await?;
    for (path, body) in [
        ("/w/tmp-roles/assistant/tokens", json!({"token":{"kind":"account"}})),
        (
            "/w/tmp-roles/assistant/tokens/resolve",
            json!({"token":{"kind":"account","value":"Cash"}}),
        ),
    ] {
        app.post(path).json(body.clone()).await.assert_status(401);
        for denied in [&viewer, &outsider] {
            app.post(path)
                .acting_as(denied)
                .json(body.clone())
                .await
                .assert_status(403);
        }
        for permitted in [&bookkeeper, &accountant, &admin, &owner] {
            app.post(path)
                .acting_as(permitted)
                .json(body.clone())
                .await
                .assert_status(200);
        }
        let restricted = json!({"binding":{"operation":"migration.blockers","field":"account"},"token":body["token"]});
        app.post(path)
            .acting_as(&bookkeeper)
            .json(restricted)
            .await
            .assert_status(403);
        let mut journal = body["token"].clone();
        journal["kind"] = json!("journal");
        app.post(path)
            .acting_as(&owner)
            .json(json!({"binding":{"operation":"journals.update_draft","field":"journal"},"token":journal}))
            .await
            .assert_status(403);
    }
    let uid = bookkeeper.id as i64;
    db::query!("UPDATE workspace_members SET role='viewer' WHERE workspace_id={ws} AND user_id={uid}")
        .update()
        .await?;
    app.post("/w/tmp-roles/assistant/tokens")
        .acting_as(&bookkeeper)
        .json(json!({"token":{"kind":"report"}}))
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test]
async fn tokens_distinguish_exact_ambiguous_missing_and_foreign_values(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-records").await?;
    let (other, _) = workspace_with_owner(&app, "tmp-other").await?;
    let (parent, a, b, foreign) = (str::uuid(), str::uuid(), str::uuid(), str::uuid());
    db::query!(
        "INSERT INTO accounts(id,workspace_id,account_number,name,parent_id,account_type,normal_balance) VALUES
        ({parent},{ws},'X0','Facilities',NULL,'expense','debit'),
        ({a},{ws},'X1','TMP Utilities',{parent},'expense','debit'),
        ({b},{ws},'X2','TMP Utilities',NULL,'expense','debit'),
        ({foreign},{other},'X3','TMP Utilities Secret',NULL,'expense','debit')"
    )
    .insert()
    .await?;
    let path = "/w/tmp-records/assistant/tokens/resolve";
    let binding = json!({"operation":"accounts.category_activity","field":"category"});
    let resp = app
        .post("/w/tmp-records/assistant/tokens")
        .acting_as(&owner)
        .json(json!({"binding":binding,"token":{"kind":"category","query":"tmp util"}}))
        .await;
    resp.assert_status(200);
    let choices = resp.json()["result"]["candidates"].as_array().unwrap().clone();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0]["detail"], "X1 · Facilities");
    for (value, status) in [
        (json!("tmp uTiLiTiEs"), "ambiguous"),
        (json!("tmp util"), "not_mapped"),
        (json!("X1"), "resolved"),
        (json!({"id":a}), "resolved"),
        (json!({"id":foreign}), "denied"),
        (json!({"id":str::uuid()}), "denied"),
    ] {
        let resp = app
            .post(path)
            .acting_as(&owner)
            .json(json!({"binding":binding,"token":{"kind":"category","value":value}}))
            .await;
        resp.assert_status(200);
        let data = resp.json();
        assert_eq!(data["result"]["status"], status);
        assert!(!data.to_string().contains("Secret"));
        if status == "resolved" {
            assert_eq!(data["result"]["data"]["value"], a.to_string())
        }
        if status == "ambiguous" {
            assert_eq!(data["result"]["candidates"], json!(choices))
        }
    }
    for (id, status) in [(a, "resolved"), (foreign, "denied")] {
        let view = json!({"page":"category","id":id,"tab":"transactions","period":{"from":"2026-02-01","to":"2026-02-28"},"include_children":true});
        let res = app
            .post(path)
            .acting_as(&owner)
            .json(json!({"token":{"kind":"view","value":view}}))
            .await;
        res.assert_status(200);
        assert_eq!(res.json()["result"]["status"], status);
    }
    let (party, dept, journal) = (str::uuid(), str::uuid(), str::uuid());
    db::query!("INSERT INTO parties(id,workspace_id,name,party_type,email) VALUES ({party},{ws},'Acme','vendor','omit@example.com')").insert().await?;
    db::query!("INSERT INTO dimensions(id,workspace_id,code,name,dimension_type) VALUES ({dept},{ws},'OPS','Operations','department')").insert().await?;
    db::query!("INSERT INTO journal_headers(id,workspace_id,entry_number,entry_date,transaction_type,description) VALUES ({journal},{ws},'JE-1234','2026-01-01','journal','omit@example.com')").insert().await?;
    for (kind, value) in [
        ("party", "Acme"),
        ("department", "OPS"),
        ("journal", "JE-1234"),
        ("report", "profit-loss"),
        ("account", "Facilities"),
    ] {
        let resp = app
            .post(path)
            .acting_as(&owner)
            .json(json!({"token":{"kind":kind,"value":value}}))
            .await;
        resp.assert_status(200);
        assert_eq!(resp.json()["result"]["status"], "resolved");
        assert!(!resp.json().to_string().contains("omit@example.com"));
    }
    for (country, status) in [("PH", "resolved"), ("US", "not_mapped")] {
        db::query!("UPDATE workspaces SET country_code={country} WHERE id={ws}")
            .update()
            .await?;
        let resp = app
            .post(path)
            .acting_as(&owner)
            .json(json!({"token":{"kind":"report","value":"tax-summary"}}))
            .await;
        assert_eq!(resp.json()["result"]["status"], status, "{country}");
    }
    let res = app
        .post(path)
        .acting_as(&owner)
        .json(json!({"token":{"kind":"location","value":{"id":dept}}}))
        .await;
    assert_eq!(res.json()["result"]["status"], "denied");
    Ok(())
}

#[laravel::test]
async fn tokens_validate_scope_ranges_and_unverified_attachments(app: Application) -> laravel::Result<()> {
    let (_, owner) = workspace_with_owner(&app, "tmp-input").await?;
    let path = "/w/tmp-input/assistant/tokens/resolve";
    let day = json!({"from":"2024-02-29","to":"2024-02-29"});
    let ranges =
        json!({"kind":"period","value":{"mode":"ranges","ranges":[day,{"from":"2024-03-01","to":"2024-03-31"}]}});
    let field = json!({"operation":"codemode.query","field":"period"});
    for bad in [
        json!({"binding":field,"token":ranges}),
        json!({"binding":field,"token":{"kind":"account","value":"X1"}}),
        json!({"token":{"kind":"period","value":{"mode":"ranges","ranges":[day,day]}}}),
        json!({"token":{"kind":"period","value":{"mode":"ranges","ranges":[{"from":"2024-02-01"}]}}}),
        json!({"token":{"kind":"period","value":{"mode":"date","date":"2023-02-29"}}}),
        json!({"token":{"kind":"view","value":{"page":"dashboard","total":100}}}),
        json!({"token":{"kind":"account","value":{"id":str::uuid(),"name":"untrusted"}}}),
        json!({"token":{"kind":"file","value":["not an image"]}}),
        json!({"token":{"kind":"snapshot","value":[{"kind":"entry","label":"Text","data":{}}]}}),
        json!({"token":{"kind":"enum","value":"posted"}}),
        json!({"token":ranges,"approved":true}),
    ] {
        app.post(path)
            .acting_as(&owner)
            .json(bad.clone())
            .await
            .assert_status(422);
    }
    let res = app
        .post(path)
        .acting_as(&owner)
        .json(json!({"binding":{"operation":"accounts.category_activity","field":"period"},"token":ranges}))
        .await;
    res.assert_status(200);
    assert_eq!(res.json()["result"]["data"]["ranges"], ranges["value"]["ranges"]);
    for input in [
        json!({"kind":"file","value":["data:image/png;base64,iVBORw0KGgo="]}),
        json!({"kind":"snapshot","value":[{"kind":"text","label":"Text","data":{"text":"private"}}]}),
    ] {
        let res = app.post(path).acting_as(&owner).json(json!({"token":input})).await;
        res.assert_status(200);
        assert_eq!(res.json()["result"]["status"], "unverified");
        assert!(res.json()["result"].get("data").is_none());
    }
    app.post("/w/tmp-input/assistant/messages")
        .acting_as(&owner)
        .json(json!({"question":"!category"}))
        .await
        .assert_status(422);
    Ok(())
}

async fn workspace_with_owner(app: &Application, slug: &str) -> laravel::Result<(Uuid, User)> {
    let pw = Password::from("TmpOps!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "TMP Owner",
        email: &email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": format!("Workspace {slug}"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
        }))
        .await;
    resp.assert_status(201);
    Ok((resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap(), owner))
}

async fn add_member(workspace_id: Uuid, role: &str) -> laravel::Result<User> {
    let pw = Password::from("TmpOps!2026");
    let email = format!("member-{role}-{}@example.com", str::uuid());
    let user: User = create!(User {
        name: format!("Member {role}"),
        email: &email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await?;
    let member_id = str::uuid();
    let uid = user.id as i64;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {workspace_id}, {uid}, {role})"
    )
    .insert()
    .await?;
    Ok(user)
}

#[laravel::test]
async fn activity_counts_journals_before_limiting_evidence_and_honors_children(
    app: Application,
) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-totals").await?;
    let (parent, child, other) = (str::uuid(), str::uuid(), str::uuid());
    db::query!(
        "INSERT INTO accounts(id,workspace_id,account_number,name,parent_id,account_type,normal_balance) VALUES
        ({parent},{ws},'TMP0','Facilities',NULL,'expense','debit'),
        ({child},{ws},'TMP1','TMP Utilities',{parent},'expense','debit'),
        ({other},{ws},'TMP2','TMP Utilities',NULL,'expense','debit')"
    )
    .insert()
    .await?;
    for n in 1..=12 {
        let id = str::uuid();
        let number = format!("TEST-{n}");
        db::query!(
            "INSERT INTO journal_headers(id,workspace_id,entry_number,entry_date,transaction_type,description)
            VALUES ({id},{ws},{number},'2026-01-01','journal','Split')"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO journal_lines(id,workspace_id,journal_header_id,line_number,account_id,debit,credit) VALUES
            (gen_random_uuid(),{ws},{id},1,{child},1,0),
            (gen_random_uuid(),{ws},{id},2,{child},2,0),
            (gen_random_uuid(),{ws},{id},3,{other},0,3)"
        )
        .insert()
        .await?;
        let actor = owner.id as i64;
        db::query!("UPDATE journal_headers SET status='posted',posted_at=now(),posted_by={actor} WHERE id={id}")
            .update()
            .await?;
    }
    let path = "/w/tmp-totals/assistant/messages";
    let period = json!({"mode":"ranges","ranges":[{"from":"2026-01-01","to":"2026-01-01"},{"from":"2026-02-01","to":"2026-02-28"}]});
    let mut req = json!({"version":2,"thread":str::uuid(),"turn":str::uuid(),"message":{"kind":"operation","operation":"accounts.category_activity","metric_version":1,"fields":{"category":"TMP Utilities","period":period}}});
    let choice = app.post(path).acting_as(&owner).json(req.clone()).await.json();
    assert_eq!(choice["result"]["kind"], "choose");
    assert_eq!(choice["result"]["candidates"].as_array().unwrap().len(), 2);
    req["message"]["fields"] = json!({"category":{"id":parent},"period":period,"include_children":false});
    let empty = app.post(path).acting_as(&owner).json(req.clone()).await.json();
    assert_eq!(empty["result"]["kind"], "empty");
    req["message"]["fields"]["include_children"] = json!(true);
    for operation in ["accounts.category_activity", "ledger.account_activity"] {
        if operation == "ledger.account_activity" {
            req["message"]["operation"] = json!(operation);
            req["message"]["fields"] = json!({"account":{"id":child},"period":period});
        }
        let response = app.post(path).acting_as(&owner).json(req.clone()).await.json();
        let rows = &response["result"]["metrics"];
        assert_eq!(rows[0]["count"], 12);
        assert_eq!(rows[0]["journals"].as_array().unwrap().len(), 10);
        assert_eq!(rows[0]["omitted"], 2);
        assert_eq!(
            rows[0]["net"]
                .as_str()
                .unwrap()
                .parse::<laravel::numeric::Decimal>()
                .unwrap(),
            laravel::numeric::Decimal::from(36)
        );
        assert_eq!(rows[1]["count"], 0);
    }
    req["message"]["metric_version"] = json!(2);
    assert_eq!(
        app.post(path).acting_as(&owner).json(req).await.json()["result"]["kind"],
        "unavailable"
    );
    Ok(())
}

#[laravel::test]
async fn activity_pilot_rechecks_identity_role_and_tenant_on_resume(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-pilot").await?;
    let accountant = add_member(ws, "accountant").await?;
    let second = add_member(ws, "bookkeeper").await?;
    let viewer = add_member(ws, "viewer").await?;
    let (other, outsider) = workspace_with_owner(&app, "tmp-elsewhere").await?;
    let id = str::uuid();
    db::query!("INSERT INTO accounts(id,workspace_id,account_number,name,account_type,normal_balance) VALUES ({id},{other},'TMP9','Private','asset','debit')").insert().await?;
    let catalog = "/w/tmp-pilot/assistant/operations?version=2";
    let path = "/w/tmp-pilot/assistant/messages";
    let mut request = json!({"version":2,"thread":str::uuid(),"turn":str::uuid(),"message":{"kind":"operation","operation":"ledger.account_activity","metric_version":1,"fields":{"account":{"id":id}}}});
    for user in [&viewer, &outsider] {
        app.get(catalog).acting_as(user).await.assert_status(403);
        app.post(path)
            .acting_as(user)
            .json(request.clone())
            .await
            .assert_status(403);
    }
    let allowed = app.get(catalog).acting_as(&owner).await;
    assert_eq!(allowed.json()["operations"].as_array().unwrap().len(), 12);
    let denied = app.post(path).acting_as(&owner).json(request.clone()).await;
    assert_eq!(denied.json()["result"], json!({"kind":"denied"}));
    let local = str::uuid();
    db::query!("INSERT INTO accounts(id,workspace_id,account_number,name,account_type,normal_balance) VALUES ({local},{ws},'TMP9','Local','asset','debit')").insert().await?;
    let read = |account| json!({"operation":"ledger.account_activity","metric_version":1,"fields":{"account":{"id":account},"period":{"mode":"this_month"}}});
    let mut batch = request.clone();
    batch["message"] = json!({"kind":"batch","actions":[read(local),read(id)]});
    for user in [&viewer, &outsider] {
        app.post(path)
            .acting_as(user)
            .json(batch.clone())
            .await
            .assert_status(403);
    }
    let denied = app.post(path).acting_as(&owner).json(batch).await;
    assert_eq!(denied.json()["result"], json!({"kind":"denied"}));
    request["message"]["fields"] = json!({});
    let pending = app.post(path).acting_as(&accountant).json(request.clone()).await;
    let result = pending.json();
    let draft = result["result"]["draft"].as_str().unwrap();
    request["message"] = json!({"kind":"resume","draft":draft,"fields":{"period":{"mode":"this_month"}}});
    for user in [&owner, &second] {
        let response = app.post(path).acting_as(user).json(request.clone()).await;
        assert_eq!(response.json()["result"]["kind"], "unavailable");
    }
    let uid = accountant.id as i64;
    db::query!("UPDATE workspace_members SET role='viewer' WHERE workspace_id={ws} AND user_id={uid}")
        .update()
        .await?;
    app.post(path)
        .acting_as(&accountant)
        .json(request)
        .await
        .assert_status(403);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn assistant_operations_enforces_auth_and_per_operation_policies(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-ops").await?;
    let (_, outsider) = workspace_with_owner(&app, "tmp-ops-outside").await?;
    let viewer = add_member(ws, "viewer").await?;
    let bookkeeper = add_member(ws, "bookkeeper").await?;
    let accountant = add_member(ws, "accountant").await?;
    let admin = add_member(ws, "admin").await?;

    let path = "/w/tmp-ops/assistant/operations";

    app.get(path)
        .header("Accept", "application/json")
        .await
        .assert_status(401);
    app.get(path).acting_as(&outsider).await.assert_status(403);
    app.get(path).acting_as(&viewer).await.assert_status(403);

    let bk_res = app.get(path).acting_as(&bookkeeper).await;
    bk_res.assert_status(200);
    let bk_body = bk_res.json();
    assert_eq!(bk_body["version"], 1);
    let bk_ops = bk_body["operations"].as_array().expect("operations array");
    assert_eq!(bk_ops.len(), 13);
    let bk_ids: Vec<&str> = bk_ops.iter().filter_map(|o| o["id"].as_str()).collect();
    assert!(bk_ids.contains(&"ledger.account_activity"));
    assert!(bk_ids.contains(&"accounts.category_activity"));
    assert!(!bk_ids.contains(&"migration.blockers"));
    for op in bk_ops {
        assert_eq!(op["preview_only"], true);
        assert_eq!(op["verified"], false);
        assert_eq!(op["enabled"], false);
        assert_eq!(op["requires_approval"], false);
        assert_eq!(op["evidence"], json!([]));
        assert_eq!(op["effect"], "read_only");
    }

    for user in [&accountant, &admin, &owner] {
        let res = app.get(path).acting_as(user).await;
        res.assert_status(200);
        let ops = res.json()["operations"].as_array().expect("operations array").clone();
        assert_eq!(ops.len(), 14);
        let ids: Vec<&str> = ops.iter().filter_map(|o| o["id"].as_str()).collect();
        assert!(ids.contains(&"ledger.account_activity"));
        assert!(ids.contains(&"migration.blockers"));
    }

    let uid = accountant.id as i64;
    db::query!("UPDATE workspace_members SET role = 'bookkeeper' WHERE workspace_id = {ws} AND user_id = {uid}")
        .update()
        .await?;
    let downgraded = app.get(path).acting_as(&accountant).await;
    downgraded.assert_status(200);
    assert_eq!(downgraded.json(), bk_body);

    Ok(())
}
