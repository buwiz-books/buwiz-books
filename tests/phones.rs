//! The phones of a person: adding, listing and removing them, and what a knock looks like on its way.

use app::knock::send::send_messages;
use aws_lc_rs::agreement::{self, ECDH_P256};
use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use laravel::db;
use laravel::http::client;
use laravel::testing::prelude::*;
use phone::{
    ANDROID, IPHONE, PHONE_PUBLIC, PHONE_SECRET, PUSH_IS_ON, SERVER_PRIVATE, SERVER_PUBLIC, add_phone, bytes,
    is_phone_of, mixed_keys, open, phone, shown,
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
    Ok(())
}

/// The table "What a phone answers" for a press on "Try it now".
#[laravel::test(app = with_push)]
async fn try_it_now_says_what_the_phone_answers(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    for (status, rang, stays) in [
        (201, true, true),
        (404, false, false),
        (410, false, false),
        (401, false, true),
        (403, false, true),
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
    Ok(())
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
    Ok(())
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
    Ok(())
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
    Ok(())
}

/// A page that opens asks whether the phone is on the list of its person. An address that is not leaves every list.
#[laravel::test(app = with_push)]
async fn a_page_that_opens_asks_whose_phone_it_is(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    let mine = (jen.id as i64, "Android".to_string(), true);
    for (name, who, sql, is_mine) in [
        ("on her list", &jen, "address", true),
        ("somebody else is signed in", &keeper, "address", false),
        ("its address is gone", &jen, "gone", false),
        ("added with an earlier key", &jen, "key", false),
    ] {
        db::query!("DELETE FROM phones").delete().await?;
        for address in [ANDROID, IPHONE] {
            add_phone(&app, &jen, phone(address)).await.assert_status(201);
        }
        db::query!(
            "UPDATE phones
             SET gone_at = CASE WHEN {sql} = 'gone' THEN now() END,
                 server_key = CASE WHEN {sql} = 'key' THEN 'an earlier key' ELSE server_key END
             WHERE address = {ANDROID}"
        )
        .update()
        .await?;
        assert_eq!(is_phone_of(&app, who, ANDROID).await, is_mine, "{name}");
        // The other phone of Jen stays.
        let left = if is_mine {
            vec![mine.clone(), mine.clone()]
        } else {
            vec![mine.clone()]
        };
        assert_eq!(rows().await?, left, "{name}");
        app.travel(2.minutes());
    }
    assert!(!is_phone_of(&app, &keeper, "https://fcm.googleapis.com/fcm/send/unknown").await);
    // The page was made for somebody who is not signed in any more.
    let stale = app
        .post("/account/phones/this")
        .acting_as(&keeper)
        .header("X-Books-Person", jen.id.to_string())
        .json(json!({ "address": IPHONE }))
        .await;
    stale.assert_status(401);
    assert_eq!(rows().await?.len(), 1);
    Ok(())
}

/// Without a key no phone rings, and nobody loses one.
#[laravel::test(app = without_push)]
async fn while_push_is_off_a_phone_stays_with_its_person(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    let (id, user_id) = (laravel::str::uuid(), jen.id as i64);
    db::query!(
        "INSERT INTO phones (id, user_id, address, keys, server_key, phone_name)
         VALUES ({id}, {user_id}, {ANDROID}, 'locked', 'the key', 'Android')"
    )
    .insert()
    .await?;
    assert!(is_phone_of(&app, &jen, ANDROID).await);
    assert!(!is_phone_of(&app, &keeper, ANDROID).await);
    assert_eq!(rows().await?, []);
    Ok(())
}

/// A person has at most 10 phones on the list. One that is gone, or that was added with an earlier key, does not count.
#[laravel::test(app = with_push)]
async fn the_eleventh_phone_is_refused(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    for at in 0..10 {
        add_phone(&app, &jen, phone(&format!("{ANDROID}-{at}")))
            .await
            .assert_status(201);
    }
    let refused = add_phone(&app, &jen, phone(ANDROID)).await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "You have 10 phones already. Remove one in your account first."
    );
    assert_eq!(rows().await?.len(), 10);
    // A phone that is on the list, and one that has a new address, take no new place.
    add_phone(&app, &jen, phone(&format!("{ANDROID}-1")))
        .await
        .assert_status(201);
    let fresh = with(phone(ANDROID), json!({ "replaces": format!("{ANDROID}-1") }));
    add_phone(&app, &jen, fresh).await.assert_status(201);
    assert_eq!(rows().await?.len(), 10);
    db::query!("UPDATE phones SET gone_at = now() WHERE address = {ANDROID}")
        .update()
        .await?;
    add_phone(&app, &jen, phone(IPHONE)).await.assert_status(201);
    app.travel(2.minutes());
    db::query!("UPDATE phones SET server_key = 'an earlier key' WHERE address = {IPHONE}")
        .update()
        .await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    assert_eq!(account(&app, &jen).await["phones"].as_array().map(Vec::len), Some(10));
    assert_eq!(rows().await?.len(), 10);
    Ok(())
}

