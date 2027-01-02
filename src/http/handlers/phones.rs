//! The phones of the signed-in person. They belong to no business, so every query here names the person.

use laravel::auth::Authenticated;
use laravel::crypt;
use laravel::db;
use laravel::http::{IntoResponse, Json, Response, StatusCode};
use laravel::lang;
use laravel::prelude::Params;
use laravel::str::{self, Uuid};
use laravel::validation::Valid;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::knock::send::{phones_on_the_list, try_phone};
use crate::models::User;
use crate::push::{self, Heard, MOST_PHONES, PhoneKeys};
use crate::tenancy::with_admin_context;

#[laravel::input]
#[validate(authenticated)]
pub struct StorePhone {
    /// Where the service of the phone maker takes a knock for it.
    #[validate(required, max_length(2048))]
    pub address: String,
    #[validate(required, max_length(200))]
    pub p256dh: String,
    #[validate(required, max_length(100))]
    pub auth: String,
    #[validate(required, max_length(100))]
    pub phone_name: String,
    /// The key of this server that the browser asked for its address with.
    #[validate(required, max_length(200))]
    pub server_key: String,
    /// The address that the browser gave back for this one.
    #[validate(max_length(2048))]
    pub replaces: Option<String>,
}

#[derive(Serialize)]
pub(super) struct MyPhone {
    id: Uuid,
    name: String,
    /// What the browser makes from its own address, to find itself in this list. The address stays here, because whoever
    /// has it can take the phone over.
    mark: String,
}

/// The phones of this person that a knock goes to.
pub(super) async fn phones_of(user_id: i64) -> laravel::Result<Vec<MyPhone>> {
    let phones = with_admin_context(async || phones_on_the_list(user_id).await).await?;
    let shown = phones.into_iter().map(|phone| MyPhone {
        id: phone.id,
        name: phone.phone_name,
        mark: hex::encode(Sha256::digest(phone.address)),
    });
    Ok(shown.collect())
}

/// What a page needs to offer "Knock on this phone at closing time".
#[derive(Serialize)]
pub(super) struct KnockOffer {
    /// The key that a phone needs before it takes a knock of this server.
    key: String,
    /// The shops that ask this person.
    shops: Vec<Uuid>,
    /// The marks of their phones.
    marks: Vec<String>,
}

/// Decided: it is offered only to the person whom the shop asks, because nobody else would hear it. The price is that the
/// owner names somebody on the card of the shop first.
pub(super) async fn knock_offer(user_id: i64, shops: Vec<Uuid>) -> laravel::Result<Option<KnockOffer>> {
    let Some(key) = push::public_key().filter(|_| !shops.is_empty()) else {
        return Ok(None);
    };
    let marks = phones_of(user_id).await?.into_iter().map(|phone| phone.mark).collect();
    Ok(Some(KnockOffer { key, shops, marks }))
}

