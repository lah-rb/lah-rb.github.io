//! `/api/cards`: the binder's grid of cards.
//!
//! The grid and the filter menu are engine-owned views (Pattern 13) of this
//! one route, so a change made through any of them draws all of them again.
//! The engine holds what the binder is showing ([`Binder`]): which cards (all
//! of them, those matching the filters ticked, or those matching a search)
//! and how many of them are on the page so far. The views are drawn from
//! that:
//!
//!   GET  /api/cards?columns=<columns in the page's grid>     the grid
//!   GET  /api/cards?menu=all|variations|soultypes|motivations|habitats
//!                                                            a part of the menu
//!
//! The grid renders the tiles on the page so far, at least a first batch of
//! [`ROWS`] rows, and after them, if there are more cards, a marker. When the
//! marker scrolls into view the page posts what it says (`shown=<n>`), the
//! engine shows that many, and the view is drawn again: the new tiles are
//! added after those already there.
//!
//!   POST /api/cards  shown=<n>              show at least n tiles
//!   POST /api/cards  toggle=all|<filter>    tick or untick a box of the menu
//!   POST /api/cards  searching=open|close   the search bar was opened or closed
//!   POST /api/cards  search=<text>          what is typed in it
//!
//! Each of the last three starts the grid again from the top.
//!
//! A search shows the cards that match what is typed, whatever the menu
//! says, and nothing while nothing is typed. Closing the search bar gives
//! back what the menu says. It finds as the rules book's search does
//! (`kipukas_rules_book/js/rules-book.js`, `performSearch`): see
//! [`searched`].
//!
//! A tile belongs to the page once drawn (`data-engine-keep`, and an id): its
//! art has loaded and faded in, and later drawings leave it alone. So adding
//! a batch touches nothing above it, and a tile that stays through a change
//! of filter does not flash.
//!
//! What the binder shows lasts as long as the engine does: until the page is
//! left. A fresh page shows every card.

use std::cell::RefCell;

use crate::catalog::{Card, CARDS};
use crate::game::matchup::{ARCHETYPES, MOTIVATIONS};
use crate::routes::util::{get_param, parse_form_body, parse_query, BOX_CLASS};
use crate::spelling;

/// How many rows of tiles are added at a time.
pub const ROWS: usize = 3;

/// The columns assumed when the page does not say how many its grid has.
const DEFAULT_COLUMNS: usize = 4;

/// The most tiles added at a time, however wide the page.
const LARGEST_BATCH: usize = 100;

/// The card types the menu filters by: what a card's `layout` is, and what
/// the menu calls it. In the order the menu lists them.
const VARIATIONS: [(&str, &str); 8] = [
    ("Character", "Character"),
    ("Species", "Species"),
    ("TerrainFeature", "TerrainFeature"),
    ("Trap", "Trap"),
    ("Sabotage", "Sabotage"),
    ("PersonalEffect", "PersonalEffect"),
    ("Item", "Item"),
    // A card of no particular type.
    ("card", "Other"),
];

/// The habitats the menu filters by, as the card files and the rules name
/// them, in the order the rules list them.
const HABITATS: [&str; 9] = [
    "Mountain",
    "Forest",
    "Plains",
    "Water",
    "Volcanic Ground",
    "Underground",
    "Digital Cloud",
    "Heavens",
    "Nomad",
];

/// What the binder is showing.
#[derive(Debug, Clone, PartialEq)]
struct Binder {
    /// "Show All" is ticked: every card.
    all: bool,
    /// The filters ticked. When not `all`: cards matching any of these (a
    /// type, an archetype, a motivation or a habitat); none ticked shows
    /// nothing. They stay ticked while `all` is on, ready for when it is off.
    filters: Vec<&'static str>,
    /// The search bar is open: the search decides, whatever the menu says.
    searching: bool,
    /// What is typed in the search bar. Nothing typed shows nothing.
    search: String,
    /// How many tiles are on the page so far. 0 until the first batch has
    /// been added to.
    shown: usize,
}

impl Default for Binder {
    fn default() -> Self {
        Binder {
            all: true,
            filters: Vec::new(),
            searching: false,
            search: String::new(),
            shown: 0,
        }
    }
}

/// The filter of this name, if the menu has one.
fn known_filter(name: &str) -> Option<&'static str> {
    VARIATIONS
        .iter()
        .map(|(value, _)| *value)
        .chain(ARCHETYPES)
        .chain(MOTIVATIONS)
        .chain(HABITATS)
        .find(|known| *known == name)
}

thread_local! {
    static BINDER: RefCell<Binder> = RefCell::new(Binder::default());
}

/// Show every card from the top, as a fresh page does.
pub fn reset() {
    BINDER.with(|binder| *binder.borrow_mut() = Binder::default());
}

/// The cards the binder is showing: in catalog order, or a search's best
/// first. Hidden cards (the 404 Glitch's two pages) are never among them.
fn selected(binder: &Binder) -> Vec<&'static Card> {
    // A search decides by what is typed, and nothing typed is no card.
    if binder.searching {
        return searched(&binder.search);
    }
    CARDS
        .iter()
        .filter(|card| {
            if card.hidden {
                return false;
            }
            if binder.all {
                return true;
            }
            // Not all: at least one filter is needed.
            !binder.filters.is_empty() && card_matches_filters(card, &binder.filters)
        })
        .collect()
}

