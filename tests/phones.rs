//! The phones of a person: adding, listing and removing them, and what a knock looks like on its way.

use app::knock::send::send_messages;
use aws_lc_rs::agreement::{self, ECDH_P256};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use phone::{
    ANDROID, IPHONE, PHONE_PUBLIC, PHONE_SECRET, PUSH_IS_ON, SERVER_PRIVATE, SERVER_PUBLIC, add_phone,
    assert_everybody_is_asked, bytes, mixed_keys, open, phone, shown,
};
use serde_json::Value;
use shop::{person, with};

#[path = "support/phone.rs"]
mod phone;
#[path = "support/shop.rs"]
mod shop;

const NOW: &str = "2027-01-18T12:30:00Z";

fn with_push() -> Application {
    app::testing::configure().with_envs(PUSH_IS_ON).create()
}

fn without_push() -> Application {
    app::testing::configure()
        .with_envs(PUSH_IS_ON.map(|(name, _)| (name, "")))
        .create()
}

fn with_mixed_keys() -> Application {
    app::testing::configure().with_envs(mixed_keys()).create()
}

async fn account(app: &Application, person: &app::models::User) -> Value {
    let page = app
        .get("/account")
        .acting_as(person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    page.assert_status(200);
    page.json()["props"].clone()
}

async fn rows() -> laravel::Result<Vec<(i64, String, bool)>> {
    db::query!("SELECT user_id, phone_name, gone_at IS NULL FROM phones ORDER BY address")
        .select_as()
        .await
}

#[test]
fn the_example_of_rfc_8291_comes_out_the_same() {
    let server = agreement::PrivateKey::from_private_key(&ECDH_P256, &bytes(SERVER_PRIVATE)).expect("the key");
    let salt = bytes("DGv6ra1nlYgDCS1FRnbzlw").try_into().expect("16 bytes");
    let text = "When I grow up, I want to be a watermelon";
    let locked = app::push::lock(
        text.as_bytes(),
        &bytes(PHONE_PUBLIC),
        &bytes(PHONE_SECRET),
        &server,
        salt,
    )
    .expect("locked");
    let expected = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
    assert_eq!(locked, bytes(expected));
    assert_eq!(open(&locked), text);
}

#[laravel::test(app = with_push)]
async fn try_it_now_sends_one_signed_and_locked_knock(app: Application) -> laravel::Result<()> {
    app.travel_to(NOW.parse::<laravel::time::Timestamp>()?);
    let jen = person("jen@example.com").await?;
    let id = add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201).json()["id"].clone();
    let http = client::fake()
        .with("fcm.googleapis.com/*", 201)
        .prevent_stray_requests();
    let path = format!("/account/phones/{}/try", id.as_str().expect("an ID"));
    let tried = app
        .post(&path)
        .acting_as(&jen)
        .header("X-Books-Person", jen.id.to_string())
        .json(json!({}))
        .await;
    tried.assert_status(200);
    assert_eq!(tried.json(), json!({ "rang": true }));

    let [request] = http.sent().try_into().expect("one request");
    assert_eq!(request.url(), ANDROID);
    let knock = shown(&request);
    assert!(
        knock["tag"].as_str().is_some_and(|tag| tag.starts_with("try:")),
        "{knock}"
    );
    assert_eq!(
        with(knock, json!({ "tag": "" })),
        json!({ "title": "Books", "body": "This phone knocks at closing time.", "url": "/account#phones", "tag": "" })
    );
    assert_eq!(request.header("content-encoding"), Some("aes128gcm"));
    assert_eq!(request.header("ttl"), Some("60"));
    assert_eq!(request.header("urgency"), Some("high"));
    assert_eq!(request.header("topic").map(str::len), Some(32));

    let authorization = request.header("authorization").expect("a signature");
    let (token, key) = authorization
        .strip_prefix("vapid t=")
        .and_then(|rest| rest.split_once(", k="))
        .expect("a token and a key");
    assert_eq!(key, SERVER_PUBLIC);
    let (signed, signature) = token.rsplit_once('.').expect("a signature");
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, bytes(SERVER_PUBLIC))
        .verify(signed.as_bytes(), &bytes(signature))
        .expect("signed with the key of this server");
    let claims: Value = serde_json::from_slice(&bytes(signed.split_once('.').expect("claims").1))?;
    // 12 hours after 12:30 UTC.
    let until = "2027-01-19T00:30:00Z".parse::<laravel::time::Timestamp>()?.as_second();
    assert_eq!(
        claims,
        json!({ "aud": "https://fcm.googleapis.com", "exp": until, "sub": "mailto:help@example.com" })
    );
    assert_everybody_is_asked().await
}

