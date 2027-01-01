#![allow(dead_code)]

use app::models::User;
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

use super::shop::Business;

impl Business {
    /// The props of a page of the cards. Whoever opens it: opening writes nothing, and every place of money there is, also
    /// of another business, is offered for a shop exactly when the door takes a cost from it.
    pub async fn card_page(&self, user: &User, page: &str) -> laravel::Result<Value> {
        let before = (self.rows().await?, self.setup().await?);
        let opened = self
            .app
            .get(format!("/w/{}/{page}", self.slug))
            .acting_as(user)
            .header("X-Inertia", "true")
            .await;
        opened.assert_status(200);
        let props = opened.json()["props"].clone();
        if page.split('?').next() == Some("today") {
            self.assert_offers_what_the_door_takes(&props).await?;
        }
        assert_eq!((self.rows().await?, self.setup().await?), before);
        Ok(props)
    }

    async fn assert_offers_what_the_door_takes(&self, props: &Value) -> laravel::Result<()> {
        let every_place: Vec<Uuid> = db::query!("SELECT id FROM financial_accounts ORDER BY id")
            .select_as()
            .await?;
        for shop in props["shops"].as_array().expect("shops") {
            let offered = shop["places"].as_array().expect("places");
            for place in &every_place {
                let look = self
                    .knock(
                        &self.owner,
                        json!({
                            "action": "cost.save",
                            "version": 1,
                            "repeat_key": "a-look-1",
                            "save": false,
                            "blanks": {
                                "shop": shop["id"],
                                "day": props["today"],
                                "what": "Any cost",
                                "amount": "12.34",
                                "paid_from": place,
                            },
                        }),
                    )
                    .await
                    .json();
                let is_offered = offered.iter().any(|offered| offered["id"] == json!(place));
                // A saved day takes the cost from its drawer as a fix.
                let takes_it = look["answer"] == "ready" || look["fix_day"].is_object();
                assert_eq!(is_offered, takes_it, "{shop} {place} {look}");
            }
        }
        Ok(())
    }
}

/// A shop of the page as the blanks of `shop.save`.
pub fn blanks_of(shop: &Value) -> Value {
    let mut blanks = shop.clone();
    let loaded_from = blanks.as_object_mut().expect("a shop").remove("updated_at");
    assert!(loaded_from.is_some(), "{shop}");
    blanks
}

pub fn names(list: &Value) -> Vec<&str> {
    let list = list.as_array().expect("a list");
    list.iter().map(|item| item["name"].as_str().expect("a name")).collect()
}