/// Check if a card matches any of the given filter values.
/// Filters match against: layout, core_adaptation, motivation, habitat.
fn card_matches_filters(card: &Card, filters: &[&str]) -> bool {
    if filters.is_empty() {
        return true;
    }
    for f in filters {
        if card.layout.eq_ignore_ascii_case(f) {
            return true;
        }
        if let Some(gd) = card.core_adaptation {
            if gd.eq_ignore_ascii_case(f) {
                return true;
            }
        }
        if let Some(mot) = card.motivation {
            if mot.eq_ignore_ascii_case(f) {
                return true;
            }
        }
        if let Some(hab) = card.habitat {
            if hab.eq_ignore_ascii_case(f) {
                return true;
            }
        }
    }
    false
}

/// Small words a search of several words leaves out: the rules book's list.
const SMALL_WORDS: [&str; 48] = [
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "has",
    "have", "i", "if", "in", "into", "is", "it", "its", "my", "no", "not", "of", "on", "or", "so",
    "that", "the", "their", "them", "then", "there", "they", "this", "to", "was", "what", "when",
    "where", "which", "who", "will", "with", "you", "your",
];

/// A letter or digit of a word, as the rules book's search counts them.
fn word_char(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// What a search reads of a card, lower case, each part apart so that no
/// hit runs from one into the next: the title, the tags, and the address
/// with its underscores as spaces (`sboi threat plus plus`).
fn search_fields(card: &Card) -> [String; 3] {
    [card.title.to_lowercase(), card.tags.to_lowercase(), card.slug.replace('_', " ").to_lowercase()]
}

/// How well `phrase` stands in `text`, at best: 0 as whole words, 1 as the
/// start of a word (a word still being typed), 2 anywhere; None if not at all.
fn best_hit(text: &str, phrase: &str) -> Option<u8> {
    let starts = !word_char(phrase.chars().next());
    let ends = !word_char(phrase.chars().next_back());
    let mut best = None;
    let mut from = 0;
    while let Some(found) = text[from..].find(phrase) {
        let at = from + found;
        let end = at + phrase.len();
        let starts_word = starts || !word_char(text[..at].chars().next_back());
        let ends_word = ends || !word_char(text[end..].chars().next());
        let tier = if starts_word && ends_word { 0 } else if starts_word { 1 } else { 2 };
        best = Some(best.map_or(tier, |b: u8| b.min(tier)));
        if tier == 0 {
            break;
        }
        from = at + text[at..].chars().next().map_or(1, char::len_utf8);
    }
    best
}

/// Whether `word` stands in `text` as a whole word.
fn has_whole_word(text: &str, word: &str) -> bool {
    best_hit(text, word) == Some(0)
}

/// The cards a search finds, best first, as the rules book's search finds
/// places in the rules:
///
/// 1. The cards with what is typed, as typed: as whole words if any card
///    has it so ("is" is not "this"), else as the start of a word, else
///    anywhere. Those with it in their title first, as the rules book puts a
///    hit in a heading first; each group in catalog order.
/// 2. For several words, then the cards with all of them as whole words, in
///    any order and any part of the card, small words such as "the" left
///    out.
/// 3. Where neither finds a card, the same with each word no card has put as
///    the closest word by spelling that one does, as Kippa matches card names
///    (`crate::spelling`): "xboi" finds Sboi, "fire dargon" the fire dragons.
///
/// Capitals, the space around what is typed and quotes around it do not
/// matter. Nothing typed is no card.
fn searched(search: &str) -> Vec<&'static Card> {
    let search = search.trim();
    let unquoted = search.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(search);
    let phrase = unquoted.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    if phrase.is_empty() {
        return Vec::new();
    }
    let found = found_for(&phrase);
    if !found.is_empty() {
        return found;
    }
    match SPELLING.with(|index| index.respell(&phrase)) {
        Some(respelled) => found_for(&respelled),
        None => found,
    }
}

thread_local! {
    /// Every word of the cards a search reads, for matching by spelling.
    static SPELLING: spelling::Index = spelling::Index::new(
        CARDS
            .iter()
            .filter(|card| !card.hidden)
            .flat_map(search_fields)
            .flat_map(|field| spelling::words(&field)),
    );
}

/// The cards with `phrase` (lower case, its spaces single), as typed or all
/// its words: the first two steps of [`searched`].
fn found_for(phrase: &str) -> Vec<&'static Card> {
    let cards: Vec<(&'static Card, [String; 3])> =
        CARDS.iter().filter(|card| !card.hidden).map(|card| (card, search_fields(card))).collect();

    // 1. As typed: each card's best hit, and the best any card has.
    let hits: Vec<(Option<u8>, Option<u8>)> = cards
        .iter()
        .map(|(_, fields)| {
            let in_title = best_hit(&fields[0], phrase);
            let anywhere = fields.iter().filter_map(|f| best_hit(f, phrase)).min();
            (in_title, anywhere)
        })
        .collect();
    let tier = hits.iter().filter_map(|(_, anywhere)| *anywhere).min();
    let mut found: Vec<&'static Card> = Vec::new();
    if let Some(tier) = tier {
        let at_tier = |hit: Option<u8>| hit.is_some_and(|h| h <= tier);
        for title_first in [true, false] {
            for ((card, _), (in_title, anywhere)) in cards.iter().zip(&hits) {
                if at_tier(*anywhere) && at_tier(*in_title) == title_first {
                    found.push(card);
                }
            }
        }
    }

    // 2. All the words, in any order, where they do not stand together as typed.
    let words: Vec<&str> = phrase
        .split(' ')
        .filter(|w| w.chars().count() > 1 && !SMALL_WORDS.contains(w))
        .collect();
    if words.len() > 1 || (words.len() == 1 && phrase.contains(' ')) {
        for (card, fields) in &cards {
            if !found.iter().any(|f| f.slug == card.slug)
                && words.iter().all(|w| fields.iter().any(|f| has_whole_word(f, w)))
            {
                found.push(card);
            }
        }
    }
    found
}

