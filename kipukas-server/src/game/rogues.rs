//! Rogue souls on the map: where each one a player has put down stands, and
//! its movement, one stand at a time (the rules book, Rogue Species).
//!
//! - **The map** is `maps/main_play_map.txt`, read when the engine is
//!   compiled: each stand with the stands its paths lead to. A plain number is
//!   a base camp stand, a number and a letter a movement stand in that
//!   territory.
//! - **Putting a rogue down:** the player names it and the base camp they put
//!   it in, as the souls they play enter at one of their base camps.
//! - **A stand of movement** takes one of the paths from where the rogue
//!   stands, each as likely as any other: the paths are equal sections of the
//!   span from 0 to 1, and a random number in that span picks the section it
//!   lands in. Doubling back is a path like any other. (At the table the same
//!   is done with a die: number the paths and roll again on a number with no
//!   path.)
//! - **How far it goes is the player's to know**, as it is for their own
//!   souls: its Movement Range, and whether it met souls on the way. The tool
//!   moves it one stand a tap.
//!
//! The rogues are kept in the player's own document (`player_doc`, "rogues"),
//! so they outlast a page change; New Game clears them. In a room each player
//! keeps their own. Whether the form for a new rogue is open, and why the last
//! one was refused, is this page's alone.

use std::cell::RefCell;
use std::sync::OnceLock;

use crate::game::player_doc;
use crate::game::turns::{FIELD_CLASS, LABEL_CLASS};
use crate::routes::util::escape_html;

/// The main play map, as its file says it.
const MAIN_PLAY_MAP: &str = include_str!("../../maps/main_play_map.txt");

/// The longest name a rogue is given; more is cut off.
const NAME_LIMIT: usize = 40;

/// A rogue soul on the map.
#[derive(Debug, Clone, PartialEq)]
pub struct Rogue {
    pub id: String,
    pub name: String,
    /// The stand it is on: "4" (a base camp) or "4a".
    pub spot: String,
}

/// A map's stands, each with the stands its paths lead to, in the file's
/// order.
#[derive(Debug)]
pub struct Map {
    stands: Vec<(String, Vec<String>)>,
}

