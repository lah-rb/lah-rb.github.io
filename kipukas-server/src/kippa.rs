//! The card catalog as Kippa reads it.
//!
//! Kippa (the rules assistant) is given the cards as one JSON file,
//! `kipukas-server/cards_catalog.json`, which is kept in the repository and
//! handed to it by hand. `card-pages` writes the file from the engine's
//! catalog whenever it differs. It is not part of the site.
//!
//! Build time only: left out of the browser's engine.

use serde::Serialize;
use serde_json::Value;

use crate::catalog::Card;
use crate::site;

/// One of a card's keal means. `hearts` is the card file's `count`: how many
/// injuries this keal means takes, one heart on the card's page for each.
/// Kippa is given it under the name the rules and the page use; "count" said
/// nothing of what was counted, and since 2026-11-27 it is the only place a
/// card says how much it can take (`injury_tolerance` is retired).
#[derive(Serialize)]
struct KealMeans<'a> {
    name: &'a str,
    adaptations: &'a [&'a str],
    hearts: u8,
}

/// One card. The order of the fields is the order they are written in.
#[derive(Serialize)]
struct Entry<'a> {
    slug: &'a str,
    title: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    card_variation: Option<&'a str>,
    core_adaptation: Option<&'a str>,
    motivation: Option<&'a str>,
    habitat: Option<&'a str>,
    movement_range: Value,
    die: String,
    brawl_power: &'a str,
    keal_means: Vec<KealMeans<'a>>,
    tameability: Option<u32>,
    scarcity: Option<&'a str>,
    tags: &'a str,
    history: Option<&'a str>,
    game_effects: Option<&'a str>,
    // What a trap or a sabotage card does. Their pages show these and no
    // game effects (`card_panel`), and until 2026-11-27 none of it reached
    // Kippa: a trap was a title and a story. Left out of a card that has
    // none, which is every card of another type.
    /// Trap: its activation and detection numbers. Sabotage: what the player
    /// must do or roll.
    #[serde(skip_serializing_if = "Option::is_none")]
    criteria: Option<&'a str>,
    /// Trap: what happens when it activates.
    #[serde(skip_serializing_if = "Option::is_none")]
    activation: Option<&'a str>,
    /// Trap: what happens when it is detected.
    #[serde(skip_serializing_if = "Option::is_none")]
    detection: Option<&'a str>,
    /// Sabotage: what happens when it succeeds.
    #[serde(skip_serializing_if = "Option::is_none")]
    success: Option<&'a str>,
    /// Sabotage: what happens to the player when it fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<&'a str>,
    url: String,
}

/// The dice a card rolls, in one line.
///
/// A card that rolls one die to attack and another to defend has no `die` of
/// its own: its page shows the two as "Atk: … Def: …" (`card_panel`), and
/// Kippa is told the same in whole words. Without this such a card reached
/// Kippa with no die at all.
fn dice(card: &Card) -> String {
    if !card.die.is_empty() || (card.atk_die.is_none() && card.def_die.is_none()) {
        return card.die.to_string();
    }
    format!("Attack: {}, Defense: {}", card.atk_die.unwrap_or("none"), card.def_die.unwrap_or("none"))
}

/// How far a card moves: a number of spaces, or what the card says in words.
///
/// A card that moves some other way than by a number of spaces writes its
/// movement as text ("Move to any stand in water, cannot move on land."), and
/// its page shows that text (`card_panel`). Until 2026-11-27 such a card
/// reached Kippa with a movement of 0, which is how a card with no movement
/// at all is written.
fn movement(card: &Card) -> Value {
    match card.movement_range_text {
        Some(text) if text.trim().parse::<u8>().is_err() => {
            // A card may open its text with a line break for its own page.
            let text = text.trim();
            Value::from(text.strip_prefix("<br>").unwrap_or(text).trim())
        }
        _ => Value::from(card.movement_range),
    }
}

