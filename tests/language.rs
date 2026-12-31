use std::path::Path;

use app::models::User;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

async fn pick(app: &Application, person: &User, locale: &str) -> TestResponse {
    app.patch("/account/language")
        .acting_as(person)
        .json(json!({ "locale": locale }))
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

/// The sentences without a name or a number in them that the door can say on a card. Their Tagalog is found by the English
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
    "The person who got it is not in this business.",
    "The person who closes is not in this business.",
    "This shop is not in this business, or it is closed.",
    "This was saved before, with other values. Nothing was changed.",
    "This is not what you saw before. Look at it, and save again.",
    "Something newer changed this cost. Take that back first.",
    "This entry is matched in an open reconciliation. Unmatch it first.",
    "The books are closed until today. Open them first, or do this tomorrow.",
];

#[test]
fn the_sentences_of_the_door_have_tagalog() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let tagalog: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("lang/fil.json")).expect("read lang/fil.json"))
            .expect("lang/fil.json is JSON");
    let door: String = std::fs::read_dir(root.join("src/actions"))
        .expect("read the actions")
        .map(|entry| std::fs::read_to_string(entry.expect("dir entry").path()).expect("read an action"))
        .collect();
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