/// Longest-side pixel cap for grid thumbnails. The Service Worker fetches the
/// whole `.jxl`, the WASM pool decodes it at full resolution, then downscales to
/// this size — keeping the decoded BMP tile-sized while staying crisp on a ~200px
/// tile at high DPI.
const GRID_THUMB_MAXDIM: u32 = 512;

/// Render a single card as an HTML fragment with skeleton placeholder and smooth image loading.
///
/// The tile has an id and is marked to be kept: once it is on the page, later
/// drawings of the grid leave it as it is, with its art loaded.
///
/// Each card has one `.jxl`; the grid requests it with `?d=<maxdim>` so the
/// decode worker pool downscales the full-resolution decode to a tile-sized,
/// fully-colored thumbnail. `object-cover` + the per-card `thumbnail` anchor
/// frames the tile.
fn render_card(card: &Card, delay_ms: usize, is_initial_load: bool) -> String {
    // Different animation delay for initial load vs scroll-loaded cards
    let stagger_delay = if is_initial_load {
        delay_ms // Keep nice stagger for initial load
    } else {
        delay_ms.min(180) // Cap at 180ms (3 cards worth) for scroll-loaded cards
    };

    let anchor = match card.thumbnail {
        "top" => "object-top",
        "bottom" => "object-bottom",
        _ => "object-center",
    };

    // Image-as-background tile: the art fills the rounded tile and the card name
    // is overlaid on a bottom gradient scrim. Skeleton sits under the image and
    // is cleared on load; a subtle hover zoom is clipped by overflow-hidden.
    format!(
        r#"<div id="tile-{slug}" data-engine-keep class="animate-card-fade-in relative w-40 h-64 lg:w-50 lg:h-68" style="animation-delay:{stagger}ms">
  <a href="{url}"
    class="group block relative w-full h-full rounded-md overflow-hidden shadow-lg active:shadow-inner bg-kip-drk-sienna"
  >
    <div class="skeleton-pulse absolute inset-0"></div>
    <img
      src="/assets/images/{img}?d={maxdim}"
      alt="{alt}"
      loading="lazy"
      decoding="async"
      fetchpriority="low"
      class="absolute inset-0 w-full h-full object-cover {anchor} opacity-0 transition duration-300 ease-out group-hover:scale-105"
      onload="this.classList.remove('opacity-0'); this.previousElementSibling.classList.remove('skeleton-pulse');"
    >
    <div class="absolute inset-x-0 bottom-0 bg-gradient-to-t from-black/85 via-black/45 to-transparent px-2 pt-8 pb-2">
      <span class="block text-center text-balance leading-tight font-semibold text-sm text-amber-50 line-clamp-2 drop-shadow-md">{title}</span>
    </div>
  </a>
</div>"#,
        slug = card.slug,
        stagger = stagger_delay,
        url = card.url,
        img = card.img_name,
        maxdim = GRID_THUMB_MAXDIM,
        anchor = anchor,
        alt = card.img_alt,
        title = card.title,
    )
}

/// Render the marker that follows the tiles when there are more cards: the
/// page posts what it says when it scrolls into view (`data-engine-seen`),
/// and the grid is drawn again with `shown` tiles.
///
/// It is as tall as a tile, so it holds a place in the grid's last row.
fn render_more(shown: usize) -> String {
    format!(
        r#"<div data-engine-post="/api/cards" data-engine-body="shown={shown}" data-engine-seen class="min-h-[16rem] md:min-h-[20rem]" data-scroll-load="true"></div>"#,
        shown = shown,
    )
}

/// Render the grid: the tiles on the page so far, at least one batch, and the
/// marker for more if there are more.
fn render_grid(batch: usize) -> String {
    let binder = BINDER.with(|binder| binder.borrow().clone());
    let cards = selected(&binder);
    let shown = binder.shown.max(batch).min(cards.len());

    let mut html = String::with_capacity(shown * 1100);
    for (place, card) in cards[..shown].iter().enumerate() {
        // Tiles fade in one after another within their batch. Batches after
        // the first arrive while scrolling, so theirs is quicker.
        let delay_ms = (place % batch) * 60;
        html.push_str(&render_card(card, delay_ms, place < batch));
    }
    if shown < cards.len() {
        html.push_str(&render_more(shown + batch));
    }
    html
}