/// The sign-out takes the phone that it names off the list of its person, and nothing of a phone stops it.
#[laravel::test(app = with_push)]
async fn a_phone_that_signs_out_leaves_the_list(app: Application) -> laravel::Result<()> {
    let (jen, keeper) = (person("jen@example.com").await?, person("keeper@example.com").await?);
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    add_phone(&app, &jen, phone(&format!("{ANDROID}-2")))
        .await
        .assert_status(201);
    add_phone(&app, &keeper, phone(IPHONE)).await.assert_status(201);
    for (body, left) in [
        (json!({}), 3),
        (json!({ "phone": null }), 3),
        (json!({ "phone": 7 }), 3),
        (json!({ "phone": "https://fcm.googleapis.com/fcm/send/unknown" }), 3),
        // The phone of somebody else.
        (json!({ "phone": IPHONE }), 3),
        (json!({ "phone": ANDROID }), 2),
    ] {
        let signed_out = app.post("/logout").acting_as(&jen).json(body.clone()).await;
        signed_out.assert_ok();
        assert_eq!(rows().await?.len(), left, "{body}");
    }
    Ok(())
}

#[test]
fn the_contact_is_an_address_on_a_public_domain() {
    use app::config::services::is_public_contact;
    for (contact, is_public) in [
        ("mailto:help@example.com", true),
        ("mailto:help@mail.example.com", true),
        ("https://example.com", true),
        ("https://example.com/contact", true),
        ("", false),
        ("help@example.com", false),
        ("mailto:", false),
        ("mailto:help", false),
        ("mailto:@example.com", false),
        ("mailto:help@localhost", false),
        ("mailto:help@books.local", false),
        ("mailto:help@books.localhost", false),
        ("mailto:help@books", false),
        ("mailto:help@127.0.0.1", false),
        ("mailto:help@8.8.8.8", false),
        ("mailto:help@[::1]", false),
        ("mailto:help@example.com/page", false),
        ("mailto:help me@example.com", false),
        ("http://example.com", false),
        ("https://localhost", false),
        ("https://books", false),
        ("https://10.0.0.1", false),
        ("https://8.8.8.8", false),
        ("https://[2606:4700::1]", false),
        ("ftp://example.com", false),
    ] {
        assert_eq!(is_public_contact(contact), is_public, "{contact}");
    }
}

fn with_a_contact_of_nobody() -> Application {
    app::testing::configure()
        .with_envs(PUSH_IS_ON)
        .with_env("WEB_PUSH_CONTACT", "mailto:help@localhost")
        .create()
}

#[laravel::test(app = with_a_contact_of_nobody)]
async fn a_contact_that_nobody_reaches_turns_push_off(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(422);
    assert_eq!(account(&app, &jen).await["pushKey"], Value::Null);
    Ok(())
}

#[laravel::test(app = with_mixed_keys)]
async fn two_keys_that_are_no_pair_offer_no_phone(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(422);
    assert_eq!(account(&app, &jen).await["pushKey"], Value::Null);
    Ok(())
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
    Ok(())
}

#[laravel::test(app = with_push)]
async fn what_locks_a_text_is_stored_locked(app: Application) -> laravel::Result<()> {
    let jen = person("jen@example.com").await?;
    add_phone(&app, &jen, phone(ANDROID)).await.assert_status(201);
    let keys: Option<String> = db::query!("SELECT keys FROM phones").scalar().await?;
    let keys = keys.expect("the keys");
    assert!(!keys.contains(PHONE_SECRET) && !keys.contains(PHONE_PUBLIC));
    assert!(laravel::crypt::decrypt_string(&keys)?.contains(PHONE_SECRET));
    Ok(())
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
    Ok(())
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
    Ok(())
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