/// The table "What a phone answers" for a press on "Try it now".
#[laravel::test(app = with_push)]
async fn try_it_now_says_what_the_phone_answers(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    for (status, rang, stays) in [
        (201, true, true),
        (404, false, false),
        (410, false, false),
        (401, false, false),
        (403, false, false),
        (400, false, true),
        (503, false, true),
    ] {
        let added = add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201).json();
        let _http = client::fake()
            .with("fcm.googleapis.com/*", status)
            .prevent_stray_requests();
        let path = format!("/account/phones/{}/try", added["id"].as_str().expect("an ID"));
        let tried = app
            .post(&path)
            .acting_as(&jen)
            .header("X-Books-Person", jen.id.to_string())
            .json(json!({}))
            .await;
        assert_eq!(tried.json(), json!({ "rang": rang }), "{status}");
        assert_eq!(rows().await?, [(jen.id as i64, "Android".into(), stays)], "{status}");
        let listed = account(&app, &jen).await["phones"].as_array().map(Vec::len);
        assert_eq!(listed, Some(usize::from(stays)), "{status}");
    }
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_push)]
async fn other_addresses_are_refused(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    let http = client::fake();
    let wrong = [
        json!({ "address": "https://example.com/push" }),
        json!({ "address": "http://fcm.googleapis.com/fcm/send/1" }),
        json!({ "address": "https://fcm.googleapis.com:8443/fcm/send/1" }),
        json!({ "address": "https://fcm.googleapis.com.example.com/1" }),
        json!({ "address": "https://notfcm.googleapis.com/1" }),
        json!({ "address": "https://jen@fcm.googleapis.com/1" }),
        json!({ "address": "https://push.apple.com/1" }),
        json!({ "address": "https://push.apple.com.example.com/1" }),
        json!({ "address": "https://evilpush.apple.com/1" }),
        json!({ "address": "https://127.0.0.1/1" }),
        json!({ "address": "https://localhost/1" }),
        json!({ "address": "not an address" }),
        json!({ "address": "" }),
        json!({ "address": format!("https://fcm.googleapis.com/{}", "a".repeat(2048)) }),
        json!({ "p256dh": "" }),
        json!({ "p256dh": PHONE_SECRET }),
        json!({ "p256dh": format!("BAAA{}", &PHONE_PUBLIC[4..]) }),
        json!({ "auth": "" }),
        json!({ "auth": PHONE_PUBLIC }),
        json!({ "phone_name": "" }),
        json!({ "phone_name": "a".repeat(101) }),
    ];
    for changes in wrong {
        let refused = add_phone(&app, &jen, with(phone(ANDROID), changes.clone())).await;
        assert_eq!(refused.status(), 422, "{changes}");
        app.travel(1.minutes());
    }
    assert_eq!(rows().await?, []);
    for address in [
        ANDROID,
        IPHONE,
        "https://updates.push.services.mozilla.com/wpush/v2/1",
        "https://wns2-sg2p.notify.windows.com/w/?token=1",
    ] {
        add_phone(&app, &jen, phone(address)).await.assert_status(201);
    }
    assert_eq!(rows().await?.len(), 4);
    http.assert_nothing_sent();
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_push)]
async fn one_phone_two_people(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    let first = account(&app, &jen).await["phones"].clone();
    add_phone(
        &app,
        &keeper,
        with(phone(ANDROID), json!({ "phone_name": "Shop phone" })),
    )
    .await
    .assert_status(201);
    assert_eq!(rows().await?, [(keeper.id as i64, "Shop phone".into(), true)]);
    assert_eq!(account(&app, &jen).await["phones"], json!([]));
    let now = account(&app, &keeper).await["phones"].clone();
    assert_eq!((&now[0]["id"], &now[0]["mark"]), (&first[0]["id"], &first[0]["mark"]));
    assert_everybody_is_asked().await
}