/// One box of the menu: a post that ticks or unticks it.
fn render_box(value: &str, label: &str, ticked: bool, disabled: bool) -> String {
    format!(
        r#"<div><label><input type="checkbox" class="{class}" data-engine-post="/api/cards" data-engine-body="toggle={value}"{ticked}{disabled}>{label}</label></div>"#,
        class = BOX_CLASS,
        value = value.replace(' ', "%20"),
        label = label,
        ticked = if ticked { " checked" } else { "" },
        disabled = if disabled { " disabled" } else { "" },
    )
}

/// Render a part of the filter menu: `all` is the "Show All" box with the
/// number of cards the binder has, the others are a group of filters each.
///
/// While "Show All" is ticked the filters cannot be changed, and keep the
/// ticks they have. An unknown part renders nothing.
fn render_menu(part: &str) -> String {
    let binder = BINDER.with(|binder| binder.borrow().clone());
    let filter = |value: &'static str, label: &str| {
        render_box(value, label, binder.filters.contains(&value), binder.all)
    };
    match part {
        "all" => {
            let cards = CARDS.iter().filter(|card| !card.hidden).count();
            let label = format!("Show All - <strong>{}</strong>", cards);
            render_box("all", &label, binder.all, false)
        }
        "variations" => VARIATIONS.iter().map(|(value, label)| filter(value, label)).collect(),
        "soultypes" => ARCHETYPES.iter().map(|name| filter(name, name)).collect(),
        "motivations" => MOTIVATIONS.iter().map(|name| filter(name, name)).collect(),
        "habitats" => HABITATS.iter().map(|name| filter(name, name)).collect(),
        _ => String::new(),
    }
}

/// Handle GET /api/cards
///
/// With `menu=<part>`, a part of the filter menu. Otherwise the grid:
/// `columns` is how many columns the page's grid has; a batch is [`ROWS`]
/// rows of it.
pub fn handle(query: &str) -> String {
    let params = parse_query(query);
    if let Some(part) = get_param(&params, "menu") {
        return render_menu(part);
    }
    let columns = get_param(&params, "columns")
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_COLUMNS);
    render_grid((columns * ROWS).min(LARGEST_BATCH))
}

/// Handle POST /api/cards
///
/// `shown=<n>`: show at least n tiles (the marker's request for more). Asked
/// twice, it is done once.
///
/// `toggle=all`: tick or untick "Show All". `toggle=<filter>`: tick or untick
/// that filter; ignored while "Show All" is ticked, when the menu's filter
/// boxes are disabled, and for a name the menu does not have.
///
/// `searching=open` / `searching=close`: the search bar was opened or
/// closed. Either way nothing is typed in it yet, or any more.
///
/// `search=<text>`: what is typed in the search bar. Ignored when the bar is
/// closed: a letter still on its way when the bar closes changes nothing.
///
/// All but `shown` start the grid again from the top. Returns nothing; the
/// page draws the views again.
pub fn handle_post(body: &str) -> String {
    let params = parse_form_body(body);
    BINDER.with(|binder| {
        let mut binder = binder.borrow_mut();
        if let Some(shown) = get_param(&params, "shown") {
            let shown = shown.parse::<usize>().unwrap_or(0).min(CARDS.len());
            binder.shown = binder.shown.max(shown);
            return;
        }
        match get_param(&params, "toggle") {
            Some("all") => binder.all = !binder.all,
            Some(name) => {
                if let (false, Some(filter)) = (binder.all, known_filter(name)) {
                    match binder.filters.iter().position(|ticked| *ticked == filter) {
                        Some(at) => {
                            binder.filters.remove(at);
                        }
                        None => binder.filters.push(filter),
                    }
                }
            }
            None => {}
        }
        match get_param(&params, "searching") {
            Some("open") => {
                binder.searching = true;
                binder.search.clear();
            }
            Some("close") => {
                binder.searching = false;
                binder.search.clear();
            }
            _ => {}
        }
        if let (true, Some(text)) = (binder.searching, get_param(&params, "search")) {
            binder.search = text.trim().to_string();
        }
        binder.shown = 0;
    });
    String::new()
}

// ── GET /api/card/panel ────────────────────────────────────────────

