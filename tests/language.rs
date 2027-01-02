use std::path::Path;

use app::models::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;
use shop::Business;

#[path = "support/shop.rs"]
mod shop;

async fn pick(app: &Application, person: &User, locale: &str) -> TestResponse {
    app.patch("/account/language")
        .acting_as(person)
        .json(json!({ "locale": locale }))
        .await
}

async fn pick_on(app: &Application, person: &User, back: Value) -> TestResponse {
    app.patch("/account/language")
        .acting_as(person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({ "locale": "fil", "back": back }))
        .await
}

async fn account_page(app: &Application, person: &User) -> Value {
    app.get("/account")
        .acting_as(person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .json()
}

#[test]
fn every_text_on_the_new_pages_has_tagalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tagalog: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("lang/fil.json")).expect("read lang/fil.json"))
            .expect("lang/fil.json is JSON");
    let mut texts = Vec::new();
    collect(&root.join("resources/js"), &mut texts);
    assert!(texts.len() > 10, "found only {} texts", texts.len());

    let missing: Vec<&String> = texts
        .iter()
        .filter(|text| tagalog[text.as_str()].as_str().is_none_or(str::is_empty))
        .collect();
    assert!(missing.is_empty(), "no Tagalog for: {missing:#?}");
}

/// All sentences without a name, a number or a date in them that the door can say on a card. Their Tagalog is found by the English
/// words, so a sentence that changes in the door has to change here too.
const SAID_BY_THE_DOOR: &[&str] = &[
    "Fill this in.",
    "Write an amount, such as 1,500 or 90.50.",
    "Write an amount above zero.",
    "Write this with letters and numbers.",
    "Write a day, such as 2027-01-18.",
    "Write a time, such as 20:30.",
    "Choose a shop.",
    "Choose a person.",
    "Choose a place of money.",
    "This day is after today.",
    "This day is too long ago. Check the year.",
    "This place of money is not in this business, is closed, or holds another currency.",
    "This place of money is not in this business.",
    "The person who got it is not in this business.",
    "The person who closes is not in this business.",
    "This shop is not in this business, or it is closed.",
    "This was saved before, with other values. Nothing was changed.",
    "This is not what you saw before. Look at it, and save again.",
    "Something newer changed this cost. Take that back first.",
    "This entry is matched in an open reconciliation. Unmatch it first.",
    "The books are closed until today. Open them first, or do this tomorrow.",
    "This business has no account for its sales. Choose a list of accounts first.",
    "This business has no account for its costs. Choose a list of accounts first.",
    "Someone else was saving at the same time. Try again.",
    "An amount is too large.",
    "The app does not know this action. Reload the page and try again.",
    "Answer yes or no.",
    "Send this as text.",
    "Write a whole number.",
    "Choose a receipt or a question.",
    "Write the open days in order, 1 for Monday to 7 for Sunday.",
    "Leave this empty for a shop without a drawer.",
    "The app does not know the action of this receipt.",
    "This receipt is not in this business.",
    "A shop is not taken back. Change the shop instead.",
    "An Undo is not taken back. Save it again instead.",
    "Workspace not found",
    "The account of this place of money is gone",
    "The cost of this receipt is gone",
    "The account of this entry is gone",
    "An account of this shop is gone",
    "A place of money of this shop is gone",
    "There is no free name for the drawer",
    "Failed to write the receipt",
    "Send this as a list.",
    "Send each line with its blanks.",
    "Write an amount above zero, or leave the line out.",
    "Write an amount above zero, or leave it empty when it is not known yet.",
    "Name the person for a deposit and for borrowed money, and nobody for money of the owner.",
    "Write each place once.",
    "This shop has no drawer. Choose a place in each line.",
    "The drawer is counted. Leave it out here.",
    "Leave this empty: this shop has no drawer.",
    "Count the drawer.",
    "This shop has no box at home. Leave this empty.",
    "Write what was in the drawer in the morning.",
    "This day is saved. Fix the day to add this cost.",
    "This cost is counted in a saved day. Fix the day to change it.",
    "This day is not saved yet, so there is nothing to fix.",
    "Someone is changing this day. Load it again.",
    "Nothing is different. The day stays as it is saved.",
    "This line is not in the saved day any more. Look at the day again.",
    "Write each line once.",
    "A new line needs all its blanks.",
    "Is this sale in the total already?",
    "Write the sale or the new numbers, not both.",
    "No drawer was counted on this day. Change the number of the place instead.",
    "The drawer paid this cost before the closing. Take it out here, and save it again from the other place.",
    "This changes what stays in the drawer, and later days are saved.",
    "A shop is open on at least one day of the week.",
    "A rest day is not taken back. Close the day, or change the open days of the shop.",
    "This was only shown, so there is nothing to take back.",
    "A later day is saved. Take the days back first.",
    "Days are saved with these numbers. Take the days back first, last one first.",
    "Something newer changed this day. Take that back first.",
    "Something newer changed the first numbers. Take that back first.",
    "A person is not in this business.",
    "This receipt has no records.",
    "The income account of this shop is gone",
    "A place of this evening is missing",
    "The row of this day is gone",
    "The day of this receipt is gone",
    "Choose an account.",
    "Where does “:what” belong?",
    "Some saves do not fit the books.",
    "This question is not in this business.",
    "This question is not answered here.",
    "This question is answered already.",
    "This account is not in this business, or takes no costs.",
    "The answer of this receipt is gone",
    "A newer answer took the place of this one.",
];

