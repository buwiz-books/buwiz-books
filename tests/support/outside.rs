#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};

use laravel::http::client::{self, HttpFake, Request};
use laravel::time::Timestamp;
use serde_json::Value;

use super::phone::shown;

/// A server whose mails go over HTTP, so that a test can take or refuse them like the knocks.
pub const MAIL_OVER_HTTP: [(&str, &str); 2] = [("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "a-test")];

/// The same numbers for the same seed (SplitMix64).
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % count as u64) as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum By {
    Push,
    Mail,
}

/// One knock for one person: the day, "evening" or "morning", and who is asked.
pub type Knocked = (String, &'static str, String);

/// One request that reached a phone service or the mail server.
#[derive(Debug, Clone)]
pub struct Ask {
    pub at: Timestamp,
    pub knocked: Knocked,
    pub by: By,
    pub is_taken: bool,
}

/// Everything around the app that a test can see and change: the phones, the mail server, and what is true of the shop.
/// It reads no row of the app.
#[derive(Default)]
pub struct Outside {
    pub now: Timestamp,
    /// The answers of the next knocks. Without one a phone rings, or its answer is drawn.
    pub answers: Vec<u16>,
    pub draws: Option<Random>,
    /// How many of 100 drawn answers are no success.
    pub bad_answers: usize,
    pub refuses_mail: bool,
    /// The days that somebody saved, or that were rest days.
    pub done: BTreeSet<String>,
    /// Who closes the shop, by the name in their address.
    pub closes: Option<String>,
    /// The phones on the list of each person, by their address.
    pub phones: BTreeMap<String, String>,
    pub asks: Vec<Ask>,
    /// What must never happen, and did.
    pub broken: Vec<String>,
    /// What happens while the next request is on its way.
    pub meanwhile: Option<Happens>,
}

pub type Happens = Box<dyn FnOnce(&mut Outside) + Send>;
pub type Shared = Arc<Mutex<Outside>>;

pub fn look(outside: &Shared) -> MutexGuard<'_, Outside> {
    outside.lock().expect("the world outside")
}

/// 0 is no answer at all.
fn answer(status: u16) -> client::FakeHandler {
    match status {
        0 => client::failed_connection(),
        201 => client::response()
            .status(201)
            .json(serde_json::json!({ "id": "mail-1" }))
            .into(),
        status => status.into(),
    }
}

pub fn listen(outside: &Shared) -> HttpFake {
    let (push, mail) = (Arc::clone(outside), Arc::clone(outside));
    client::fake()
        .with("fcm.googleapis.com/*", move |request: &Request| {
            let mut outside = look(&push);
            answer(outside.takes_knock(request))
        })
        .with("api.resend.com/*", move |request: &Request| {
            let mut outside = look(&mail);
            answer(outside.takes_mail(request))
        })
        .prevent_stray_requests()
}

impl Outside {
    fn takes_knock(&mut self, request: &Request) -> u16 {
        let address = request.url().to_string();
        let status = if self.answers.is_empty() {
            self.draw()
        } else {
            self.answers.remove(0)
        };
        let knock = shown(request);
        let tag: Vec<&str> = knock["tag"].as_str().expect("a tag").split(':').collect();
        let [_, _, day, name] = tag[..] else { panic!("{knock}") };
        let name = if name == "evening" { "evening" } else { "morning" };
        let Some(person) = self.phones.get(&address).cloned() else {
            self.broken.push(format!("{address} is on no list"));
            return status;
        };
        self.hears(By::Push, (day.into(), name, person), (200..300).contains(&status));
        if matches!(status, 404 | 410) {
            self.phones.remove(&address);
        }
        status
    }

    fn draw(&mut self) -> u16 {
        const NO_SUCCESS: [u16; 12] = [0, 400, 401, 403, 413, 429, 500, 503, 503, 503, 404, 410];
        let Some(random) = &mut self.draws else { return 201 };
        if random.below(100) < self.bad_answers {
            NO_SUCCESS[random.below(NO_SUCCESS.len())]
        } else {
            201
        }
    }

    fn takes_mail(&mut self, request: &Request) -> u16 {
        let mail: Value = serde_json::from_slice(request.body()).expect("JSON");
        let (text, subject) = (mail["text"].as_str().expect("a text"), mail["subject"].to_string());
        let to = mail["to"][0].as_str().or(mail["to"].as_str()).expect("somebody");
        let person = to
            .trim_matches(['<', '>'])
            .split('@')
            .next()
            .expect("a name")
            .to_string();
        let day = text.split("&day=").nth(1).expect("the page of a day")[..10].to_string();
        let name = if subject.contains("How was the day?") {
            "evening"
        } else {
            "morning"
        };
        let is_taken = !self.refuses_mail;
        self.hears(By::Mail, (day, name, person), is_taken);
        if is_taken { 201 } else { 500 }
    }

    fn hears(&mut self, by: By, knocked: Knocked, is_taken: bool) {
        let (day, _, person) = &knocked;
        if self.done.contains(day) {
            self.broken.push(format!("{knocked:?} by {by:?}, and the day is done"));
        }
        if self.closes.as_ref() != Some(person) {
            self.broken
                .push(format!("{knocked:?} by {by:?}, and they do not close"));
        }
        // All phones of a person are called at once.
        let is_again = |ask: &&Ask| ask.is_taken && ask.knocked == knocked && (ask.at != self.now || ask.by != by);
        if is_taken && let Some(ask) = self.asks.iter().find(is_again) {
            self.broken
                .push(format!("{knocked:?} by {by:?}, and {:?} asked at {}", ask.by, ask.at));
        }
        self.asks.push(Ask {
            at: self.now,
            knocked,
            by,
            is_taken,
        });
        if let Some(meanwhile) = self.meanwhile.take() {
            meanwhile(self);
        }
    }
}

/// The rule "Everybody who is due is asked by some way", from the outside: each of these people, who were due since a
/// moment and still are, was reached on a phone or by mail, or the mail server refused a mail for them since then.
pub fn assert_everybody_is_asked(asks: &[Ask], due: &BTreeMap<Knocked, Timestamp>) -> laravel::Result<()> {
    for (knocked, since) in due {
        let mut of_them = asks.iter().filter(|ask| ask.knocked == *knocked);
        if !of_them.any(|ask| ask.is_taken || (ask.by == By::Mail && ask.at >= *since)) {
            return Err(laravel::Error::msg(format!(
                "nobody asked {knocked:?}, due since {since}"
            )));
        }
    }
    Ok(())
}