/// Handle GET /api/card/panel?card={slug}&copy={what follows the # of the
/// page's address}
///
/// Returns one card's detail panel: its title, the rows of its type, its
/// damage tracker if it fights. An engine-owned view; see `game::card_panel`.
/// `copy` says which copy of the card in play the tracker is of, where the
/// player has more than one (`game::copies`).
pub fn handle_panel(query: &str) -> String {
    let params = crate::routes::util::parse_query(query);
    let copy = crate::routes::util::get_param(&params, "copy").unwrap_or("");
    match crate::routes::util::get_param(&params, "card") {
        Some(slug) if !slug.is_empty() => crate::game::card_panel::render_card_panel_shown(slug, copy),
        _ => r#"<span class="text-kip-red">Missing card parameter</span>"#.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_shows_the_damage_of_the_copy_the_address_asks_for() {
        use crate::game::{copies, player_doc};
        player_doc::init_player_doc();
        let brox = crate::catalog::CARDS.iter().find(|card| card.slug == "brox_the_defiant").unwrap();
        copies::add(brox);
        player_doc::toggle_slot("brox_the_defiant~2", 1);
        let marked = r#"aria-pressed="true""#;

        let first = handle_panel("?card=brox_the_defiant");
        assert!(!first.contains(marked));
        assert!(first.contains(r#"data-engine-body="card=brox_the_defiant&slot=1""#));

        let second = handle_panel("?card=brox_the_defiant&copy=2");
        assert_eq!(second.matches(marked).count(), 1);
        assert!(second.contains(r#"data-engine-body="card=brox_the_defiant~2&slot=1""#));
        assert!(second.contains(r#"data-engine-body="card=brox_the_defiant~2&action=wasted""#), "{}", second);

        // A copy there is not, or what is not a number: the first.
        for other in ["3", "", "x"] {
            let html = handle_panel(&format!("?card=brox_the_defiant&copy={}", other));
            assert!(!html.contains(marked) && !html.contains("brox_the_defiant~"), "{}", other);
        }
        assert!(!player_doc::has_card_state("brox_the_defiant~3"), "drawing makes no copy");
        player_doc::init_player_doc();
    }

    /// The slugs of the tiles in some grid markup, in order.
    fn tiles(html: &str) -> Vec<String> {
        html.split(r#"<div id="tile-"#)
            .skip(1)
            .map(|rest| rest[..rest.find('"').unwrap()].to_string())
            .collect()
    }

    fn shown_cards() -> Vec<&'static Card> {
        CARDS.iter().filter(|c| !c.hidden).collect()
    }

    const MORE: &str = r#"<div data-engine-post="/api/cards" data-engine-body="shown="#;

    #[test]
    fn a_fresh_binder_shows_the_first_batch_of_every_card() {
        reset();
        // Two columns, three rows.
        let html = handle("?columns=2");
        let expected: Vec<&str> = shown_cards().iter().take(6).map(|c| c.slug).collect();
        assert_eq!(tiles(&html), expected);
        assert_eq!(html.matches("<a href=").count(), 6);
        // And asks for the next batch when its end is reached.
        assert!(html.ends_with(&format!(
            r#"{}12" data-engine-seen class="min-h-[16rem] md:min-h-[20rem]" data-scroll-load="true"></div>"#,
            MORE
        )));
        reset();
    }

    #[test]
    fn a_batch_is_three_rows_of_however_many_columns_the_page_has() {
        reset();
        assert_eq!(tiles(&handle("?columns=5")).len(), 15);
        assert_eq!(tiles(&handle("?columns=1")).len(), 3);
        // Not said, or nonsense: four columns.
        assert_eq!(tiles(&handle("")).len(), 12);
        assert_eq!(tiles(&handle("?columns=0")).len(), 12);
        assert_eq!(tiles(&handle("?columns=many")).len(), 12);
        // However wide, no more than all the cards.
        assert_eq!(tiles(&handle("?columns=500")).len(), shown_cards().len());
        reset();
    }

    #[test]
    fn more_adds_a_batch_after_the_tiles_already_there() {
        reset();
        let first = handle("?columns=2");
        handle_post("shown=12");
        let second = handle("?columns=2");
        assert_eq!(tiles(&second).len(), 12);
        assert_eq!(tiles(&second)[..6], tiles(&first)[..]);
        assert!(second.contains(&format!(r#"{}18""#, MORE)));
        // The first six tiles are rendered exactly as they were.
        let end_of_first = first.find(MORE).unwrap();
        assert!(second.starts_with(&first[..end_of_first]));
        reset();
    }

    #[test]
    fn asking_for_more_twice_adds_it_once() {
        reset();
        handle_post("shown=12");
        handle_post("shown=12");
        assert_eq!(tiles(&handle("?columns=2")).len(), 12);
        // Nor does a late request for fewer take any away.
        handle_post("shown=6");
        assert_eq!(tiles(&handle("?columns=2")).len(), 12);
        reset();
    }

    #[test]
    fn every_card_is_reached_once_and_then_there_is_no_marker() {
        reset();
        let all = shown_cards();
        let mut html = handle("?columns=2");
        let mut rounds = 0;
        while let Some(at) = html.find(MORE) {
            let rest = &html[at + MORE.len()..];
            let shown = &rest[..rest.find('"').unwrap()];
            handle_post(&format!("shown={}", shown));
            html = handle("?columns=2");
            rounds += 1;
            assert!(rounds < 100, "the marker never goes away");
        }
        let slugs: Vec<&str> = all.iter().map(|c| c.slug).collect();
        assert_eq!(tiles(&html), slugs);
        assert!(!html.contains("data-engine-seen"));
        // Hidden cards are not in the binder.
        assert!(!slugs.contains(&"fourohfour") && !slugs.contains(&"404"));
        reset();
    }

    #[test]
    fn a_tile_is_kept_by_the_page_and_can_be_told_from_the_others() {
        reset();
        let html = handle("?columns=500");
        for card in shown_cards() {
            assert_eq!(
                html.matches(&format!(r#"<div id="tile-{}" data-engine-keep "#, card.slug)).count(),
                1,
                "{}",
                card.slug
            );
        }
        reset();
    }

    #[test]
    fn tiles_fade_in_one_after_another_within_their_batch() {
        reset();
        handle_post("shown=12");
        let html = handle("?columns=2");
        let delays: Vec<&str> = html
            .split("animation-delay:")
            .skip(1)
            .map(|rest| &rest[..rest.find("ms").unwrap()])
            .collect();
        // The first batch staggers all the way; a later one is capped.
        assert_eq!(delays, ["0", "60", "120", "180", "240", "300", "0", "60", "120", "180", "180", "180"]);
        reset();
    }

    #[test]
    fn filters_show_the_cards_matching_any_of_them() {
        reset();
        handle_post("toggle=all"); // "Show All" off
        handle_post("toggle=Sabotage");
        let html = handle("?columns=500");
        let shown = tiles(&html);
        assert!(!shown.is_empty());
        for slug in &shown {
            let card = CARDS.iter().find(|c| c.slug == *slug).unwrap();
            assert_eq!(card.layout, "Sabotage", "{}", slug);
        }
        handle_post("toggle=Trap");
        let both = tiles(&handle("?columns=500")).len();
        assert!(both > shown.len());
        assert!(both < shown_cards().len());
        // Unticking one leaves the other.
        handle_post("toggle=Trap");
        assert_eq!(tiles(&handle("?columns=500")), shown);
        reset();
    }

    #[test]
    fn every_habitat_in_the_menu_finds_its_cards_and_no_card_has_another() {
        for card in CARDS.iter() {
            if let Some(habitat) = card.habitat {
                assert!(HABITATS.contains(&habitat), "{}: habitat {:?} is not in the menu", card.slug, habitat);
            }
        }
        for habitat in HABITATS {
            reset();
            handle_post("toggle=all");
            let toggle = format!("toggle={}", habitat.replace(' ', "%20"));
            let menu = handle("?menu=habitats");
            assert!(menu.contains(&format!(r#"data-engine-body="{}""#, toggle)), "{}", habitat);
            handle_post(&toggle);
            let shown = tiles(&handle("?columns=500"));
            assert!(!shown.is_empty(), "no card of habitat {}", habitat);
            for slug in shown {
                assert_eq!(CARDS.iter().find(|c| c.slug == slug).unwrap().habitat, Some(habitat), "{}", slug);
            }
        }
        reset();
    }

    #[test]
    fn a_filter_can_be_a_type_an_archetype_a_motivation_or_a_habitat() {
        for (filter, field) in [("Species", "layout"), ("Brutal", "archetype"), ("Service", "motivation"), ("Mountain", "habitat")] {
            reset();
            handle_post("toggle=all");
            handle_post(&format!("toggle={}", filter));
            let shown = tiles(&handle("?columns=500"));
            assert!(!shown.is_empty(), "no card with {} {}", field, filter);
            assert!(shown.len() < shown_cards().len(), "{}", filter);
        }
        // "Other" is a card of no particular type.
        reset();
        handle_post("toggle=all");
        handle_post("toggle=card");
        for slug in tiles(&handle("?columns=500")) {
            assert_eq!(CARDS.iter().find(|c| c.slug == slug).unwrap().layout, "card");
        }
        reset();
    }

    #[test]
    fn with_show_all_off_and_no_filter_ticked_nothing_is_shown() {
        reset();
        handle_post("toggle=all");
        assert_eq!(handle("?columns=2"), "");
        handle_post("toggle=all");
        assert_eq!(tiles(&handle("?columns=2")).len(), 6);
        reset();
    }

    #[test]
    fn filters_cannot_be_changed_while_show_all_is_ticked_and_keep_their_ticks() {
        reset();
        handle_post("toggle=Sabotage"); // "Show All" is on: ignored
        handle_post("toggle=all");
        assert_eq!(handle("?columns=2"), "");
        handle_post("toggle=Sabotage");
        let sabotage = tiles(&handle("?columns=500"));
        // "Show All" on again: every card, and the tick is kept for later.
        handle_post("toggle=all");
        assert_eq!(tiles(&handle("?columns=500")).len(), shown_cards().len());
        assert!(handle("?menu=variations").contains(r#"data-engine-body="toggle=Sabotage" checked disabled>"#));
        handle_post("toggle=all");
        assert_eq!(tiles(&handle("?columns=500")), sabotage);
        reset();
    }

    #[test]
    fn a_filter_the_menu_does_not_have_is_ignored() {
        reset();
        handle_post("toggle=all");
        for name in ["Dragon", "sabotage", "", "\"><script>"] {
            handle_post(&format!("toggle={}", name));
        }
        assert_eq!(handle("?columns=2"), "");
        assert!(!handle("?menu=variations").contains(" checked"));
        reset();
    }

    // ── The menu ───────────────────────────────────────────────────

    #[test]
    fn the_menu_opens_with_show_all_ticked_and_says_how_many_cards_there_are() {
        reset();
        assert_eq!(
            handle("?menu=all"),
            format!(
                r#"<div><label><input type="checkbox" class="{}" data-engine-post="/api/cards" data-engine-body="toggle=all" checked>Show All - <strong>{}</strong></label></div>"#,
                BOX_CLASS,
                shown_cards().len()
            )
        );
        handle_post("toggle=all");
        assert!(!handle("?menu=all").contains(" checked"));
        reset();
    }

    #[test]
    fn each_group_lists_its_filters_in_order() {
        reset();
        let labels = |part: &str| -> Vec<String> {
            handle(&format!("?menu={}", part))
                .split("</label>")
                .filter(|piece| piece.contains("<input"))
                .map(|piece| piece[piece.rfind('>').unwrap() + 1..].to_string())
                .collect()
        };
        assert_eq!(
            labels("variations"),
            ["Character", "Species", "TerrainFeature", "Trap", "Sabotage", "PersonalEffect", "Item", "Other"]
        );
        assert_eq!(labels("soultypes"), ARCHETYPES);
        assert_eq!(labels("motivations"), MOTIVATIONS);
        assert_eq!(labels("habitats"), HABITATS);
        // "Other" stands for a card whose type is `card`.
        assert!(handle("?menu=variations").contains(r#"data-engine-body="toggle=card" disabled>Other</label>"#));
        assert_eq!(handle("?menu=nonsense"), "");
        reset();
    }

    #[test]
    fn a_filter_box_is_disabled_while_show_all_is_ticked_and_ticked_when_chosen() {
        reset();
        // In the tests a disabled box is one whose tag ends ` disabled>`; the
        // word alone is in every box's class list.
        let boxes = |part: &str, ending: &str| handle(&format!("?menu={}", part)).matches(ending).count();
        assert_eq!(boxes("soultypes", " disabled>"), 15);
        assert_eq!(boxes("soultypes", " checked"), 0);
        handle_post("toggle=all");
        assert_eq!(boxes("soultypes", " disabled>"), 0);
        handle_post("toggle=Brutal");
        handle_post("toggle=Magic");
        assert_eq!(boxes("soultypes", " checked>"), 2);
        assert!(handle("?menu=soultypes").contains(r#"data-engine-body="toggle=Brutal" checked>Brutal</label>"#));
        handle_post("toggle=Brutal");
        assert_eq!(boxes("soultypes", " checked>"), 1);
        reset();
    }

    #[test]
    fn the_menu_has_nothing_for_alpine_or_htmx_and_no_ids() {
        reset();
        for part in ["all", "variations", "soultypes", "motivations", "habitats"] {
            let html = handle(&format!("?menu={}", part));
            for forbidden in ["x-data", "@click", ":disabled", "hx-", "htmx", " id=", "onclick"] {
                assert!(!html.contains(forbidden), "{} in the menu's {}", forbidden, part);
            }
        }
    }

    // ── Search ─────────────────────────────────────────────────────

    #[test]
    fn an_open_search_shows_nothing_until_something_is_typed() {
        reset();
        handle_post("searching=open");
        assert_eq!(handle("?columns=2"), "");
        handle_post("search=");
        assert_eq!(handle("?columns=2"), "");
        handle_post("search=%20%20");
        assert_eq!(handle("?columns=2"), "");
        reset();
    }

    #[test]
    fn a_search_shows_the_cards_matching_what_is_typed_as_it_is_typed() {
        reset();
        handle_post("searching=open");
        handle_post("search=o");
        let one_letter = tiles(&handle("?columns=500")).len();
        handle_post("search=ot");
        let two_letters = tiles(&handle("?columns=500")).len();
        handle_post("search=otter");
        assert_eq!(tiles(&handle("?columns=500")), ["frost_tipped_arctic_otter"]);
        assert!(one_letter >= two_letters && two_letters >= 1);
        // Capitals and the space around it do not matter.
        handle_post("search=%20OTTER%20");
        assert_eq!(tiles(&handle("?columns=500")), ["frost_tipped_arctic_otter"]);
        reset();
    }

    #[test]
    fn a_search_looks_through_every_card_whatever_the_menu_says() {
        reset();
        handle_post("toggle=all");
        handle_post("toggle=Sabotage"); // the otter is no Sabotage card
        handle_post("searching=open");
        handle_post("search=otter");
        assert_eq!(tiles(&handle("?columns=500")), ["frost_tipped_arctic_otter"]);
        // The menu is as it was left, and can still be changed.
        assert!(handle("?menu=variations").contains(r#"data-engine-body="toggle=Sabotage" checked>"#));
        reset();
    }

    #[test]
    fn closing_the_search_gives_back_what_the_menu_says() {
        reset();
        handle_post("toggle=all");
        handle_post("toggle=Sabotage");
        let sabotage = tiles(&handle("?columns=500"));
        handle_post("searching=open");
        handle_post("search=otter");
        handle_post("searching=close");
        assert_eq!(tiles(&handle("?columns=500")), sabotage);
        // Opened again, nothing is typed in it.
        handle_post("searching=open");
        assert_eq!(handle("?columns=2"), "");
        reset();
    }

    /// The cards shown for what is typed in an open search, in order.
    fn search_for(typed: &str) -> Vec<String> {
        reset();
        handle_post("searching=open");
        handle_post(&format!("search={}", typed.replace(' ', "%20").replace('"', "%22")));
        let shown = tiles(&handle("?columns=500"));
        reset();
        shown
    }

    #[test]
    fn a_search_finds_whole_words_before_parts_of_words_as_the_rules_search_does() {
        // "ice" is a tag of three cards, and inside "Artificer": a whole word
        // somewhere, so not the inside of one.
        assert_eq!(search_for("ice"), ["arctechnic_wonderer", "freezing_of_the_heart", "frost_tipped_arctic_otter"]);
        // "tech" is Sboi's tag; the Wonderer only has it inside "Arctechnic".
        assert_eq!(search_for("tech"), ["sboi_threat_plus_plus"]);
        // A word still being typed: the start of a word...
        assert_eq!(search_for("arctech"), ["arctechnic_wonderer"]);
        // ...and "cat" starts "Cats" and "Catch", so not the "cat" in "Location".
        assert_eq!(search_for("cat"), ["enchantress_of_cats", "to_catch_a_spirit"]);
        // Only where nothing has it as a word or the start of one: anywhere.
        assert_eq!(search_for("chnic"), ["arctechnic_wonderer"]);
    }

    #[test]
    fn a_search_puts_the_cards_with_it_in_their_title_first() {
        assert_eq!(
            search_for("dragon"),
            [
                "pyrostegia_dragon", // in its title
                "hidden_portal_of_lower_dreadmont_cave",
                "oshliath_and_osileth",
                "sboi_threat_plus_plus",
                "timebattle",
                "ushered_through_sabina_emporium",
            ]
        );
    }

    #[test]
    fn a_search_of_several_words_finds_them_in_any_order_and_leaves_small_words_out() {
        // Together as typed: the title says "Sboi: Threat++", the address
        // "sboi_threat_plus_plus".
        assert_eq!(search_for("sboi threat"), ["sboi_threat_plus_plus"]);
        // In another order, or one a tag and one in the title.
        assert_eq!(search_for("threat sboi"), ["sboi_threat_plus_plus"]);
        assert_eq!(search_for("fire dragon"), ["pyrostegia_dragon", "sboi_threat_plus_plus"]);
        assert_eq!(search_for("the otter"), ["frost_tipped_arctic_otter"]);
        // Each as a whole word: "tech" is not in "Arctechnic".
        assert_eq!(search_for("tech city"), ["sboi_threat_plus_plus"]);
        // Quotes around it change nothing.
        assert_eq!(search_for("\"otter\""), ["frost_tipped_arctic_otter"]);
        // What no card has, nor anything spelled like it, finds nothing.
        assert!(search_for("unicorn").is_empty());
        assert!(search_for("fire unicorn").is_empty());
        assert!(search_for("\"\"").is_empty());
    }

    #[test]
    fn where_nothing_is_found_as_typed_a_word_is_taken_as_the_closest_by_spelling() {
        assert_eq!(search_for("xboi"), ["sboi_threat_plus_plus"]);
        assert_eq!(search_for("Milela"), ["mihela_cleanser_of_fields"]);
        assert_eq!(search_for("pirostegia"), ["pyrostegia_dragon"]);
        // As the word it is taken for would: every dragon, the title first.
        assert_eq!(search_for("dargon"), search_for("dragon"));
        assert_eq!(search_for("dargon").len(), 6);
        // Only the words no card has: "brox" stays, "defient" is "defiant";
        // "tiped" is "tipped", not Brox's "ripped".
        assert_eq!(search_for("brox defient"), ["brox_the_defiant"]);
        assert_eq!(search_for("frost tiped otter"), ["frost_tipped_arctic_otter"]);
        assert_eq!(search_for("fire dargon"), ["pyrostegia_dragon", "sboi_threat_plus_plus"]);
        // Not where something is found as typed: "drag" is a word being typed.
        assert_eq!(search_for("drag"), search_for("dragon"));
        // Nor for what nothing is spelled like.
        for nothing in ["pizza", "qwerty", "banana", "zzz"] {
            assert!(search_for(nothing).is_empty(), "{}", nothing);
        }
    }

    #[test]
    fn a_letter_that_arrives_after_the_search_has_closed_changes_nothing() {
        reset();
        handle_post("searching=open");
        handle_post("searching=close");
        handle_post("search=otter");
        assert_eq!(tiles(&handle("?columns=500")).len(), shown_cards().len());
        reset();
    }

    #[test]
    fn changing_what_is_shown_starts_from_the_top() {
        reset();
        handle_post("shown=24");
        assert_eq!(tiles(&handle("?columns=2")).len(), 24);
        handle_post("toggle=all");
        handle_post("toggle=all");
        assert_eq!(tiles(&handle("?columns=2")).len(), 6);
        handle_post("shown=24");
        handle_post("searching=open");
        handle_post("searching=close");
        assert_eq!(tiles(&handle("?columns=2")).len(), 6);
        reset();
    }

    #[test]
    fn a_change_of_filter_renders_the_tiles_that_stay_exactly_as_before() {
        reset();
        let all = handle("?columns=500");
        handle_post("toggle=all");
        handle_post("toggle=Sabotage");
        let some = handle("?columns=500");
        for slug in tiles(&some) {
            let tile = |html: &str| {
                let start = html.find(&format!(r#"<div id="tile-{}""#, slug)).unwrap();
                let rest = &html[start..];
                // Up to the tile's link closing; what follows is its own closing div.
                rest[..rest.find("</a>").unwrap()].to_string()
            };
            // The same but for where it falls in its batch (the fade-in delay).
            let strip = |t: String| {
                let at = t.find("animation-delay:").unwrap();
                let end = at + t[at..].find("ms").unwrap();
                format!("{}{}", &t[..at], &t[end..])
            };
            assert_eq!(strip(tile(&some)), strip(tile(&all)), "{}", slug);
        }
        reset();
    }
}