/// The catalog as JSON, one entry per card, indented. The not-found page is
/// left out: it shows the same card as `/fourohfour`.
pub fn catalog(cards: &[Card]) -> String {
    let entries: Vec<Entry> = cards
        .iter()
        .filter(|card| !site::is_not_found_page(card))
        .map(|card| Entry {
            slug: card.slug,
            title: card.title,
            kind: card.layout,
            card_variation: card.card_variation,
            core_adaptation: card.core_adaptation,
            motivation: card.motivation,
            habitat: card.habitat,
            movement_range: movement(card),
            die: dice(card),
            brawl_power: card.brawl_power,
            keal_means: card
                .keal_means
                .iter()
                .map(|km| KealMeans { name: km.name, adaptations: km.adaptations, hearts: km.count })
                .collect(),
            tameability: card.tameability,
            scarcity: card.scarcity,
            tags: card.tags,
            history: card.history,
            game_effects: card.game_effects,
            criteria: card.criteria,
            activation: card.activation,
            detection: card.detection,
            success: card.success,
            failure: card.failure,
            url: site::address(card),
        })
        .collect();
    serde_json::to_string_pretty(&entries).expect("the catalog is plain data")
}

/// One recipe of the lookup: the item cards it takes, by title, what they
/// make and what that does. One item is what that item does alone.
#[derive(Serialize)]
struct Recipe<'a> {
    items: Vec<&'a str>,
    makes: &'a str,
    does: &'a str,
}

/// The recipes and the page where players look them up.
#[derive(Serialize)]
struct Recipes<'a> {
    page: String,
    recipes: Vec<Recipe<'a>>,
}

/// The address of the recipe lookup. Since 2026-12-04 the lookup is a dialog
/// in the toolbar, and this address forwards to the binder with the dialog
/// open (`sections/recipes.html`), so the links Kippa gives still land on it.
const RECIPES_PAGE: &str = "/recipes";