/// A browser that held the address of the person before gives it back, and has a fresh one.
#[laravel::test(app = with_push)]
async fn an_address_that_was_given_back_leaves_every_list(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    add_phone(&app, &jen, phone(IPHONE)).await.assert_status(201);
    let fresh = format!("{ANDROID}-2");
    let replaces = |address: &str| with(phone(&fresh), json!({ "replaces": address }));
    add_phone(&app, &keeper, replaces(ANDROID)).await.assert_status(201);
    let mine = |person: &app::models::User| (person.id as i64, "Android".to_string(), true);
    assert_eq!(rows().await?, [mine(&keeper), mine(&jen)]);
    // The address that it has now stays, and one that nobody knows changes nothing.
    for address in [fresh.as_str(), "https://fcm.googleapis.com/fcm/send/unknown"] {
        add_phone(&app, &keeper, replaces(address)).await.assert_status(201);
        assert_eq!(rows().await?, [mine(&keeper), mine(&jen)]);
    }
    // A phone that is refused takes nothing away.
    let refused = with(replaces(IPHONE), json!({ "auth": "" }));
    add_phone(&app, &keeper, refused).await.assert_status(422);
    assert_eq!(rows().await?.len(), 2);
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_mixed_keys)]
async fn two_keys_that_are_no_pair_offer_no_phone(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(422);
    assert_eq!(account(&app, &jen).await["pushKey"], Value::Null);
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_push)]
async fn i_see_only_my_phones(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    let mine = add_phone(&app, &keeper, phone(IPHONE)).await.assert_status(201).json();
    let http = client::fake();

    let page = account(&app, &jen).await;
    assert_eq!(page["pushKey"], SERVER_PUBLIC);
    assert_eq!(page["phones"].as_array().map(Vec::len), Some(1));
    let fields: Vec<&String> = page["phones"][0].as_object().expect("a phone").keys().collect();
    // The address and the keys stay on the server.
    assert_eq!(fields, ["id", "name", "mark"]);

    let id = mine["id"].as_str().expect("an ID");
    let as_jen = jen.id.to_string();
    let tried = app.post(format!("/account/phones/{id}/try")).acting_as(&jen);
    tried
        .header("X-Books-Person", &as_jen)
        .json(json!({}))
        .await
        .assert_status(404);
    let removed = app.delete(format!("/account/phones/{id}")).acting_as(&jen);
    removed.header("X-Books-Person", &as_jen).await.assert_status(404);
    // The page was made for somebody who is not signed in any more.
    let removed = app.delete(format!("/account/phones/{id}")).acting_as(&keeper);
    removed.header("X-Books-Person", &as_jen).await.assert_status(401);
    http.assert_nothing_sent();
    assert_eq!(rows().await?.len(), 2);

    let removed = app.delete(format!("/account/phones/{id}")).acting_as(&keeper);
    removed
        .header("X-Books-Person", keeper.id.to_string())
        .await
        .assert_status(200);
    assert_eq!(rows().await?, [(jen.id as i64, "Android".into(), true)]);
    assert_everybody_is_asked().await
}

#[laravel::test(app = with_push)]
async fn what_locks_a_text_is_stored_locked(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    let keys: Option<String> = db::query!("SELECT keys FROM phones").scalar().await?;
    let keys = keys.expect("the keys");
    assert!(!keys.contains(PHONE_SECRET) && !keys.contains(PHONE_PUBLIC));
    assert!(laravel::crypt::decrypt_string(&keys)?.contains(PHONE_SECRET));
    assert_everybody_is_asked().await
}

#[laravel::test(app = without_push)]
async fn without_keys_push_is_off(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    let http = client::fake();
    let refused = add_phone(&app, &jen, phone(ANDROID)).await;
    refused.assert_status(422);
    assert_eq!(refused.json()["message"], "This server does not knock on phones.");
    assert_eq!(rows().await?, []);
    assert_eq!(account(&app, &jen).await["pushKey"], Value::Null);
    send_messages().await?;
    http.assert_nothing_sent();
    assert_everybody_is_asked().await
}

#[laravel::test]
async fn push_keys_prints_two_keys_that_fit(app: Application) -> laravel::Result<()> {
    let made = app.command("push:keys").await;
    made.assert_successful();
    let printed = made.output();
    let lines: Vec<&str> = printed.lines().collect();
    let [public, private] = lines.as_slice() else {
        panic!("{} lines", lines.len());
    };
    let public = public.strip_prefix("WEB_PUSH_PUBLIC_KEY=").expect("the public key");
    let private = private.strip_prefix("WEB_PUSH_PRIVATE_KEY=").expect("the private key");
    let pair = agreement::PrivateKey::from_private_key(&ECDH_P256, &bytes(private)).expect("a private key");
    assert!(pair.compute_public_key().expect("a public key").as_ref() == bytes(public));
    assert_everybody_is_asked().await
}

#[test]
fn a_key_is_never_shown_by_a_log() {
    use app::config::services::PushKey;
    let key: PushKey<32> = SERVER_PRIVATE.parse().expect("a key");
    assert_eq!(format!("{key:?}"), "PushKey(hidden)");
    for wrong in ["", "short", SERVER_PUBLIC, "not base64url!"] {
        assert!(wrong.parse::<PushKey<32>>().is_err(), "{wrong}");
    }
}