/// Only a program that makes its own keys can get this one.
const SAID_TO_A_PROGRAM: &str = "The repeat_key needs 8 to 120 letters, digits or signs, without spaces.";

#[test]
fn the_sentences_of_the_door_have_tagalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tagalog: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("lang/fil.json")).expect("read lang/fil.json"))
            .expect("lang/fil.json is JSON");
    let mut door: String = std::fs::read_dir(root.join("src/actions"))
        .expect("read the actions")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| !path.ends_with("books_tests.rs"))
        .map(|path| std::fs::read_to_string(path).expect("read an action"))
        .map(|source| {
            source
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    let missing: Vec<&str> = door
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split('"').skip(1).step_by(2))
        .filter(|text| text.starts_with(char::is_uppercase) && text.ends_with('.') && !text.contains('{'))
        .filter(|text| !SAID_BY_THE_DOOR.contains(text) && *text != SAID_TO_A_PROGRAM)
        .collect();
    assert!(missing.is_empty(), "not in the list: {missing:#?}");

    for path in ["src/batch_item.rs", "src/accounting/reconciliation.rs"] {
        door += &std::fs::read_to_string(root.join(path)).expect("read a refusal from behind the door");
    }
    for sentence in SAID_BY_THE_DOOR {
        assert!(door.contains(sentence), "the door does not say: {sentence}");
        assert!(tagalog[*sentence].is_string(), "no Tagalog for: {sentence}");
    }
}

/// The texts of every `t('...')` call in the files that use `useTexts`.
fn collect(dir: &Path, texts: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("read front end") {
        let path = entry.expect("dir entry").path();
        let name = path.to_string_lossy().into_owned();
        if path.is_dir() {
            collect(&path, texts);
        } else if name.ends_with(".tsx") && !name.contains(".test.") {
            let source = std::fs::read_to_string(&path).expect("read source file");
            if !source.contains("useTexts()") {
                continue;
            }
            for (start, call) in source.match_indices("t(") {
                if source[..start].ends_with(|c: char| c.is_alphanumeric() || "_.$".contains(c)) {
                    continue;
                }
                let argument = source[start + call.len()..].trim_start();
                let quote = argument.chars().next().filter(|c| "'\"".contains(*c));
                let quote = quote.unwrap_or_else(|| panic!("{name}: write the text itself in t(...)"));
                let text = argument[1..].split(quote).next().unwrap_or_default();
                assert!(!text.contains('\\'), "{name}: write {text:?} without a backslash");
                texts.push(text.to_owned());
            }
        }
    }
}