impl Map {
    /// Read a map written one stand a line, `4a(10,3a,4)`. Lines starting
    /// with `#` and blank lines are skipped.
    pub fn parse(text: &str) -> Result<Map, String> {
        let mut stands: Vec<(String, Vec<String>)> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = || format!("line {}: {:?} is not a stand and its paths, like 4a(10,3a,4)", n + 1, line);
            let (stand, rest) = line.split_once('(').ok_or_else(bad)?;
            let inside = rest.strip_suffix(')').ok_or_else(bad)?;
            let stand = stand.trim().to_string();
            let links: Vec<String> = inside.split(',').map(|s| s.trim().to_string()).collect();
            if !is_stand_name(&stand) || links.iter().any(|link| !is_stand_name(link)) {
                return Err(bad());
            }
            if stands.iter().any(|(s, _)| *s == stand) {
                return Err(format!("line {}: stand {} has a line already", n + 1, stand));
            }
            stands.push((stand, links));
        }
        if stands.is_empty() {
            return Err("the map has no stands".to_string());
        }
        Ok(Map { stands })
    }

    /// The stands the paths from `stand` lead to, if it is on the map.
    pub fn links(&self, stand: &str) -> Option<&[String]> {
        self.stands.iter().find(|(s, _)| s == stand).map(|(_, links)| links.as_slice())
    }

    /// Whether `stand` is a base camp stand of this map.
    pub fn is_base_camp(&self, stand: &str) -> bool {
        stand.bytes().all(|b| b.is_ascii_digit()) && self.links(stand).is_some()
    }

    /// The map's base camps, smallest first.
    pub fn base_camps(&self) -> Vec<u32> {
        let mut camps: Vec<u32> =
            self.stands.iter().filter(|(s, _)| self.is_base_camp(s)).filter_map(|(s, _)| s.parse().ok()).collect();
        camps.sort_unstable();
        camps
    }

    /// The stand one step from `stand`, given a number `r` from 0 up to (not
    /// including) 1: the paths are equal sections of that span, in the map's
    /// order, and the section `r` lands in is the path taken. `None` for a
    /// stand that is not on the map or has no path.
    pub fn step(&self, stand: &str, r: f64) -> Option<String> {
        let links = self.links(stand)?;
        if links.is_empty() {
            return None;
        }
        let section = ((r.clamp(0.0, 1.0) * links.len() as f64) as usize).min(links.len() - 1);
        Some(links[section].clone())
    }

    /// What is wrong with the map as a map to walk: a path listed from one
    /// end only, a stand named that has no line, or a stand that cannot be
    /// reached from the first.
    pub fn faults(&self) -> Vec<String> {
        let mut faults = Vec::new();
        for (stand, links) in &self.stands {
            for link in links {
                match self.links(link) {
                    None => faults.push(format!("{} leads to {}, which has no line", stand, link)),
                    Some(back) if !back.contains(stand) => {
                        faults.push(format!("{} leads to {}, but {} does not lead back", stand, link, link))
                    }
                    _ => {}
                }
            }
        }
        let mut seen = vec![self.stands[0].0.clone()];
        let mut todo = seen.clone();
        while let Some(stand) = todo.pop() {
            for link in self.links(&stand).unwrap_or(&[]) {
                if self.links(link).is_some() && !seen.contains(link) {
                    seen.push(link.clone());
                    todo.push(link.clone());
                }
            }
        }
        for (stand, _) in &self.stands {
            if !seen.contains(stand) {
                faults.push(format!("{} cannot be reached from {}", stand, self.stands[0].0));
            }
        }
        faults
    }

    /// How the map's base camps are said: "1 to 10" when they run without a
    /// gap, else each of them.
    fn base_camps_said(&self) -> String {
        let camps = self.base_camps();
        match (camps.first(), camps.last()) {
            (Some(first), Some(last)) if (*last - *first) as usize + 1 == camps.len() && camps.len() > 1 => {
                format!("{} to {}", first, last)
            }
            _ => camps.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", "),
        }
    }
}

/// A stand's name: digits, then a letter or none.
fn is_stand_name(name: &str) -> bool {
    let digits = name.trim_end_matches(|c: char| c.is_ascii_lowercase());
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && name.len() - digits.len() <= 1
}

/// The main play map.
pub fn map() -> &'static Map {
    static MAP: OnceLock<Map> = OnceLock::new();
    MAP.get_or_init(|| Map::parse(MAIN_PLAY_MAP).expect("maps/main_play_map.txt is a map"))
}

// ── The tool ───────────────────────────────────────────────────────

/// What the tool shows besides the rogues: whether the form for a new one is
/// open, and why the last one was refused.
#[derive(Default)]
struct Tool {
    adding: bool,
    refused: Option<String>,
}

thread_local! {
    static TOOL: RefCell<Tool> = RefCell::new(Tool::default());
}

/// "(+) Add Rogue": open the form for a new rogue, or close it.
pub fn toggle_form() {
    TOOL.with(|tool| {
        let mut tool = tool.borrow_mut();
        tool.adding = !tool.adding;
        tool.refused = None;
    });
}

/// Put a rogue down in a base camp. Refused, with the reason shown in the
/// form, for no name or a base camp the map does not have.
pub fn add(name: &str, camp: &str) {
    let name: String = name.trim().chars().take(NAME_LIMIT).collect();
    let camp = camp.trim();
    let refused = if name.is_empty() {
        Some("Give the rogue a name.".to_string())
    } else if !map().is_base_camp(camp) {
        Some(format!("No base camp {} on this map. Its base camps are {}.", camp, map().base_camps_said()))
    } else {
        None
    };
    if refused.is_none() {
        let id = format!("{:012x}", fastrand::u64(..) & 0xFFFF_FFFF_FFFF);
        player_doc::add_rogue(&Rogue { id, name, spot: camp.to_string() });
    }
    TOOL.with(|tool| {
        let mut tool = tool.borrow_mut();
        tool.adding = refused.is_some();
        tool.refused = refused;
    });
}