/// Adds the phone that asks, or takes it over.
///
/// Decided: one phone belongs to the person who added it last, because the phone in the shop goes from hand to hand. The
/// price is that the person before gets no knock there any more.
///
/// Decided: the address that the browser gave back leaves the list of whoever had it, because it never rings again. The
/// price is none: who knows an address can take it over anyway.
///
/// Decided: a phone that is not on the list of its person any more leaves the table when they add one, so that nobody
/// collects rows. The price is that a server which gets its earlier keys back finds fewer phones.
pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(phone): Valid<StorePhone>,
) -> laravel::Result<Response> {
    let Some(key_of_now) = push::public_key() else {
        laravel::abort!(422, lang::get!("This server does not knock on phones."));
    };
    let StorePhone {
        address,
        p256dh,
        auth,
        phone_name,
        server_key,
        replaces,
    } = phone;
    if server_key != key_of_now {
        laravel::abort!(422, lang::get!("This phone was not added. Try again."));
    }
    let keys = PhoneKeys { p256dh, auth };
    if !push::is_push_address(&address) || !keys.are_usable() {
        laravel::abort!(422, lang::get!("This phone can not get a knock."));
    }
    let (id, user_id) = (str::uuid(), user.id as i64);
    let keys = crypt::encrypt_string(&serde_json::to_string(&keys)?)?;
    let id: Option<Uuid> = with_admin_context(async move || {
        // Two phones that the same person adds at the same moment are counted one after the other.
        db::query!("SELECT id FROM users WHERE id = {user_id} FOR NO KEY UPDATE")
            .statement()
            .await?;
        db::query!("DELETE FROM phones WHERE address = {replaces} AND address <> {address}")
            .delete()
            .await?;
        db::query!(
            "DELETE FROM phones
             WHERE user_id = {user_id} AND address <> {address} AND (gone_at IS NOT NULL OR server_key <> {server_key})"
        )
        .delete()
        .await?;
        let id: Option<Uuid> = db::query!(
            "INSERT INTO phones (id, user_id, address, keys, server_key, phone_name)
             VALUES ({id}, {user_id}, {address}, {keys}, {server_key}, {phone_name})
             ON CONFLICT (address) DO UPDATE
             SET user_id = EXCLUDED.user_id, keys = EXCLUDED.keys, server_key = EXCLUDED.server_key,
                 phone_name = EXCLUDED.phone_name, gone_at = NULL, updated_at = now()
             RETURNING id"
        )
        .scalar()
        .await?;
        if phones_on_the_list(user_id).await?.len() > MOST_PHONES {
            laravel::abort!(
                422,
                lang::get!("You have 10 phones already. Remove one in your account first.")
            );
        }
        Ok(id)
    })
    .await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response())
}

#[laravel::input]
#[validate(authenticated)]
pub struct ThisPhone {
    /// The address that the browser holds for knocks.
    #[validate(required, max_length(2048))]
    pub address: String,
}

/// Whether the phone that shows a page is on the list of the person who is signed in on it.
///
/// Decided: an address that is not theirs leaves the list of whoever had it, because a phone knocks only for who is signed
/// in on it, however the session before ended. The price is that the person before adds the phone again when they are back.
///
/// Decided: while push is off, every phone of the person counts as theirs, because there is no key to compare. The price is
/// that an address of an earlier key is given back only when push is on again.
pub async fn this_phone(
    Authenticated(user): Authenticated<User>,
    Valid(ThisPhone { address }): Valid<ThisPhone>,
) -> laravel::Result<Json<Value>> {
    let (user_id, server_key) = (user.id as i64, push::public_key());
    let is_mine = with_admin_context(async move || {
        db::query!(
            "DELETE FROM phones
             WHERE address = {address}
               AND NOT (user_id = {user_id} AND gone_at IS NULL AND server_key = COALESCE({server_key}, server_key))"
        )
        .delete()
        .await?;
        let is_mine: Option<bool> = db::query!("SELECT EXISTS (SELECT 1 FROM phones WHERE address = {address})")
            .scalar()
            .await?;
        Ok(is_mine == Some(true))
    })
    .await?;
    Ok(Json(json!({ "is_mine": is_mine })))
}

/// Takes the phone that signs out off the list of its person.
pub(super) async fn leave_phone(user_id: i64, address: String) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!("DELETE FROM phones WHERE address = {address} AND user_id = {user_id}")
            .delete()
            .await
    })
    .await?;
    Ok(())
}

pub async fn destroy(
    Authenticated(user): Authenticated<User>,
    Params(phone_id): Params<Uuid>,
) -> laravel::Result<Json<Value>> {
    let user_id = user.id as i64;
    let deleted = with_admin_context(async move || {
        db::query!("DELETE FROM phones WHERE id = {phone_id} AND user_id = {user_id}")
            .delete()
            .await
    })
    .await?;
    if deleted == 0 {
        laravel::abort!(404, "Phone not found");
    }
    Ok(Json(json!({ "deleted": true })))
}

/// "Try it now": knocks once on a phone of this person, and says whether its service took the knock.
pub async fn knock(
    Authenticated(user): Authenticated<User>,
    Params(phone_id): Params<Uuid>,
) -> laravel::Result<Json<Value>> {
    let rang = match try_phone(user.id as i64, phone_id).await? {
        Some(Heard::Rang) => true,
        Some(Heard::Gone | Heard::Nothing(_)) => false,
        None => laravel::abort!(404, "Phone not found"),
    };
    Ok(Json(json!({ "rang": rang })))
}