#[laravel::test]
async fn a_person_picks_tagalog_and_it_stays(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    let ana = User::factory().create().await?;
    let before = account_page(&app, &jen).await;
    assert_eq!(before["component"], "Account/Show");
    assert_eq!(before["props"]["locale_chosen"], false);

    pick(&app, &jen, "fil").await.assert_ok();

    let jen = User::find_or_fail(jen.id).await?;
    let page = account_page(&app, &jen).await;
    assert_eq!(page["props"]["locale"], "fil");
    assert_eq!(page["props"]["locale_chosen"], true);
    let html = app
        .get("/account")
        .acting_as(&jen)
        .header("Accept-Language", "en")
        .await
        .text();
    assert!(html.contains(r#"<html lang="fil">"#));

    let html = app.get("/account").acting_as(&ana).await.text();
    assert!(html.contains(r#"<html lang="en">"#));
    assert_eq!(account_page(&app, &ana).await["props"]["locale_chosen"], false);
    Ok(())
}

#[laravel::test]
async fn a_person_stays_on_the_page_where_they_pick_the_language(app: Application) -> laravel::Result<()> {
    let jen = Business::without_vat(&app, "carinderia").await?;
    let today = "/w/carinderia/today";
    let page = |person: User| {
        app.get(today)
            .acting_as(&person)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
    };
    assert_eq!(page(jen.owner.clone()).await.json()["props"]["locale_chosen"], false);

    pick_on(&app, &jen.owner, json!(today)).await.assert_redirect_to(today);

    let page = page(User::find_or_fail(jen.owner.id).await?).await.json();
    assert_eq!(page["component"], "Today/Show");
    assert_eq!(page["props"]["locale"], "fil");
    assert_eq!(page["props"]["locale_chosen"], true);
    Ok(())
}

#[laravel::test]
async fn only_a_path_of_this_app_is_opened_after_the_language(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    for path in [
        "/",
        "/account",
        "/w/carinderia/today",
        "/w/carinderia/today?day=2027-01-18&x=%2F",
    ] {
        pick_on(&app, &jen, json!(path)).await.assert_redirect_to(path);
    }
    for path in [
        json!(null),
        json!(""),
        json!("account"),
        json!("//example.com"),
        json!("/w//example.com"),
        json!("/\\example.com"),
        json!("\\\\example.com"),
        json!("https://example.com/account"),
        json!("javascript:alert(1)"),
        json!("/\t/example.com"),
        json!("/account\r\nX-Other: 1"),
        json!("/account\u{0}"),
        json!("/account\u{7f}"),
        json!("/with space"),
        json!("/caf\u{e9}"),
    ] {
        pick_on(&app, &jen, path).await.assert_redirect_to("/account");
    }
    Ok(())
}

#[laravel::test]
async fn an_unknown_language_is_refused(app: Application) -> laravel::Result<()> {
    let person = User::factory().create().await?;
    pick(&app, &person, "xx")
        .await
        .assert_status(422)
        .assert_invalid(&["locale"]);
    assert_eq!(User::find_or_fail(person.id).await?.locale, None);
    Ok(())
}

#[laravel::test]
async fn a_guest_gets_the_language_of_the_browser(app: Application) {
    for (browser, locale) in [
        ("fil-PH,fil;q=0.9,en;q=0.8", "fil"),
        ("tl", "fil"),
        ("tl-PH, en;q=0.8", "fil"),
        ("en, TL;q=0.5", "en"),
        ("tlh", "en"),
        ("de", "en"),
    ] {
        let page = app
            .get("/login")
            .header("Accept-Language", browser)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .await;
        assert_eq!(page.json()["props"]["locale"], locale, "{browser}");
    }
}

#[laravel::test]
async fn a_page_with_english_texts_says_that_it_is_english(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    pick(&app, &jen, "fil").await.assert_ok();
    let jen = User::find_or_fail(jen.id).await?;

    let html = app.get("/workspaces/create").acting_as(&jen).await.text();
    assert!(html.contains(r#"<html lang="en">"#));
    let html = app.get("/login").header("Accept-Language", "fil").await.text();
    assert!(html.contains(r#"<html lang="en">"#));
    Ok(())
}