/// "Move 1 stand": the rogue of this id takes one path from where it stands.
pub fn move_one(id: &str) {
    move_one_with(id, fastrand::f64());
}

/// [`move_one`] with the random number given.
fn move_one_with(id: &str, r: f64) {
    if let Some(rogue) = player_doc::get_rogues().into_iter().find(|rogue| rogue.id == id) {
        if let Some(next) = map().step(&rogue.spot, r) {
            player_doc::move_rogue(id, &next);
        }
    }
}

/// "X": the rogue of this id is taken off the map.
pub fn remove(id: &str) {
    player_doc::remove_rogue(id);
}

/// New Game: every rogue goes, and the form closes.
pub fn clear() {
    player_doc::clear_rogues();
    TOOL.with(|tool| *tool.borrow_mut() = Tool::default());
}

/// The tool: "(+) Add Rogue", its form, and a line for each rogue with where
/// it stands, "Move 1 stand" and "X".
pub fn render_tool() -> String {
    let (adding, refused) = TOOL.with(|tool| {
        let tool = tool.borrow();
        (tool.adding, tool.refused.clone())
    });
    let rogues = player_doc::get_rogues();
    let camps = map().base_camps();
    let mut html = String::with_capacity(2048);

    html.push_str(r#"<div class="p-3 grid grid-cols-1 gap-2 text-kip-drk-sienna">"#);
    html.push_str(&format!(
        r#"<button type="button" aria-expanded="{}" data-engine-post="/api/game/rogues" data-engine-body="action=form" class="bg-kip-red hover:bg-emerald-600 text-amber-50 font-bold py-2 px-4 rounded text-sm">(+) Add Rogue</button>"#,
        adding
    ));

    // The form is always in the markup and hidden while it is closed, so
    // opening it does not move what is below it out from under a finger
    // more than it must. It sits in an element of its own because a class
    // that sets `display` would outweigh `hidden` on the form itself.
    html.push_str(&format!(r#"<div{}>"#, if adding { "" } else { " hidden" }));
    html.push_str(
        r#"<form class="grid grid-cols-1 gap-2" data-engine-post="/api/game/rogues" data-engine-body="action=add">"#,
    );
    html.push_str(&format!(
        r#"<label class="{}">Name<input type="text" name="name" maxlength="{}" autocomplete="off" required class="{} mt-1 font-normal"></label>"#,
        LABEL_CLASS, NAME_LIMIT, FIELD_CLASS
    ));
    html.push_str(&format!(
        r#"<label class="{}">Starting base camp<input type="number" inputmode="numeric" pattern="[0-9]*" name="camp" min="{}" max="{}" required class="{} mt-1 font-normal"></label>"#,
        LABEL_CLASS,
        camps.first().copied().unwrap_or(1),
        camps.last().copied().unwrap_or(1),
        FIELD_CLASS
    ));
    html.push_str(
        r#"<button type="submit" class="bg-amber-100 hover:bg-amber-200 text-kip-drk-goldenrod font-bold py-2 px-4 rounded text-sm">Enter</button>"#,
    );
    html.push_str(r#"</form>"#);
    if let Some(why) = refused {
        html.push_str(&format!(r#"<p role="alert" class="mt-2 text-xs text-kip-red">{}</p>"#, escape_html(&why)));
    }
    html.push_str(r#"</div>"#);

    if !rogues.is_empty() {
        html.push_str(r#"<ul class="grid grid-cols-1 gap-2" aria-label="Rogues on the map">"#);
        for rogue in &rogues {
            let name = escape_html(&rogue.name);
            html.push_str(r#"<li class="flex items-center gap-2 rounded-lg bg-amber-100/70 px-2 py-1">"#);
            html.push_str(&format!(
                r#"<span class="min-w-0 flex-1 text-sm break-words"><strong>{}</strong> <span class="whitespace-nowrap">at <strong class="text-kip-red">{}</strong></span></span>"#,
                name,
                escape_html(&rogue.spot)
            ));
            html.push_str(&format!(
                r#"<button type="button" aria-label="Move {name} 1 stand" data-engine-post="/api/game/rogues" data-engine-body="action=move&id={id}" class="shrink-0 bg-amber-50 hover:bg-amber-200 text-kip-drk-goldenrod font-bold py-1 px-2 rounded text-xs whitespace-nowrap">Move 1 stand</button>"#,
                name = name,
                id = escape_html(&rogue.id)
            ));
            html.push_str(&format!(
                r#"<button type="button" aria-label="Remove {name}" data-engine-post="/api/game/rogues" data-engine-body="action=remove&id={id}" class="shrink-0 px-1 text-xs opacity-60 hover:opacity-100 cursor-pointer">&#x2715;</button>"#,
                name = name,
                id = escape_html(&rogue.id)
            ));
            html.push_str(r#"</li>"#);
        }
        html.push_str(r#"</ul>"#);
    }

    html.push_str(r#"</div>"#);
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        player_doc::init_player_doc();
        TOOL.with(|tool| *tool.borrow_mut() = Tool::default());
    }

    #[test]
    fn the_main_play_map_is_whole_and_every_path_runs_both_ways() {
        let map = map();
        assert_eq!(map.faults(), Vec::<String>::new());
        assert_eq!(map.base_camps(), (1..=10).collect::<Vec<u32>>());
        assert_eq!(map.links("4"), Some(&["4a", "3", "5", "5a", "6"].map(String::from)[..]));
        assert_eq!(map.links("9"), Some(&["8a".to_string()][..]));
        assert!(map.is_base_camp("10") && !map.is_base_camp("4a") && !map.is_base_camp("11"));
    }

    #[test]
    fn the_faults_of_a_map_are_found() {
        assert!(Map::parse("1(2)\n2()\n").is_err(), "an empty bracket is not a path");
        // As the first draft of the main play map had it: 7's line without
        // the way back to 6.
        let draft = Map::parse("1(2,6)\n2(1)\n6(1,7)\n7(8)\n8(7)\n").unwrap();
        assert_eq!(draft.faults(), vec!["6 leads to 7, but 7 does not lead back".to_string()]);
        let island = Map::parse("1(2)\n2(1)\n3(4)\n4(3)\n").unwrap();
        assert_eq!(
            island.faults(),
            vec!["3 cannot be reached from 1".to_string(), "4 cannot be reached from 1".to_string()]
        );
        assert!(Map::parse("4a(10,,3a,4)").is_err(), "a slot left empty is refused");
        assert!(Map::parse("1(2)\n1(3)").is_err(), "a stand written twice is refused");
        assert!(Map::parse("4ab(1)").is_err());
    }

    #[test]
    fn a_step_takes_each_path_for_an_equal_share_of_the_numbers() {
        let map = map();
        // 4 has five paths: each takes a fifth of the span from 0 to 1.
        let taken: Vec<String> = [0.0, 0.19, 0.2, 0.39, 0.4, 0.6, 0.8, 0.999_999].iter().map(|r| map.step("4", *r).unwrap()).collect();
        assert_eq!(taken, ["4a", "4a", "3", "3", "5", "5a", "6", "6"].map(String::from));
        // A dead end leads back the one way it came.
        assert_eq!(map.step("9", 0.7).as_deref(), Some("8a"));
        assert_eq!(map.step("11", 0.5), None);

        // With random numbers, every path of 2 comes up, about as often.
        let mut counts = std::collections::BTreeMap::new();
        for _ in 0..8_000 {
            *counts.entry(map.step("2", fastrand::f64()).unwrap()).or_insert(0) += 1;
        }
        assert_eq!(counts.keys().cloned().collect::<Vec<_>>(), ["1", "1a", "2a", "2b"].map(String::from));
        assert!(counts.values().all(|n| (1_700..2_300).contains(n)), "{:?}", counts);
    }

    #[test]
    fn a_rogue_is_put_in_a_base_camp_moves_a_stand_a_tap_and_is_taken_off() {
        reset();
        assert!(!render_tool().contains("<ul"), "no rogues, no list");
        toggle_form();
        assert!(render_tool().contains(r#"aria-expanded="true""#));

        add("  Sboi  ", "4");
        let rogues = player_doc::get_rogues();
        assert_eq!(rogues.len(), 1);
        assert_eq!((rogues[0].name.as_str(), rogues[0].spot.as_str()), ("Sboi", "4"));
        let html = render_tool();
        assert!(html.contains(r#"aria-expanded="false""#) && html.contains("<div hidden>"), "the form closes");
        assert!(
            html.contains(r#"<strong>Sboi</strong> <span class="whitespace-nowrap">at <strong class="text-kip-red">4</strong></span>"#),
            "{}",
            html
        );

        let id = rogues[0].id.clone();
        move_one_with(&id, 0.5); // the third of 4's five paths
        assert_eq!(player_doc::get_rogues()[0].spot, "5");
        move_one_with(&id, 0.0); // 5(5a,4): the first path
        assert_eq!(player_doc::get_rogues()[0].spot, "5a");
        move_one_with(&id, 0.4); // 5a(4,5,6): doubling back to 5 is a path like any other
        assert_eq!(player_doc::get_rogues()[0].spot, "5");

        add("Gray Wolf", "9");
        assert_eq!(player_doc::get_rogues().iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Sboi", "Gray Wolf"]);
        remove(&id);
        let left = player_doc::get_rogues();
        assert_eq!((left.len(), left[0].name.as_str(), left[0].spot.as_str()), (1, "Gray Wolf", "9"));
        move_one("no such rogue");
        remove("no such rogue");
        assert_eq!(player_doc::get_rogues(), left);
    }

    #[test]
    fn a_rogue_with_no_name_or_no_such_base_camp_is_refused_and_the_form_says_why() {
        reset();
        toggle_form();
        add("   ", "3");
        let html = render_tool();
        assert!(player_doc::get_rogues().is_empty());
        assert!(html.contains("Give the rogue a name.") && html.contains(r#"aria-expanded="true""#));
        add("Sboi", "4a");
        assert!(render_tool().contains("No base camp 4a on this map. Its base camps are 1 to 10."));
        add("Sboi", "11");
        assert!(player_doc::get_rogues().is_empty());
        // Opening the form again forgets the reason.
        toggle_form();
        toggle_form();
        assert!(!render_tool().contains("role=\"alert\""));
    }

    #[test]
    fn what_the_player_typed_is_escaped_and_a_long_name_is_cut() {
        reset();
        add("<b>Bad</b> & \"quoted\"", "1");
        let html = render_tool();
        assert!(html.contains("&lt;b&gt;Bad&lt;/b&gt; &amp; &quot;quoted&quot;"));
        assert!(!html.contains("<b>Bad"));
        add(&"x".repeat(80), "2");
        assert_eq!(player_doc::get_rogues()[1].name.chars().count(), NAME_LIMIT);
        add("Brox", "<script>");
        assert!(render_tool().contains("No base camp &lt;script&gt; on this map"));
    }

    #[test]
    fn the_rogues_outlast_a_page_change_and_new_game_clears_them() {
        reset();
        add("Sboi", "4");
        let stored = player_doc::encode_full_state();
        player_doc::init_player_doc();
        assert!(player_doc::get_rogues().is_empty());
        player_doc::restore_from_state(&stored).unwrap();
        assert_eq!(player_doc::get_rogues()[0].name, "Sboi");
        toggle_form();
        clear();
        assert!(player_doc::get_rogues().is_empty());
        assert!(render_tool().contains(r#"aria-expanded="false""#));
    }
}