/// The recipes as JSON, written beside the card catalog as
/// `recipes_catalog.json`. They are the lookup's own (`game::recipes`), the
/// items named by their cards' titles. Until 2026-12-02 Kippa had no recipes:
/// it knew how crafting works but not what any combination makes.
///
/// The lookup shows some names with a colon after them ("Pillow:"), set
/// before the effect. Kippa is given the name without it.
pub fn recipes(cards: &[Card]) -> String {
    let title = |item: &'static str| cards.iter().find(|card| card.slug == item).map_or(item, |card| card.title);
    let recipes = Recipes {
        page: format!("{}{}", site::SITE_URL, RECIPES_PAGE),
        recipes: crate::game::recipes::all()
            .into_iter()
            .map(|(items, makes, does)| Recipe {
                items: items.into_iter().map(title).collect(),
                makes: makes.trim().trim_end_matches(':').trim_end(),
                does,
            })
            .collect(),
    };
    serde_json::to_string_pretty(&recipes).expect("the recipes are plain data")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CARDS;
    use serde_json::Value;

    fn entries() -> Vec<Value> {
        serde_json::from_str(&catalog(&CARDS)).expect("valid JSON")
    }

    #[test]
    fn the_recipes_are_the_lookups_every_one_by_its_items_titles() {
        let given: Value = serde_json::from_str(&recipes(&CARDS)).expect("valid JSON");
        assert_eq!(given["page"], "https://www.kipukas.cards/recipes");
        let list = given["recipes"].as_array().unwrap();
        // Five items alone, ten pairs and ten threes.
        assert_eq!(list.len(), 25);
        let sizes: Vec<usize> = list.iter().map(|r| r["items"].as_array().unwrap().len()).collect();
        assert_eq!(sizes.iter().filter(|n| **n == 1).count(), 5);
        assert_eq!(sizes.iter().filter(|n| **n == 2).count(), 10);
        assert_eq!(sizes.iter().filter(|n| **n == 3).count(), 10);
        let find = |items: &[&str]| {
            list.iter()
                .find(|r| r["items"].as_array().unwrap().iter().map(|i| i.as_str().unwrap()).eq(items.iter().copied()))
                .unwrap_or_else(|| panic!("{:?}", items))
                .clone()
        };
        // Named by the card titles, with no colon after the name.
        let atlatl = find(&["Feathers", "Sticks"]);
        assert_eq!(atlatl["makes"], "Atlatl");
        assert!(atlatl["does"].as_str().unwrap().starts_with("Wielder now has a ranged attack"));
        assert_eq!(find(&["Cloth", "Feathers"])["makes"], "Pillow");
        assert_eq!(find(&["Cloth", "Honey"])["makes"], "Bee Bomb!");
        assert_eq!(find(&["Feathers", "Sticks", "String"])["makes"], "Basic bow");
        // An item alone does what its card says.
        let sticks = CARDS.iter().find(|c| c.slug == "sticks").unwrap();
        assert_eq!(find(&["Sticks"])["makes"], "Hit with it...");
        assert_eq!(find(&["Sticks"])["does"], sticks.game_effects.unwrap());
        // Every recipe says what it makes and what that does.
        for r in list {
            let makes = r["makes"].as_str().unwrap();
            assert!(!makes.is_empty() && !makes.ends_with(':'), "{}", r);
            assert!(!r["does"].as_str().unwrap().is_empty(), "{}", r);
        }
    }

    #[test]
    fn every_card_but_the_not_found_page_is_listed_once() {
        let entries = entries();
        assert_eq!(entries.len(), CARDS.len() - 1);
        assert!(entries.iter().all(|e| e["slug"] != "404"));
        assert!(entries.iter().any(|e| e["slug"] == "fourohfour"));
    }

    #[test]
    fn an_entry_says_what_the_card_is() {
        let entries = entries();
        let brox = entries.iter().find(|e| e["slug"] == "brox_the_defiant").unwrap();
        assert_eq!(brox["title"], "Brox The Defiant");
        assert_eq!(brox["type"], "Character");
        assert_eq!(brox["url"], "https://www.kipukas.cards/brox_the_defiant/");
        assert!(brox["keal_means"].as_array().unwrap().iter().any(|km| km["name"] == "Crushing Hope"));
        // Its injuries are the hearts of its keal means, and nothing else.
        assert!(brox.get("injury_tolerance").is_none());
        let hearts: u64 = brox["keal_means"].as_array().unwrap().iter().map(|km| km["hearts"].as_u64().unwrap()).sum();
        assert_eq!(hearts, 3);
        assert!(brox["keal_means"].as_array().unwrap().iter().any(|km| km["hearts"] == 2), "one keal means with two hearts");
        // What a card does not have is null, not left out.
        let trap = entries.iter().find(|e| e["slug"] == "timebattle").unwrap();
        assert!(trap["tameability"].is_null() && trap["habitat"].is_null());
        assert_eq!(trap["keal_means"], Value::Array(vec![]));
    }

    #[test]
    fn movement_is_a_number_of_spaces_or_the_cards_own_words() {
        let entries = entries();
        let entry = |slug: &str| entries.iter().find(|e| e["slug"] == slug).unwrap().clone();
        // A number stays a number.
        let brox = CARDS.iter().find(|c| c.slug == "brox_the_defiant").unwrap();
        assert_eq!(entry("brox_the_defiant")["movement_range"], brox.movement_range);
        // Words are given as the card has them, without the page's line break.
        for card in CARDS.iter().filter(|c| c.slug != "404") {
            let written = &entry(card.slug)["movement_range"];
            match card.movement_range_text {
                Some(text) if text.trim().parse::<u8>().is_err() => {
                    let words = written.as_str().unwrap_or_else(|| panic!("{}: words expected", card.slug));
                    assert!(!words.is_empty() && !words.starts_with("<br>"), "{}", card.slug);
                    assert!(text.contains(words), "{}", card.slug);
                }
                _ => assert_eq!(written, card.movement_range, "{}", card.slug),
            }
        }
        let charm = entry("little_charm");
        assert_eq!(charm["movement_range"], "Move to any stand in water, cannot move on land.");
        // A card with no movement at all is still written 0.
        let trap = entry("timebattle");
        assert_eq!(trap["movement_range"], 0);
    }

    #[test]
    fn a_trap_and_a_sabotage_card_say_what_they_do() {
        let entries = entries();
        let entry = |slug: &str| entries.iter().find(|e| e["slug"] == slug).unwrap().clone();
        for card in CARDS.iter().filter(|c| c.slug != "404") {
            let e = entry(card.slug);
            // All that the card's page shows of it, and nothing made up for
            // a card that has none.
            for (field, text) in [
                ("criteria", card.criteria),
                ("activation", card.activation),
                ("detection", card.detection),
                ("success", card.success),
                ("failure", card.failure),
            ] {
                match text {
                    Some(text) => assert_eq!(e[field], text, "{} {}", card.slug, field),
                    None => assert!(e.get(field).is_none(), "{} {}", card.slug, field),
                }
            }
            if card.layout == "Trap" {
                assert!(e["criteria"].is_string() && e["activation"].is_string(), "{}", card.slug);
            }
            if card.layout == "Sabotage" {
                assert!(
                    e["criteria"].is_string() && e["success"].is_string() && e["failure"].is_string(),
                    "{}",
                    card.slug
                );
            }
        }
        assert!(entry("to_catch_a_spirit")["criteria"].as_str().unwrap().contains("Detection"));
        // A soul has none of these.
        assert!(entry("brox_the_defiant").get("criteria").is_none());
    }

    #[test]
    fn every_keal_means_says_its_hearts() {
        let entries = entries();
        let mut several = 0;
        for card in CARDS.iter().filter(|c| c.slug != "404") {
            let e = entries.iter().find(|e| e["slug"] == card.slug).unwrap();
            let given: Vec<(&str, u64)> = e["keal_means"]
                .as_array()
                .unwrap()
                .iter()
                .map(|km| (km["name"].as_str().unwrap(), km["hearts"].as_u64().unwrap()))
                .collect();
            let has: Vec<(&str, u64)> = card.keal_means.iter().map(|km| (km.name, km.count as u64)).collect();
            assert_eq!(given, has, "{}", card.slug);
            several += given.iter().filter(|(_, hearts)| *hearts > 1).count();
        }
        // Some keal means take more than one injury, and say so.
        assert!(several > 0);
    }

    #[test]
    fn a_card_with_one_die_to_attack_and_another_to_defend_says_both() {
        let entries = entries();
        let split = CARDS.iter().find(|c| c.die.is_empty() && c.atk_die.is_some() && c.def_die.is_some()).expect("a card with two dice");
        let entry = entries.iter().find(|e| e["slug"] == split.slug).unwrap();
        assert_eq!(entry["die"], format!("Attack: {}, Defense: {}", split.atk_die.unwrap(), split.def_die.unwrap()));
        // A card with one die says it as it always did, and a card that rolls
        // nothing says nothing.
        let brox = entries.iter().find(|e| e["slug"] == "brox_the_defiant").unwrap();
        assert_eq!(brox["die"], "D20");
        for card in CARDS.iter().filter(|c| c.die.is_empty() && c.atk_die.is_none() && c.def_die.is_none() && c.slug != "404") {
            let entry = entries.iter().find(|e| e["slug"] == card.slug).unwrap();
            assert_eq!(entry["die"], "", "{}", card.slug);
        }
    }

    #[test]
    fn the_fields_are_in_the_order_kippa_was_given() {
        let cloth = CARDS.iter().find(|c| c.slug == "cloth").expect("Cloth is in the catalog");
        let text = catalog(std::slice::from_ref(cloth));
        let order: Vec<usize> = ["\"slug\"", "\"title\"", "\"type\"", "\"card_variation\"", "\"keal_means\"", "\"tameability\"", "\"game_effects\"", "\"url\""]
            .iter()
            .map(|field| text.find(field).unwrap_or_else(|| panic!("{} is in the entry", field)))
            .collect();
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{:?}", order);
    }
}
