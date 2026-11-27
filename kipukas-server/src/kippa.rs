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

#[derive(Serialize)]
struct KealMeans<'a> {
    name: &'a str,
    adaptations: &'a [&'a str],
    count: u8,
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
    injury_tolerance: u8,
    movement_range: Value,
    die: String,
    brawl_power: &'a str,
    keal_means: Vec<KealMeans<'a>>,
    tameability: Option<u32>,
    scarcity: Option<&'a str>,
    tags: &'a str,
    history: Option<&'a str>,
    game_effects: Option<&'a str>,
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
/// movement as text ("Move to any space in water, cannot move on land."), and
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
            injury_tolerance: card.injury_tolerance,
            movement_range: movement(card),
            die: dice(card),
            brawl_power: card.brawl_power,
            keal_means: card
                .keal_means
                .iter()
                .map(|km| KealMeans { name: km.name, adaptations: km.adaptations, count: km.count })
                .collect(),
            tameability: card.tameability,
            scarcity: card.scarcity,
            tags: card.tags,
            history: card.history,
            game_effects: card.game_effects,
            url: site::address(card),
        })
        .collect();
    serde_json::to_string_pretty(&entries).expect("the catalog is plain data")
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
        assert!(brox["injury_tolerance"].is_u64());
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
        assert_eq!(charm["movement_range"], "Move to any space in water, cannot move on land.");
        // A card with no movement at all is still written 0.
        let trap = entry("timebattle");
        assert_eq!(trap["movement_range"], 0);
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
