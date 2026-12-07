//! The room in the engine: what happens when this player enters one,
//! returns to it and leaves it, and `/api/room/fists`, fists combat.
//!
//! Shared state (timers, fists combat) lives in the room document, which the
//! two players sync through the WebSocket relay; see `game::crdt` and `game::fists`.
//! Local game state (damage, turns) remains per-user. The connection itself
//! is `game::connection`; the room dialog and status pill are
//! `routes::room_status`.
//!
//! A route here that changes what a view elsewhere on the page shows asks
//! for that view to be drawn again (`page::redraw`): whose timers the turn
//! tracker lists depends on being in a room, for one.

use crate::catalog::CARDS;
use crate::clock;
use crate::game::control;
use crate::game::copies;
use crate::game::crdt;
use crate::game::damage;
use crate::game::fists;
use crate::game::handed;
use crate::game::player_doc;
use crate::game::room::{self, CombatRole, FistsChoice, FistsSubmission};
use crate::game::state::new_alarm_id;
use crate::page;
use crate::store;
use crate::routes::util::{escape_html, get_param, parse_form_body, parse_query};
use crate::typing;

/// A card of the catalog, by its name or by the key of one of its copies in
/// play (`game::copies`). Throughout this file a card the player fights
/// with is named by its key, so that the copy on the page is the one whose
/// keal means are offered and whose damage is marked.
fn find_card(key: &str) -> Option<&'static crate::catalog::Card> {
    let slug = copies::slug_of(key);
    CARDS.iter().find(|c| c.slug == slug)
}

// ── The room's life in the engine ──────────────────────────────────
//
// What happens here when this player enters a room, returns to it, learns
// who the opponent is, sees them come and go, and leaves. These are not
// routes: the room's connection calls them as the relay and the opponent
// report each of those things.

/// This player created a room (`creator`) or joined one: start its shared
/// state. `player` is this player's id in the room.
///
/// The player's own timers are copied into the room's document, so that they
/// become shared. Both players do this, and a timer both of them hold (after
/// an earlier session each keeps a copy) merges into one by its id.
pub fn enter(code: &str, name: &str, player: &str, creator: bool) {
    room::with_room_mut(|r| {
        r.room_code = code.to_uppercase();
        r.room_name = name.to_string();
        r.connected = false;
        r.creator = creator;
        r.player_id = player_id_or_new(player);
        r.peer_id.clear();
        r.fists.reset();
        r.choice = FistsChoice::default();
    });
    crdt::init_doc();
    crdt::seed_from_local();
    // This tab now holds the room, and the next handover writes it down.
    store::claim_room();
    // The turn tracker now lists the room's timers.
    page::redraw("/api/game/turns");
}

/// Put this player back in a room after a page load, from what was stored:
/// the room, who they and the opponent are in it, and its document (url-safe
/// base64, empty if none was stored).
///
/// Unlike `enter` this is not the start of a session: it never seeds the
/// room document from the player's own timers and never resets combat. It
/// restores the room document exactly as it was stored, so the first drawing
/// on the new page already shows shared state: timers and the round in
/// progress. The opponent is marked absent until the relay reports them.
pub fn resume(
    code: &str,
    name: &str,
    player: &str,
    peer: &str,
    creator: bool,
    state: &str,
) -> Result<(), String> {
    if code.is_empty() {
        return Err("missing room code".to_string());
    }

    room::with_room_mut(|r| {
        r.room_code = code.to_uppercase();
        r.room_name = name.to_string();
        r.connected = false;
        r.creator = creator;
        r.player_id = player_id_or_new(player);
        r.peer_id = if fists::is_valid_player_id(peer) {
            peer.to_string()
        } else {
            String::new()
        };
    });

    crdt::init_doc();
    let restored = crdt::restore_from_state(state);

    // A finished round may be waiting to be applied (the page was left before
    // it could be). The opponent learns of it on the next sync handshake.
    settle_fists();
    sync_fists_view();
    // And a copy of a card the opponent handed over may be waiting to be taken.
    take_handed();

    restored
}

/// This player's id for the room. One is always supplied; a random one is
/// used if it is missing or malformed, so two players can never share an id.
fn player_id_or_new(player: &str) -> String {
    if fists::is_valid_player_id(player) {
        player.to_string()
    } else {
        new_alarm_id()
    }
}

/// Record the opponent's id (from the relay, or from their hello). Only that
/// player's entries then count as the opponent's submissions.
pub fn set_peer(id: &str) {
    if fists::is_valid_player_id(id) {
        room::with_room_mut(|r| r.peer_id = id.to_string());
    }
    sync_fists_view();
    // Whose entries count as the opponent's has changed, and with it what
    // the fists dialog shows.
    page::redraw("/api/room/fists");
}

/// The opponent is in the room and can be reached.
pub fn peer_arrived() {
    room::with_room_mut(|r| r.connected = true);
    page::redraw("/api/game/turns");
    // A copy of the page's card can be handed to them now.
    page::redraw("/api/card/copies");
}

/// The opponent cannot be reached (a page change, a locked phone, or our own
/// connection is down). The room is kept: they, or we, will be back.
pub fn peer_gone() {
    room::with_room_mut(|r| r.connected = false);
    // Nobody is there to be handed a copy of the page's card.
    page::redraw("/api/card/copies");
}

/// Leave the room: back to playing alone.
pub fn leave() {
    // The room's timers are copied back to the player's own before the room
    // is forgotten, so they are still there when playing alone.
    crdt::export_to_local();
    forget();
}

/// Forget the room and leave the player's own timers as they are. For a
/// device whose game has just given way to the game of another of the
/// player's devices (`connection::game_taken`): the room it was in went
/// with the game it had, and the game it took has timers of its own.
pub fn forget() {
    room::reset_room();
    crdt::reset_doc();
    // The turn tracker goes back to listing the player's own timers.
    page::redraw("/api/game/turns");
    // And nobody is left to hand a copy of the page's card to.
    page::redraw("/api/card/copies");
}

/// Apply an update of the room document from the opponent (base64). It may
/// carry timers, combat, or both.
///
/// What follows from it is queued for the page (see `crate::page`): the
/// views that show the room's state are drawn again, and so are the card
/// panels if the update delivered a lost round, to show the damage.
pub fn apply_peer_update(update: &str) -> Result<(), String> {
    crdt::apply_update(update)?;

    // Keep the player's own timers in step with what the opponent changed,
    // the same as this player's own changes do. If the session ends without
    // a clean leave, this player's own timers are still current.
    crdt::export_to_local();

    // The update may have delivered the outcome of a round, or a copy of a
    // card the opponent has handed over. Applying either is recorded in the
    // room document, and that is sent back.
    crdt::queue_for_peer(crdt::capture_update(|| {
        let settled = settle_fists();
        let took = take_handed();
        settled || took
    }));
    sync_fists_view();

    page::redraw("/api/game/turns");
    page::redraw("/api/room/fists");
    // A copy this player handed over may have been taken.
    page::redraw("/api/card/copies");
    Ok(())
}

// ── A copy of a card handed to the other player ────────────────────
//
// A soul can change sides in play. Its copy leaves this player's cards as
// it is and arrives among the opponent's (`game::copies`); the room's
// document carries it (`game::handed`), so it is taken once, and is there
// for an opponent who was away for a moment.

/// Whether a copy can be handed over now: the opponent is in the room to
/// take it.
pub fn can_hand_over() -> bool {
    room::in_room() && room::with_room(|r| r.connected && !r.peer_id.is_empty())
}

/// Hand the copy of a card kept under `key` to the opponent: it is taken
/// out of play here, as it is, and is on its way to them. Whether it was.
pub fn hand_over(key: &str) -> bool {
    if !can_hand_over() || !copies::in_play(key) {
        return false;
    }
    let Some(card) = find_card(key) else {
        return false;
    };
    let Some(state) = copies::hand_out(card, copies::split(key).1) else {
        return false;
    };
    let (me, peer) = player_ids();
    let given = handed::Given { from: me, to: peer, card: card.slug.to_string(), copy: (&state).into() };
    let id = new_alarm_id();
    crdt::queue_for_peer(crdt::capture_update(|| {
        crdt::with_doc(|doc| handed::give(doc, &id, &given));
        true
    }));
    true
}

/// The views that show a card's copies.
fn redraw_copies() {
    page::redraw("/api/card/panel");
    page::redraw("/api/card/copies");
    page::redraw("/api/room/fists");
}

/// Take every copy the opponent has handed over and this player has not
/// taken yet: each comes into play here as it was there, a guest. Returns
/// whether the room document changed (so the caller knows there is an
/// update for the opponent).
fn take_handed() -> bool {
    let (me, _) = player_ids();
    let coming = crdt::with_doc(|doc| handed::for_me(doc, &me));
    for (id, given) in &coming {
        // What names no card that fights, or finds no room among this
        // player's copies, is taken all the same: it is not left to be
        // looked at again and again.
        if let Some(card) = CARDS.iter().find(|card| card.slug == given.card) {
            copies::arrive(card, &given.copy.arriving());
        }
        crdt::with_doc(|doc| handed::take(doc, id));
    }
    if !coming.is_empty() {
        redraw_copies();
    }
    !coming.is_empty()
}

/// Have back every copy this player handed over that was never taken.
/// Called when nobody is left to take it: this player leaves the room, or
/// the opponent has left it for good.
pub fn reclaim_handed() {
    let (me, _) = player_ids();
    let out = crdt::with_doc(|doc| handed::from_me(doc, &me));
    for (id, given) in &out {
        if let Some(card) = CARDS.iter().find(|card| card.slug == given.card) {
            copies::arrive(card, &given.copy.returning());
        }
        crdt::queue_for_peer(crdt::capture_update(|| {
            crdt::with_doc(|doc| handed::withdraw(doc, id));
            true
        }));
    }
    if !out.is_empty() {
        redraw_copies();
    }
}

/// How many copies of this card this player has handed over that the
/// opponent has not taken yet.
pub fn on_their_way(slug: &str) -> usize {
    if !room::in_room() {
        return 0;
    }
    let (me, _) = player_ids();
    crdt::with_doc(|doc| handed::from_me(doc, &me)).iter().filter(|(_, given)| given.card == slug).count()
}

// ── Fists combat ───────────────────────────────────────────────────
//
// Combat state lives in the room document (see `game::fists`). The fists
// dialog is an engine-owned view of it (Pattern 13 in CONTRIBUTING.md): the
// GET route draws this player's side of the round, and every control in the
// dialog posts to the same route.
//
// A post that changes the room document queues the change for the opponent
// (`crdt::queue_for_peer`). When the opponent's change arrives, the engine
// asks for the dialog to be drawn again (`apply_peer_update`). The page takes
// no part in either.

fn player_ids() -> (String, String) {
    room::with_room(|r| (r.player_id.clone(), r.peer_id.clone()))
}

/// Recompute this player's view of combat from the room document, and cache
/// the round's submissions in RoomState for the result renderers.
fn sync_fists_view() -> fists::View {
    let (me, peer) = player_ids();
    let view = crdt::with_doc(|doc| fists::view(doc, &me, &peer));
    room::with_room_mut(|r| r.fists = view.combat.clone());
    view
}

/// Apply every finished round this player has not applied yet: if this
/// player defended and lost, mark the damage on their card.
///
/// Each round is applied once. The `settled` flag is written to the room
/// document, so a reload, a reconnect, or the opponent reporting the same
/// result again cannot apply it a second time.
///
/// Returns whether the room document changed (so the caller knows there is
/// an update for the opponent).
fn settle_fists() -> bool {
    let (me, peer) = player_ids();
    let pending = crdt::with_doc(|doc| fists::unsettled(doc, &me, &peer));
    let changed = !pending.is_empty();
    for p in pending {
        let marked = apply_outcome(&p);
        if marked {
            // The card's panel, which shows its damage, is a view of its
            // own elsewhere on the page.
            page::redraw("/api/card/panel");
        }
        crdt::with_doc(|doc| fists::mark_settled(doc, p.round, &me, marked));
    }
    changed
}

/// Apply one finished round to this player's own card. Returns whether
/// anything was marked.
fn apply_outcome(p: &fists::Pending) -> bool {
    // Only the defender's card takes damage, and only if the attacker won.
    // A disputed result applies nothing.
    if p.outcome != fists::Outcome::AttackerWon || p.mine.role() != Some(CombatRole::Defending) {
        return false;
    }
    if p.mine.card().is_empty() {
        return false;
    }
    // The copy of the card this player fought with.
    let card = copies::key(p.mine.card(), p.mine.copy());
    if !copies::in_play(&card) {
        // It was taken out of play since. There is nothing to mark.
        return false;
    }
    if p.final_blows {
        // Final Blows: the defender lost, so the card is wasted.
        damage::toggle_wasted(&card);
        true
    } else {
        auto_mark_damage(&card, p.mine.keal_idx())
    }
}

// ── GET /api/room/fists ────────────────────────────────────────────

/// The fists dialog's contents for the page's card: `?card=<slug>`, and
/// `&copy=<what follows the # of the page's address>` for which copy of it
/// the page shows, where the player has more than one in play.
pub fn handle_fists_get(query: &str) -> String {
    let params = parse_query(query);
    let slug = get_param(&params, "card").unwrap_or("");
    let key = copies::key(slug, copies::shown(slug, get_param(&params, "copy").unwrap_or("")));
    let slug = key.as_str();

    // Being in a room is enough. The opponent may be away for a moment (a
    // page change, a locked phone): a choice locked in meanwhile is in the
    // room document and reaches them when they are back.
    if !room::in_room() {
        return r#"<div class="p-4 text-kip-drk-sienna"><p class="text-sm text-kip-red">Not connected to a room. Use the fields above to create or join one.</p></div>"#.to_string();
    }

    render_fists_view(&sync_fists_view(), slug)
}

/// The dialog contents for the phase this player is in.
fn render_fists_view(view: &fists::View, slug: &str) -> String {
    match view.phase() {
        fists::Phase::Outcome => render_fists_outcome(view),
        fists::Phase::Result => render_fists_result(),
        fists::Phase::Waiting => {
            if view.combat.local_final_blows.is_some() {
                render_final_blows_waiting()
            } else {
                render_fists_waiting()
            }
        }
        fists::Phase::Form => render_fists_form(slug, view),
    }
}

/// This player's picks for a card: those noted for it, or none yet.
fn choice_for(slug: &str) -> FistsChoice {
    room::with_room(|r| {
        if r.choice.card == slug {
            r.choice.clone()
        } else {
            FistsChoice {
                card: slug.to_string(),
                ..FistsChoice::default()
            }
        }
    })
}

/// Forget this player's picks: the next form starts with nothing chosen.
fn clear_choice() {
    room::with_room_mut(|r| r.choice = FistsChoice::default());
}

/// The message area the forms end with: why locking in was refused, and
/// whether the opponent has locked in and is waiting.
fn fists_message(view: &fists::View, refusal: &str) -> String {
    let mut h = String::from(r#"<div class="mt-2 text-center">"#);
    if !refusal.is_empty() {
        h.push_str(&format!(r#"<p class="text-sm text-kip-red">{}</p>"#, refusal));
    }
    if view.remote_ready() {
        h.push_str(r#"<p class="text-sm text-emerald-600">&#x2713; Opponent has locked in their choice!</p>"#);
    }
    h.push_str("</div>");
    h
}

/// For each of a card's keal means, in order, whether every damage slot of
/// it is marked: such a keal means can no longer be fought with.
fn exhausted_keal_means(card: &crate::catalog::Card, key: &str) -> Vec<bool> {
    let mut slot_start: u8 = 1;
    card.keal_means
        .iter()
        .map(|km| {
            let slots = slot_start..slot_start + km.count;
            slot_start += km.count;
            km.count > 0 && slots.into_iter().all(|s| player_doc::get_slot(key, s))
        })
        .collect()
}

/// Whether a card can still fight with its keal means number `idx` (1-based).
fn keal_means_is_open(card: &crate::catalog::Card, key: &str, idx: u8) -> bool {
    idx >= 1 && exhausted_keal_means(card, key).get(idx as usize - 1) == Some(&false)
}

/// " (copy 2 of 3)" after a card's title, where the player has more than
/// one copy of it in play.
fn copy_label(key: &str) -> String {
    let (slug, copy) = copies::split(key);
    match copies::count(slug) {
        1 => String::new(),
        copies => format!(" (copy {} of {})", copy, copies),
    }
}

/// Check if ALL keal means groups on a card are fully exhausted (every damage slot checked).
fn all_keal_means_exhausted(slug: &str) -> bool {
    let card = match find_card(slug) {
        Some(c) => c,
        None => return false,
    };
    if card.keal_means.is_empty() {
        return false;
    }
    let total: u8 = card.keal_means.iter().map(|km| km.count).sum();
    if total == 0 {
        return false;
    }
    for slot in 1..=total {
        if !player_doc::get_slot(slug, slot) {
            return false;
        }
    }
    true
}

/// Render Final Blows section for a card whose keal means are all exhausted.
/// Shows the card's motivation, the die it rolls, and the button that states
/// Final Blows to the opponent.
fn render_final_blows(card: &crate::catalog::Card, key: &str, message: &str) -> String {
    let mut h = String::with_capacity(1024);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna">"#);
    h.push_str(&format!(
        r#"<p class="text-lg font-bold mb-2">Fists: {}{}</p>"#,
        card.title,
        copy_label(key)
    ));

    h.push_str(r#"<div class="bg-slate-50 border border-slate-300 rounded p-3 mb-3">"#);
    h.push_str(r#"<p class="text-sm font-bold text-center mb-2">&#x1F525; Final Blows</p>"#);
    h.push_str(r#"<p class="text-xs text-center mb-2 text-amber-600">All keal means are exhausted. This is the final combat.</p>"#);

    // Local card motivation
    h.push_str(r#"<div class="mb-2 text-xs">"#);
    h.push_str(r#"<p class="font-bold">Your Motivation</p>"#);
    if let Some(mot) = card.motivation {
        h.push_str(&format!(r#"<p>{}</p>"#, mot));
    } else {
        h.push_str(r#"<p class="text-slate-400">None</p>"#);
    }
    h.push_str(r#"</div>"#);

    // What this card rolls. A Final Blow is rolled with the cards' own dice,
    // as a KEAL means bout is, and the card that states it is the defender.
    h.push_str(r#"<div class="bg-amber-100 rounded p-2 text-center">"#);
    let rolls = die_for(card, CombatRole::Defending);
    if !rolls.is_empty() {
        h.push_str(r#"<p class="text-sm font-bold mb-1">You Roll</p>"#);
        h.push_str(&format!(
            r#"<p class="text-2xl font-bold text-kip-drk-sienna" data-rolls="final">{}</p>"#,
            rolls
        ));
    }
    h.push_str(r#"<p class="text-xs text-slate-500 mt-1">Core adaptations and motivations are compared to determine the final winner</p>"#);
    h.push_str(r#"</div>"#);

    h.push_str(r#"</div>"#); // close final-blows box

    // State Final Blows button
    h.push_str(&format!(
        r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=final&card={}" class="w-full bg-kip-red hover:bg-kip-drk-sienna text-amber-50 font-bold py-2 px-4 rounded text-sm">State Final Blows to Opponent</button>"#,
        key
    ));

    h.push_str(message);

    h.push_str(r#"</div>"#);
    h
}

/// Render the "waiting for opponent" state when Final Blows has been stated.
fn render_final_blows_waiting() -> String {
    let mut h = String::with_capacity(512);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna text-center">"#);
    h.push_str(r#"<p class="text-lg font-bold mb-2">Final Blows Stated!</p>"#);
    h.push_str(r#"<div class="animate-pulse text-kip-red text-2xl mb-2">&#9876;</div>"#);
    h.push_str(r#"<p class="text-sm">Waiting for opponent to submit...</p>"#);
    h.push_str(CANCEL_ROUND);
    h.push_str(r#"</div>"#);
    h
}

/// What both waiting views end with: a way to call the round off. (Closing
/// the dialog does not: the round carries on.) Nothing here asks whether the
/// opponent has submitted yet: when they do, their change arrives and the
/// dialog is drawn again.
const CANCEL_ROUND: &str = r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=reset" class="mt-4 text-xs underline text-slate-500 hover:text-kip-red cursor-pointer">Cancel round</button>"#;

/// The form a round starts with: a role and a keal means to pick, and a
/// button to lock them in.
///
/// A pick is posted to the engine like any other tap. The engine notes it
/// (`choose`) and the form is drawn again with it checked, so the form can
/// be drawn again whenever something changes, such as the opponent locking
/// in, and the picks are still there.
fn render_fists_form(slug: &str, view: &fists::View) -> String {
    let card = match find_card(slug) {
        Some(c) => c,
        None if slug.is_empty() => return render_fists_no_card(),
        None => {
            return format!(
                r#"<div class="p-4"><span class="text-kip-red">Card not found: {}</span></div>"#,
                escape_html(slug)
            );
        }
    };

    if card.keal_means.is_empty() {
        return r#"<div class="p-4 text-kip-drk-sienna"><p class="text-sm">This card has no keal means for combat.</p></div>"#.to_string();
    }

    let choice = choice_for(slug);
    let message = fists_message(view, &choice.refusal);

    // If all keal means are exhausted, show Final Blows instead of the normal form
    if all_keal_means_exhausted(slug) {
        return render_final_blows(card, slug, &message);
    }

    let mut h = String::with_capacity(2048);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna">"#);
    h.push_str(&format!(
        r#"<p class="text-lg font-bold mb-2">Fists: {}{}</p>"#,
        card.title,
        copy_label(slug)
    ));

    // Role selector
    h.push_str(r#"<p class="text-sm mb-2 font-bold">Your Role:</p>"#);
    h.push_str(r#"<div class="flex gap-2 mb-3">"#);
    for (value, label, role) in [
        ("attacking", "Attacking", CombatRole::Attacking),
        ("defending", "Defending", CombatRole::Defending),
    ] {
        h.push_str(&format!(
            r#"<label class="flex-1 text-center"><input type="radio" name="fists-role" value="{value}" class="mr-1 text-kip-red focus:ring-kip-red" data-engine-post="/api/room/fists" data-engine-body="action=choose&card={slug}&role={value}"{checked}>{label}</label>"#,
            slug = slug,
            checked = if choice.role == Some(role) { " checked" } else { "" },
        ));
    }
    h.push_str(r#"</div>"#);

    // Keal means selector — disable groups where all damage slots are checked
    h.push_str(r#"<p class="text-sm mb-2 font-bold">Select Keal Means:</p>"#);

    let exhausted = exhausted_keal_means(card, slug);
    for (place, km) in card.keal_means.iter().enumerate() {
        let idx = place as u8 + 1;
        let genetics_str = km.adaptations.join("-");
        if exhausted[place] {
            // Disabled: all checkboxes used up
            h.push_str(&format!(
                r#"<label class="block mb-1 text-sm opacity-40 line-through"><input type="radio" name="fists-keal" value="{}" class="mr-1" disabled><span class="font-bold">{}</span> <span class="text-xs">({})</span></label>"#,
                idx, km.name, genetics_str
            ));
        } else {
            h.push_str(&format!(
                r#"<label class="block mb-1 text-sm"><input type="radio" name="fists-keal" value="{idx}" class="mr-1 text-kip-red focus:ring-kip-red" data-engine-post="/api/room/fists" data-engine-body="action=choose&card={slug}&keal={idx}"{checked}><span class="text-kip-red font-bold">{name}</span> <span class="text-xs">({genetics_str})</span></label>"#,
                slug = slug,
                checked = if choice.keal_idx == Some(idx) { " checked" } else { "" },
                name = km.name,
            ));
        }
    }

    // Lock In button
    h.push_str(&format!(
        r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=lock&card={}" class="w-full bg-kip-red hover:bg-kip-drk-sienna text-amber-50 font-bold py-2 px-4 rounded mt-3 text-sm">Lock In Choice</button>"#,
        slug
    ));

    h.push_str(&message);

    h.push_str(r#"</div>"#);
    h
}

fn render_fists_no_card() -> String {
    r#"<div class="p-4 text-kip-drk-sienna"><p class="text-sm">Navigate to a Character or Species card page, then open the Fists tool to select your keal means for combat.</p></div>"#.to_string()
}

fn render_fists_waiting() -> String {
    let mut h = String::with_capacity(512);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna text-center">"#);
    h.push_str(r#"<p class="text-lg font-bold mb-2">Choice Locked In!</p>"#);
    h.push_str(r#"<div class="animate-pulse text-kip-red text-2xl mb-2">&#9876;</div>"#);
    h.push_str(r#"<p class="text-sm">Waiting for opponent...</p>"#);
    h.push_str(CANCEL_ROUND);
    h.push_str(r#"</div>"#);
    h
}

/// Render a friendly error when both players chose the same combat role.
fn render_role_conflict(role_name: &str) -> String {
    let mut h = String::with_capacity(512);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna text-center">"#);
    h.push_str(r#"<p class="text-2xl mb-2">&#x26A0;</p>"#);
    h.push_str(&format!(
        r#"<p class="text-lg font-bold mb-2 text-kip-red">Both players chose {}!</p>"#,
        role_name
    ));
    h.push_str(r#"<p class="text-sm mb-4">One player must be <strong>Attacking</strong> and the other <strong>Defending</strong>. Please try again with different roles.</p>"#);
    h.push_str(r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=reset" class="w-full bg-kip-red hover:bg-kip-drk-sienna text-amber-50 font-bold py-2 px-4 rounded text-sm">Try Again</button>"#);
    h.push_str(r#"</div>"#);
    h
}

// ── POST /api/room/fists ───────────────────────────────────────────

/// A tap in the fists dialog. Body:
///
///   - action=choose&card=<slug>&role=attacking|defending   pick a role
///   - action=choose&card=<slug>&keal=<n>                   pick a keal means
///   - action=lock&card=<slug>                              lock the picks in
///   - action=final&card=<slug>                             state Final Blows
///   - action=outcome&won=yes|no                            answer "Did you win?"
///   - action=reset          New Round, Try Again, Cancel round
///   - action=close          the dialog was closed
///
/// Returns nothing: the dialog is drawn again from the GET route.
pub fn handle_fists_post(body: &str) -> String {
    let params = parse_form_body(body);
    // `card` is the card's name, or the key of a further copy of it: the
    // copy the page shows. One that is of no copy in play asks for nothing.
    let card = get_param(&params, "card").unwrap_or("");
    if room::in_room() && (card.is_empty() || copies::in_play(card)) {
        match get_param(&params, "action").unwrap_or("") {
            "choose" => choose(card, get_param(&params, "role"), get_param(&params, "keal")),
            "lock" => lock_in(card),
            "final" => state_final_blows(card),
            "outcome" => answer_did_you_win(get_param(&params, "won").unwrap_or("")),
            "reset" => start_new_round(),
            "close" => close_dialog(),
            _ => {}
        }
    }
    String::new()
}

/// Note a pick made in the form. Nothing is shared: the opponent learns of a
/// choice when it is locked in.
fn choose(slug: &str, role: Option<&str>, keal: Option<&str>) {
    let Some(card) = find_card(slug) else {
        return;
    };
    let mut choice = choice_for(slug);
    choice.refusal.clear();
    match role {
        Some("attacking") => choice.role = Some(CombatRole::Attacking),
        Some("defending") => choice.role = Some(CombatRole::Defending),
        _ => {}
    }
    if let Some(idx) = keal.and_then(|k| k.parse::<u8>().ok()) {
        if keal_means_is_open(card, slug, idx) {
            choice.keal_idx = Some(idx);
        }
    }
    room::with_room_mut(|r| r.choice = choice);
}

/// The archetype this player has declared an affinity for, to go with what
/// they submit: the opponent's screen works the card's roll bonus out from
/// it, as this one does.
fn declared_affinity() -> Option<String> {
    player_doc::get_active_affinity().map(|(archetype, _)| archetype)
}

/// A Character or Species card used in combat grows more loyal, once a day,
/// while it is under this player's control (the owner, 2026-12-06): handling
/// a rogue in a bout, its card handed over for it included, builds none.
/// `key` is the copy fighting (`game::copies`).
fn count_loyalty(card: &crate::catalog::Card, key: &str) {
    let held = crate::game::control::of(card, key).map_or(true, |control| {
        matches!(
            control.standing,
            crate::game::control::Standing::Free | crate::game::control::Standing::Held
        )
    });
    if held && (card.layout == "Character" || card.layout == "Species") {
        let plays = || player_doc::get_loyalty(card.slug).map(|(plays, _)| plays);
        let before = plays();
        let _ = player_doc::increment_loyalty(card.slug, &clock::today());
        if plays() != before {
            // The card's panel shows its loyalty.
            page::redraw("/api/card/panel");
        }
    }
}

/// Lock in this player's picks for the round, or say what is still to pick.
fn lock_in(slug: &str) {
    let Some(card) = find_card(slug) else {
        return;
    };
    // Only the form locks in: a second tap that was on its way when the
    // first changed the screen asks for nothing.
    if sync_fists_view().phase() != fists::Phase::Form {
        return;
    }

    let mut choice = choice_for(slug);
    let keal_idx = choice.keal_idx.filter(|idx| keal_means_is_open(card, slug, *idx));
    let (Some(role), Some(keal_idx)) = (choice.role, keal_idx) else {
        choice.refusal = if choice.role.is_none() {
            "Please select Attacking or Defending."
        } else {
            "Please select a Keal Means."
        }
        .to_string();
        room::with_room_mut(|r| r.choice = choice);
        return;
    };

    count_loyalty(card, slug);

    let (me, peer) = player_ids();
    let submission = FistsSubmission {
        role,
        card: card.slug.to_string(),
        keal_idx,
        affinity: declared_affinity(),
        copy: copies::split(slug).1,
    };
    crdt::queue_for_peer(crdt::capture_update(|| {
        crdt::with_doc(|doc| fists::submit(doc, &me, &peer, submission));
        true
    }));
    clear_choice();
    sync_fists_view();
}

/// State Final Blows for a card whose keal means are all exhausted.
fn state_final_blows(slug: &str) {
    let Some(card) = find_card(slug) else {
        return;
    };
    if sync_fists_view().phase() != fists::Phase::Form || !all_keal_means_exhausted(slug) {
        return;
    }

    count_loyalty(card, slug);

    let (me, peer) = player_ids();
    let submission = room::FinalBlowsSubmission {
        card: card.slug.to_string(),
        affinity: declared_affinity(),
        copy: copies::split(slug).1,
    };
    crdt::queue_for_peer(crdt::capture_update(|| {
        crdt::with_doc(|doc| fists::final_blows(doc, &me, &peer, submission));
        true
    }));
    clear_choice();
    sync_fists_view();
}

/// Start a new round for both players: "New Round", "Try Again" and
/// "Cancel round".
fn start_new_round() {
    let (me, _) = player_ids();
    crdt::queue_for_peer(crdt::capture_update(|| {
        crdt::with_doc(|doc| fists::new_round(doc, &me))
    }));
    clear_choice();
    sync_fists_view();
}

/// The fists dialog was closed. A round in progress carries on untouched; a
/// finished round gives way to a new one so reopening shows a fresh form.
/// Picks that were not locked in are dropped.
fn close_dialog() {
    let (me, peer) = player_ids();
    crdt::queue_for_peer(crdt::capture_update(|| {
        crdt::with_doc(|doc| fists::close(doc, &me, &peer))
    }));
    clear_choice();
    sync_fists_view();
}

/// This player's answer to "Did you win?": `yes` or `no`.
///
/// The answer is recorded in the room document as `attacker_won`, which is
/// how the opponent learns of it. This player's side of the round is then
/// applied: if the attacker won and this player defended, the next unchecked
/// slot of the keal means used is marked on their card (see `settle_fists`).
fn answer_did_you_win(won: &str) {
    let view = sync_fists_view();
    // For Final Blows (no regular submission) the Final Blows card defends.
    let Some(local_role) = view.mine.as_ref().and_then(|e| e.role()) else {
        return;
    };
    let attacker_won = match (local_role, won) {
        (CombatRole::Attacking, "yes") => true,
        (CombatRole::Attacking, "no") => false,
        (CombatRole::Defending, "yes") => false,
        (CombatRole::Defending, "no") => true,
        _ => return,
    };

    let (me, _) = player_ids();
    crdt::queue_for_peer(crdt::capture_update(|| {
        let reported = crdt::with_doc(|doc| fists::report_outcome(doc, &me, attacker_won));
        let settled = settle_fists();
        reported || settled
    }));
    sync_fists_view();
}

/// The outcome screen for this player. Pure: applying the outcome (marking
/// damage) is done once by `settle_fists`, and this only reports what it did.
fn render_fists_outcome(view: &fists::View) -> String {
    let mine = view.mine.clone().unwrap_or_default();
    let local_role = mine.role().unwrap_or(CombatRole::Attacking);
    let is_final_blows = view.combat.is_final_blows();
    let local_card = mine.card();

    const NEW_ROUND: &str = r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=reset" class="w-full bg-emerald-600 hover:bg-emerald-700 text-amber-50 font-bold py-2 px-4 rounded text-sm">New Round</button>"#;

    let mut h = String::with_capacity(1024);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna text-center">"#);

    match view.outcome {
        Some(fists::Outcome::Disputed) => {
            h.push_str(r#"<p class="text-2xl mb-2">&#x1F914;</p>"#);
            h.push_str(r#"<p class="text-lg font-bold mb-2 text-amber-600">You and your opponent reported different results.</p>"#);
            h.push_str(r#"<p class="text-sm mb-3">Nothing was marked. Settle it at the table, mark any damage by hand, then start a new round.</p>"#);
            h.push_str(NEW_ROUND);
        }
        Some(fists::Outcome::AttackerWon) => {
            // Attacker won — defender lost
            if local_role == CombatRole::Defending {
                if is_final_blows && !local_card.is_empty() {
                    // Final Blows: defender lost → card is wasted
                    h.push_str(r#"<p class="text-2xl mb-2">&#x1F480;</p>"#);
                    h.push_str(r#"<p class="text-lg font-bold mb-2 text-kip-red">Yikes! Your card was wasted, remove it from the field.</p>"#);
                    h.push_str(r#"<p class="text-sm mb-3">The final blows indicator has been marked.</p>"#);
                } else {
                    // Regular combat: defender lost — damage was auto-marked
                    h.push_str(r#"<p class="text-2xl mb-2">&#x1F4A5;</p>"#);
                    h.push_str(r#"<p class="text-lg font-bold mb-2 text-kip-red">Ouch, let me mark that for you.</p>"#);
                    if mine.marked {
                        h.push_str(r#"<p class="text-sm mb-3">Damage has been recorded on your card.</p>"#);
                    } else {
                        h.push_str(r#"<p class="text-sm mb-3">All slots in that keal means are already marked.</p>"#);
                    }
                    h.push_str(NEW_ROUND);
                }
            } else if is_final_blows {
                // Final Blows: attacker won → opponent's card is wasted
                h.push_str(r#"<p class="text-2xl mb-2">&#x1F3C6;</p>"#);
                h.push_str(r#"<p class="text-lg font-bold mb-2 text-emerald-600">You clinched victory! Keep pushing.</p>"#);
            } else {
                // Regular combat: attacker won
                h.push_str(r#"<p class="text-2xl mb-2">&#x2694;</p>"#);
                h.push_str(r#"<p class="text-lg font-bold mb-2 text-emerald-600">Nice Play! Damage is now reflected on the opponent.</p>"#);
                h.push_str(NEW_ROUND);
            }
        }
        Some(fists::Outcome::DefenderWon) => {
            // Defender won — same messaging for both regular and Final Blows.
            if local_role == CombatRole::Defending {
                h.push_str(r#"<p class="text-2xl mb-2">&#x1F6E1;</p>"#);
                h.push_str(r#"<p class="text-lg font-bold mb-2 text-emerald-600">Great defense, keep it up!</p>"#);
            } else {
                h.push_str(r#"<p class="text-2xl mb-2">&#x1F614;</p>"#);
                h.push_str(r#"<p class="text-lg font-bold mb-2 text-amber-600">Too bad, try next turn!</p>"#);
            }
        }
        None => {}
    }

    h.push_str(r#"</div>"#);
    h
}

/// Find the next unchecked damage slot in a specific keal means group and toggle it.
/// Returns true if a slot was marked, false if all slots are already checked.
fn auto_mark_damage(card_slug: &str, keal_idx: u8) -> bool {
    let card = match find_card(card_slug) {
        Some(c) => c,
        None => return false,
    };

    if card.keal_means.is_empty() || keal_idx == 0 {
        return false;
    }

    // Compute the slot range for this keal means group
    let km_index = (keal_idx as usize).saturating_sub(1);
    let mut slot_start: u8 = 1;
    for (i, km) in card.keal_means.iter().enumerate() {
        if i == km_index {
            // Found the target group — find the first unchecked slot in range
            let slot_end = slot_start + km.count;
            let total: u8 = card.keal_means.iter().map(|k| k.count).sum();
            damage::ensure_card_state(card_slug, total);

            for slot in slot_start..slot_end {
                if !player_doc::get_slot(card_slug, slot) {
                    damage::toggle_slot(card_slug, slot);
                    return true;
                }
            }
            return false; // All slots in this group are already checked
        }
        slot_start += km.count;
    }

    false
}

// ── Result rendering ───────────────────────────────────────────────

/// What both result screens end with. Each player answers for themselves;
/// see `answer_did_you_win`.
const DID_YOU_WIN: &str = concat!(
    r#"<div class="mt-3 border-t border-slate-300 pt-3">"#,
    r#"<p class="text-sm font-bold text-center mb-2">Did you win?</p>"#,
    r#"<div class="flex gap-2">"#,
    r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=outcome&won=yes" class="flex-1 bg-emerald-600 hover:bg-emerald-700 text-amber-50 font-bold py-2 px-4 rounded text-sm">Yes!</button>"#,
    r#"<button type="button" data-engine-post="/api/room/fists" data-engine-body="action=outcome&won=no" class="flex-1 bg-kip-red hover:bg-kip-drk-sienna text-amber-50 font-bold py-2 px-4 rounded text-sm">No</button>"#,
    r#"</div>"#,
    r#"</div>"#,
);

fn render_fists_result() -> String {
    room::with_room(|r| {
        // Check if this is a Final Blows combat (one player has exhausted keal means)
        if r.fists.is_final_blows() {
            return render_final_blows_result();
        }

        // Check for same-role conflict first
        if let Some(conflict_role) = r.fists.has_role_conflict() {
            let role_name = match conflict_role {
                CombatRole::Attacking => "Attacking",
                CombatRole::Defending => "Defending",
            };
            return render_role_conflict(role_name);
        }

        let atk = match r.fists.attacker() {
            Some(a) => a,
            None => {
                return render_role_conflict("the same role");
            }
        };
        let def = match r.fists.defender() {
            Some(d) => d,
            None => {
                return render_role_conflict("the same role");
            }
        };

        let atk_card = find_card(&atk.card);
        let def_card = find_card(&def.card);

        if atk_card.is_none() || def_card.is_none() {
            return r#"<div class="p-4 text-kip-red">Error: Card not found in catalog.</div>"#
                .to_string();
        }

        let atk_card = atk_card.unwrap();
        let def_card = def_card.unwrap();

        // Get keal means adaptations
        let atk_km_idx = (atk.keal_idx as usize).saturating_sub(1);
        let def_km_idx = (def.keal_idx as usize).saturating_sub(1);

        let atk_km = atk_card.keal_means.get(atk_km_idx);
        let def_km = def_card.keal_means.get(def_km_idx);

        if atk_km.is_none() || def_km.is_none() {
            return r#"<div class="p-4 text-kip-red">Error: Invalid keal means index.</div>"#
                .to_string();
        }

        let atk_km = atk_km.unwrap();
        let def_km = def_km.unwrap();

        // Parse adaptations into Archetypes
        let atk_types: Vec<typing::Archetype> = atk_km
            .adaptations
            .iter()
            .filter_map(|g| typing::parse_archetype(g))
            .collect();
        let def_types: Vec<typing::Archetype> = def_km
            .adaptations
            .iter()
            .filter_map(|g| typing::parse_archetype(g))
            .collect();

        // Parse motivations
        let atk_motive = atk_card
            .motivation
            .and_then(|m| typing::parse_motive(m));
        let def_motive = def_card
            .motivation
            .and_then(|m| typing::parse_motive(m));

        // Compute matchup
        let result = typing::type_matchup(&atk_types, &def_types, atk_motive, def_motive);

        // What each player's declared affinity adds to the rolls made for
        // their card. Each declaration came with its player's submission,
        // so both screens work out the same.
        let bonus = (
            control::roll_bonus(atk_card, atk.affinity.as_deref()),
            control::roll_bonus(def_card, def.affinity.as_deref()),
        );

        // This player's own card is named by the copy that fought: its
        // damage is on this device. The opponent's is on theirs.
        let named = |sub: &FistsSubmission| match &r.fists.local {
            Some(local) if std::ptr::eq(local, sub) => copies::key(&sub.card, sub.copy),
            _ => sub.card.clone(),
        };

        // Build result HTML
        build_result_html(atk_card, &named(atk), atk_km, def_card, &named(def), def_km, &result, bonus)
    })
}

/// Render the Final Blows result: both cards with the dice they roll, what
/// their archetypal genes and motives add to the attacker's roll, and what the
/// motives do. It is drawn as a KEAL means result is, since it is rolled as one.
/// Uses local_card()/remote_card() helpers which correctly resolve the card slug
/// from either regular fists or final blows submissions on each side.
///
/// Determines attacker/defender based on submissions so that motivation modifiers
/// are computed identically on both clients (local/remote are perspective-relative).
fn render_final_blows_result() -> String {
    // Determine attacker and defender cards based on submission types.
    // The Final Blows player is always the defender.
    // (Each side's declared affinity goes with its card.)
    let ((atk_slug, atk_affinity), (def_slug, def_affinity)) = room::with_room(|r| {
        let local = (r.fists.local_card().unwrap_or_default().to_string(), r.fists.local_affinity().map(str::to_string));
        let remote =
            (r.fists.remote_card().unwrap_or_default().to_string(), r.fists.remote_affinity().map(str::to_string));
        if r.fists.local_final_blows.is_some() {
            // Local submitted Final Blows → local is defender, remote is attacker
            (remote, local)
        } else {
            // Remote submitted Final Blows → remote is defender, local is
            // attacker. (Both have Final Blows, rarely: the same convention.)
            (local, remote)
        }
    });

    let atk_card = find_card(&atk_slug);
    let def_card = find_card(&def_slug);

    if atk_card.is_none() || def_card.is_none() {
        return r#"<div class="p-4 text-kip-red">Error: Card not found in catalog.</div>"#.to_string();
    }

    let atk_card = atk_card.unwrap();
    let def_card = def_card.unwrap();

    // Parse motivations in attacker, defender order for correct modifier computation
    let atk_motive = atk_card.motivation.and_then(|m| typing::parse_motive(m));
    let def_motive = def_card.motivation.and_then(|m| typing::parse_motive(m));

    // What the motives do (no archetypes: the genes are counted below).
    let result = typing::type_matchup(&[], &[], atk_motive, def_motive);

    // What the two archetypal genes and the motives add to the attacker's roll
    let atk_genetic = atk_card.core_adaptation.and_then(|g| typing::parse_archetype(g));
    let def_genetic = def_card.core_adaptation.and_then(|g| typing::parse_archetype(g));
    let from_cards = typing::final_blow_modifier(atk_genetic, def_genetic, atk_motive, def_motive);

    // Affinity is a bonus to every roll made for a card, these too.
    let atk_bonus = control::roll_bonus(atk_card, atk_affinity.as_deref());
    let def_bonus = control::roll_bonus(def_card, def_affinity.as_deref());

    let mut h = String::with_capacity(2048);
    h.push_str(r#"<div class="p-4 text-kip-drk-sienna">"#);
    h.push_str(r#"<p class="text-xl font-bold text-center mb-4">&#x1F525; Final Blows &#x1F525;</p>"#);

    // Attacker card info
    h.push_str(r#"<div class="bg-red-50 rounded p-3 mb-2">"#);
    h.push_str(r#"<p class="font-bold text-kip-red text-sm">&#x2694; ATTACKER</p>"#);
    h.push_str(&format!(r#"<p class="font-bold">{}</p>"#, atk_card.title));
    if let Some(mot) = atk_card.motivation {
        h.push_str(&format!(r#"<p class="text-sm">Motivation: <strong>{}</strong></p>"#, mot));
    } else {
        h.push_str(r#"<p class="text-sm text-slate-400">No motivation</p>"#);
    }
    if let Some(gd) = atk_card.core_adaptation {
        h.push_str(&format!(r#"<p class="text-xs">Disposition: {}</p>"#, gd));
    }
    let rolls = die_for(atk_card, CombatRole::Attacking);
    if !rolls.is_empty() {
        h.push_str(&format!(r#"<p class="text-sm mt-1" data-rolls="attacker">Rolls: <strong>{}</strong></p>"#, rolls));
    }
    h.push_str(r#"</div>"#);

    // Defender card info
    h.push_str(r#"<div class="bg-blue-50 rounded p-3 mb-3">"#);
    h.push_str(r#"<p class="font-bold text-blue-600 text-sm">&#x1F6E1; DEFENDER</p>"#);
    h.push_str(&format!(r#"<p class="font-bold">{}</p>"#, def_card.title));
    if let Some(mot) = def_card.motivation {
        h.push_str(&format!(r#"<p class="text-sm">Motivation: <strong>{}</strong></p>"#, mot));
    } else {
        h.push_str(r#"<p class="text-sm text-slate-400">No motivation</p>"#);
    }
    if let Some(gd) = def_card.core_adaptation {
        h.push_str(&format!(r#"<p class="text-xs">Disposition: {}</p>"#, gd));
    }
    let rolls = die_for(def_card, CombatRole::Defending);
    if !rolls.is_empty() {
        h.push_str(&format!(r#"<p class="text-sm mt-1" data-rolls="defender">Rolls: <strong>{}</strong></p>"#, rolls));
    }
    h.push_str(r#"</div>"#);

    // One box, as a KEAL means result has: the attack die's modifier, the
    // defense die's beside it when the defender has an affinity for their
    // card, and under them what the motives do.
    h.push_str(r#"<div class="bg-amber-50 border-2 border-kip-drk-sienna rounded p-3 mb-3">"#);
    let mut notes = String::new();
    if let Some(parts) = final_blow_breakdown(atk_card, def_card) {
        notes.push_str(&format!(r#"<p class="text-xs text-slate-500">({})</p>"#, parts));
    }
    if atk_bonus > 0 {
        notes.push_str(&affinity_note("attacker", atk_bonus, atk_card));
    }
    let attack = die_modifier("Attack", "attack", from_cards + atk_bonus, &notes);
    if def_bonus > 0 {
        h.push_str(&format!(
            r#"<div class="text-center grid grid-cols-2 divide-x divide-slate-200">{}{}</div>"#,
            attack,
            die_modifier("Defense", "defense", def_bonus, &affinity_note("defender", def_bonus, def_card))
        ));
    } else {
        h.push_str(&format!(r#"<div class="text-center">{}</div>"#, attack));
    }
    h.push_str(&motive_effects(&result));
    h.push_str(r#"</div>"#); // close unified Final Blows info box

    // "Did you win?" outcome buttons
    h.push_str(DID_YOU_WIN);

    h.push_str(r#"</div>"#);
    h
}

/// The die a card rolls in a role: the one it always rolls, or, for a card
/// that rolls one die to attack and another to defend, the one for the role.
fn die_for(card: &crate::catalog::Card, role: CombatRole) -> &'static str {
    if !card.die.is_empty() {
        return card.die;
    }
    match role {
        CombatRole::Attacking => card.atk_die.unwrap_or(""),
        CombatRole::Defending => card.def_die.unwrap_or(""),
    }
}

/// A modifier as it is written: with its sign when it adds.
fn signed(amount: i32) -> String {
    format!("{}{}", if amount > 0 { "+" } else { "" }, amount)
}

/// The colour a modifier is drawn in: for the roll, against it, or neither.
fn modifier_colour(amount: i32) -> &'static str {
    match amount {
        more if more > 0 => "text-emerald-600",
        less if less < 0 => "text-kip-red",
        _ => "text-slate-600",
    }
}

/// One die's modifier: its name, the number, and the notes under it (what of
/// it is affinity, and for a Final Blow how the cards make it up).
fn die_modifier(name: &str, key: &str, amount: i32, notes: &str) -> String {
    format!(
        r#"<div><p class="text-sm font-bold">{} Die Modifier</p><p class="text-3xl font-bold {}" data-modifier="{}">{}</p>{}</div>"#,
        name,
        modifier_colour(amount),
        key,
        signed(amount),
        notes
    )
}

/// The note under a die's modifier that says what of it is affinity.
fn affinity_note(who: &str, bonus: i32, card: &crate::catalog::Card) -> String {
    format!(
        r#"<p class="text-xs text-amber-600 mt-1" data-affinity="{}">+{} from affinity ({})</p>"#,
        who,
        bonus,
        card.core_adaptation.unwrap_or_default()
    )
}

/// How a Final Blow's attack modifier comes about, in words: the two
/// archetypal genes' matchup, and the motives' when they interact
/// ("Brutal vs Angelic = +3, +10 motives interact"). Nothing when the cards
/// have neither.
fn final_blow_breakdown(atk_card: &crate::catalog::Card, def_card: &crate::catalog::Card) -> Option<String> {
    let gene = |card: &crate::catalog::Card| card.core_adaptation.and_then(typing::parse_archetype);
    let motive = |card: &crate::catalog::Card| card.motivation.and_then(typing::parse_motive);
    let mut parts: Vec<String> = Vec::new();
    if let (Some(atk), Some(def)) = (gene(atk_card), gene(def_card)) {
        parts.push(format!(
            "{} vs {} = {}",
            atk_card.core_adaptation.unwrap_or("?"),
            def_card.core_adaptation.unwrap_or("?"),
            signed(typing::final_blow_modifier(Some(atk), Some(def), None, None))
        ));
    }
    if typing::motives_interact(motive(atk_card), motive(def_card)) {
        parts.push("+10 motives interact".to_string());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

/// What the two motives do to a Final Blow (the rules' principal motive
/// effects), under their heading; nothing when neither motive has one.
fn motive_effects(result: &typing::MatchupResult) -> String {
    let lines = [(result.society_mod, "&#x2696;"), (result.self_mod, "&#x1F3C3;"), (result.set_mod, "&#x1F91D;")];
    if lines.iter().all(|(text, _)| text.is_none()) {
        return String::new();
    }
    let mut h = String::from(r#"<div class="border-t border-slate-200 mt-2 pt-2">"#);
    h.push_str(r#"<p class="text-sm font-bold text-center mb-1">Motivation Modifiers</p>"#);
    for (text, sign) in lines {
        if let Some(text) = text {
            h.push_str(&format!(
                r#"<p class="text-xs text-amber-700 font-bold mb-1">{} {}</p>"#,
                sign,
                text.trim_start_matches('\n')
            ));
        }
    }
    h.push_str(r#"</div>"#);
    h
}

fn build_result_html(
    atk_card: &crate::catalog::Card,
    atk_slug: &str,
    atk_km: &crate::catalog::KealMeans,
    def_card: &crate::catalog::Card,
    def_slug: &str,
    def_km: &crate::catalog::KealMeans,
    result: &typing::MatchupResult,
    // What affinity adds to the rolls made for the attacker's card, and for
    // the defender's.
    (atk_bonus, def_bonus): (i32, i32),
) -> String {
    let mut h = String::with_capacity(2048);

    h.push_str(r#"<div class="p-4 text-kip-drk-sienna">"#);
    h.push_str(r#"<p class="text-xl font-bold text-center mb-4">&#9876; Combat Result &#9876;</p>"#);

    // Attacker info
    h.push_str(r#"<div class="bg-red-50 rounded p-3 mb-2">"#);
    h.push_str(r#"<p class="font-bold text-kip-red text-sm">&#x2694; ATTACKER</p>"#);
    h.push_str(&format!(
        r#"<p class="font-bold">{}</p>"#,
        atk_card.title
    ));
    h.push_str(&format!(
        r#"<p class="text-sm">Keal: <strong class="text-kip-red">{}</strong></p>"#,
        atk_km.name
    ));
    h.push_str(&format!(
        r#"<p class="text-xs">Adaptations: {}</p>"#,
        atk_km.adaptations.join(", ")
    ));
    let rolls = die_for(atk_card, CombatRole::Attacking);
    if !rolls.is_empty() {
        h.push_str(&format!(r#"<p class="text-sm mt-1" data-rolls="attacker">Rolls: <strong>{}</strong></p>"#, rolls));
    }
    h.push_str(r#"</div>"#);

    // Defender info
    h.push_str(r#"<div class="bg-blue-50 rounded p-3 mb-3">"#);
    h.push_str(r#"<p class="font-bold text-blue-600 text-sm">&#x1F6E1; DEFENDER</p>"#);
    h.push_str(&format!(
        r#"<p class="font-bold">{}</p>"#,
        def_card.title
    ));
    h.push_str(&format!(
        r#"<p class="text-sm">Keal: <strong class="text-blue-600">{}</strong></p>"#,
        def_km.name
    ));
    h.push_str(&format!(
        r#"<p class="text-xs">Adaptations: {}</p>"#,
        def_km.adaptations.join(", ")
    ));
    let rolls = die_for(def_card, CombatRole::Defending);
    if !rolls.is_empty() {
        h.push_str(&format!(r#"<p class="text-sm mt-1" data-rolls="defender">Rolls: <strong>{}</strong></p>"#, rolls));
    }
    h.push_str(r#"</div>"#);

    // The attacker's roll: what the two keal means make of each other, and
    // the attacker's affinity for their card.
    let total_modifier = result.modifier + atk_bonus;

    let attack = die_modifier(
        "Attack",
        "attack",
        total_modifier,
        &(if atk_bonus > 0 { affinity_note("attacker", atk_bonus, atk_card) } else { String::new() }),
    );
    // The defender's roll has a modifier only when the defender has an
    // affinity for their card. The two then stand side by side, so that
    // the result is no taller for it.
    if def_bonus > 0 {
        h.push_str(&format!(
            concat!(
                r#"<div class="bg-amber-50 border-2 border-kip-drk-sienna rounded p-3 text-center mb-3 "#,
                r#"grid grid-cols-2 divide-x divide-slate-200">{}{}</div>"#,
            ),
            attack,
            die_modifier("Defense", "defense", def_bonus, &affinity_note("defender", def_bonus, def_card))
        ));
    } else {
        h.push_str(&format!(
            r#"<div class="bg-amber-50 border-2 border-kip-drk-sienna rounded p-3 text-center mb-3">{}</div>"#,
            attack
        ));
    }

    // Final Blows box — only shows when at least one player's keal means are exhausted
    let atk_exhausted = all_keal_means_exhausted(atk_slug);
    let def_exhausted = all_keal_means_exhausted(def_slug);
    if atk_exhausted || def_exhausted {
        let atk_genetic = atk_card.core_adaptation.and_then(|g| typing::parse_archetype(g));
        let def_genetic = def_card.core_adaptation.and_then(|g| typing::parse_archetype(g));
        let atk_motive = atk_card.motivation.and_then(|m| typing::parse_motive(m));
        let def_motive = def_card.motivation.and_then(|m| typing::parse_motive(m));
        let from_cards = typing::final_blow_modifier(atk_genetic, def_genetic, atk_motive, def_motive);

        h.push_str(r#"<div class="bg-slate-50 border border-slate-300 rounded p-3 mb-3">"#);
        h.push_str(r#"<p class="text-sm font-bold text-center mb-2">&#x1F525; Final Blows</p>"#);
        if atk_exhausted && def_exhausted {
            h.push_str(r#"<p class="text-xs text-center mb-2 text-amber-600">Both players' keal means are exhausted. Next round is the final combat.</p>"#);
        } else if def_exhausted {
            h.push_str(r#"<p class="text-xs text-center mb-2 text-amber-600">Defender's keal means are exhausted. Next round is the final combat.</p>"#);
        } else {
            h.push_str(r#"<p class="text-xs text-center mb-2 text-amber-600">Attacker's keal means are exhausted. Next round is the final combat.</p>"#);
        }

        // What the archetypal genes and the motives will add to the
        // attacker's roll (affinity comes on top, as above)
        h.push_str(&format!(
            r#"<p class="text-sm font-bold text-center">Attack Die Modifier: <span class="{}" data-modifier="final">{}</span></p>"#,
            modifier_colour(from_cards),
            signed(from_cards)
        ));
        if let Some(parts) = final_blow_breakdown(atk_card, def_card) {
            h.push_str(&format!(r#"<p class="text-xs text-center text-slate-500">({})</p>"#, parts));
        }

        // What the motives do (only in a Final Blow)
        h.push_str(&motive_effects(&typing::type_matchup(&[], &[], atk_motive, def_motive)));

        // The dice: the cards' own, as in a KEAL means bout.
        h.push_str(r#"<div class="border-t border-slate-200 mt-2 pt-2 text-center">"#);
        h.push_str(r#"<p class="text-sm font-bold">Each card rolls its own dice</p>"#);
        h.push_str(r#"</div>"#);

        h.push_str(r#"</div>"#);
    }

    // "Did you win?" outcome buttons
    h.push_str(DID_YOU_WIN);

    h.push_str(r#"</div>"#);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When the timers in these tests are made and changed, where the test
    /// does not care when.
    const NOW: f64 = 1_800_000_000_000.0;

    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;
    use yrs::updates::decoder::Decode;
    use yrs::{Doc, ReadTxn, Transact, Update};

    const ME: &str = "me";
    const THEM: &str = "them";
    const BROX: &str = "?card=brox_the_defiant";

    fn reset() {
        room::reset_room();
        crdt::reset_doc();
        crdt::take_outbox();
        page::reset();
        store::reset();
        crate::game::connection::reset();
        crate::game::player_doc::init_player_doc();
    }

    /// Put this player in a room as ME, with the opponent known as THEM.
    /// The opponent is not marked connected: none of the fists routes need
    /// them to be. Nothing is left queued for the page.
    fn enter_room() {
        enter("ABCD", "Test", ME, true);
        set_peer(THEM);
        handed_over();
    }

    /// What the engine has queued for the page since this was last asked:
    /// how many updates for the opponent, and the routes to draw again.
    fn handed_over() -> (usize, Vec<&'static str>) {
        (crdt::take_outbox().len(), page::take_redraws())
    }

    /// Act as the opponent's device: start from the room document as we have
    /// it, change it with `f`, and deliver the change the way the relay
    /// would, as a peer update.
    fn opponent(f: impl FnOnce(&Doc)) {
        let theirs = Doc::new();
        let ours = URL_SAFE_NO_PAD.decode(crdt::encode_full_state()).unwrap();
        theirs
            .transact_mut()
            .apply_update(Update::decode_v1(&ours).unwrap())
            .unwrap();
        let before = theirs.transact().state_vector();
        f(&theirs);
        let diff = theirs.transact().encode_diff_v1(&before);
        assert_eq!(apply_peer_update(&URL_SAFE_NO_PAD.encode(diff)), Ok(()));
    }

    /// A tap in the fists dialog on Brox's page, and what the dialog then
    /// shows: the page posts, then draws the view again.
    fn tap(body: &str) -> String {
        assert_eq!(handle_fists_post(body), "");
        handle_fists_get(BROX)
    }

    /// Pick a role and Brox's first keal means, and lock them in.
    fn lock_in_brox(role: &str) -> String {
        tap(&format!("action=choose&card=brox_the_defiant&role={}", role));
        tap("action=choose&card=brox_the_defiant&keal=1");
        tap("action=lock&card=brox_the_defiant")
    }

    /// The values of the radio buttons a drawing of the form shows checked.
    fn checked(html: &str) -> Vec<String> {
        html.split("<input")
            .skip(1)
            .filter_map(|rest| {
                let tag = rest.split('>').next()?;
                if !tag.ends_with(" checked") {
                    return None;
                }
                let value = tag.split("value=\"").nth(1)?.split('"').next()?;
                Some(value.to_string())
            })
            .collect()
    }

    /// Mark every damage slot of one of Brox's keal means (1-based).
    fn exhaust_brox_keal_means(idx: usize) {
        let card = find_card("brox_the_defiant").unwrap();
        let total: u8 = card.keal_means.iter().map(|k| k.count).sum();
        damage::ensure_card_state("brox_the_defiant", total);
        let before: u8 = card.keal_means[..idx - 1].iter().map(|k| k.count).sum();
        for slot in before + 1..=before + card.keal_means[idx - 1].count {
            damage::toggle_slot("brox_the_defiant", slot);
        }
    }

    fn their_attack(card: &str) -> FistsSubmission {
        FistsSubmission {
            role: CombatRole::Attacking,
            card: card.to_string(),
            keal_idx: 1,
            affinity: None,
            copy: 1,
        }
    }

    fn their_defence(card: &str) -> FistsSubmission {
        FistsSubmission {
            role: CombatRole::Defending,
            card: card.to_string(),
            keal_idx: 1,
            affinity: None,
            copy: 1,
        }
    }

    #[test]
    fn resume_restores_the_room_document_without_seeding() {
        reset();
        // A solo timer that must NOT be copied into the room on resume.
        crate::game::player_doc::add_alarm(NOW, 9, "solo", "red");

        // The room document as it was persisted on the previous page.
        crdt::init_doc();
        crdt::add_alarm(NOW, 4, "shared", "blue");
        let state = crdt::encode_full_state();
        crdt::reset_doc();

        assert_eq!(resume("abcd", "My Room", "", "", false, &state), Ok(()));

        assert!(room::in_room());
        assert!(!room::is_peer_connected());
        room::with_room(|r| {
            assert_eq!(r.room_code, "ABCD");
            assert_eq!(r.room_name, "My Room");
        });

        let shared = crdt::get_alarms();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].name, "shared");
        assert_eq!(shared[0].remaining, 4);

        // The solo timer was neither seeded into the room nor consumed.
        let local = crate::game::player_doc::get_alarms();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].name, "solo");

        crdt::reset_doc();
        reset();
    }

    #[test]
    fn resume_without_a_code_is_refused() {
        reset();
        assert!(resume("", "table", "", "", false, "").is_err());
        assert!(!room::in_room());
        reset();
    }

    #[test]
    fn applying_a_peer_update_mirrors_timers_to_the_player_doc() {
        reset();
        // Build an update as the peer would produce it.
        crdt::init_doc();
        let update = crdt::add_alarm(NOW, 6, "from peer", "green");
        crdt::reset_doc(); // our own doc starts empty

        assert!(crate::game::player_doc::get_alarms().is_empty());
        assert_eq!(apply_peer_update(&update), Ok(()));

        let local = crate::game::player_doc::get_alarms();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].name, "from peer");
        assert_eq!(local[0].remaining, 6);
        crdt::reset_doc();
        reset();
    }

    #[test]
    fn applying_a_peer_update_asks_for_the_rooms_views_to_be_drawn_again() {
        reset();
        enter_room();
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy"));
        });
        let (updates, redraw) = handed_over();
        assert_eq!(updates, 0, "nothing to send back");
        // The timers, the fists dialog, and the copies of the page's card:
        // one this player handed over may have been taken.
        assert_eq!(redraw, ["/api/game/turns", "/api/room/fists", "/api/card/copies"]);
        reset();
    }

    #[test]
    fn a_peer_update_that_cannot_be_read_is_an_error_and_asks_for_nothing() {
        reset();
        enter_room();
        assert!(apply_peer_update("not-an-update").is_err());
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn create_and_status() {
        reset();
        enter("abcd", "Test Room", ME, true);
        let state = room::with_room(|r| (r.room_code.clone(), r.room_name.clone()));
        assert_eq!(state.0, "ABCD");
        assert_eq!(state.1, "Test Room");
        reset();
    }

    #[test]
    fn join_stores_room_but_not_connected() {
        reset();
        enter("WXYZ", "Fun Room", ME, false);
        // Entering does not mark the opponent present; the relay reports them.
        room::with_room(|r| {
            assert!(!r.connected);
            assert!(!r.creator);
            assert_eq!(r.room_code, "WXYZ");
        });
        reset();
    }

    #[test]
    fn connected_post_sets_connected() {
        reset();
        enter("WXYZ", "Fun Room", ME, false);
        peer_arrived();
        room::with_room(|r| assert!(r.connected));
        peer_gone();
        room::with_room(|r| assert!(!r.connected));
        assert!(room::in_room(), "the room is kept while the opponent is away");
        reset();
    }

    #[test]
    fn entering_and_leaving_a_room_draws_the_turn_tracker_again() {
        reset();
        enter("ABCD", "Test", ME, true);
        assert_eq!(page::take_redraws(), ["/api/game/turns"]);
        // The opponent coming, and the room being left, also change whether
        // a copy of the page's card can be handed over.
        peer_arrived();
        assert_eq!(page::take_redraws(), ["/api/game/turns", "/api/card/copies"]);
        leave();
        assert_eq!(page::take_redraws(), ["/api/game/turns", "/api/card/copies"]);
        enter("WXYZ", "Other", ME, false);
        assert_eq!(page::take_redraws(), ["/api/game/turns"]);
        reset();
    }

    #[test]
    fn learning_who_the_opponent_is_draws_the_fists_dialog_again() {
        reset();
        enter("ABCD", "Test", ME, true);
        handed_over();
        set_peer(THEM);
        assert_eq!(page::take_redraws(), ["/api/room/fists"]);
        room::with_room(|r| assert_eq!(r.peer_id, THEM));
        reset();
    }

    #[test]
    fn fists_role_conflict_shows_try_again() {
        reset();
        room::with_room_mut(|r| {
            r.connected = true;
            r.fists.local = Some(FistsSubmission {
                role: CombatRole::Attacking,
                card: "brox_the_defiant".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
            r.fists.remote = Some(FistsSubmission {
                role: CombatRole::Attacking,
                card: "liliel_healing_fairy".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
        });
        let html = render_fists_result();
        assert!(html.contains("Both players chose Attacking"));
        assert!(html.contains("Try Again"));
        assert!(html.contains(r#"data-engine-body="action=reset""#));
        reset();
    }

    #[test]
    fn disconnect_resets() {
        reset();
        enter("ABCD", "Test", ME, false);
        leave();
        room::with_room(|r| {
            assert!(!r.connected);
            assert!(r.room_code.is_empty());
        });
        reset();
    }

    #[test]
    fn fists_get_not_connected() {
        reset();
        let html = handle_fists_get(BROX);
        assert!(html.contains("Not connected"));
        reset();
    }

    #[test]
    fn a_tap_outside_a_room_does_nothing() {
        reset();
        handle_fists_post("action=choose&card=brox_the_defiant&role=attacking");
        handle_fists_post("action=lock&card=brox_the_defiant");
        handle_fists_post("action=close");
        room::with_room(|r| {
            assert!(r.choice.role.is_none());
            assert!(r.choice.refusal.is_empty());
        });
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn fists_get_shows_form_in_a_room_even_while_the_opponent_is_away() {
        reset();
        enter_room();
        assert!(!room::is_peer_connected());
        let html = handle_fists_get(BROX);
        assert!(html.contains("Brox The Defiant"));
        assert!(html.contains("Crushing Hope"));
        assert!(html.contains("Chain Raid"));
        assert!(html.contains("Attacking"));
        assert!(html.contains("Defending"));
        assert!(checked(&html).is_empty(), "nothing is picked to begin with");
        reset();
    }

    #[test]
    fn the_dialog_asks_nothing_of_the_page_script_and_does_not_poll() {
        reset();
        enter_room();
        let form = handle_fists_get(BROX);
        let waiting = lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        let result = handle_fists_get(BROX);
        let outcome = tap("action=outcome&won=yes");
        for html in [form, waiting, result, outcome] {
            assert!(!html.contains("onclick"));
            assert!(!html.contains("kipukasMultiplayer"));
            assert!(!html.contains("hx-"));
        }
        reset();
    }

    #[test]
    fn a_pick_is_noted_and_drawn_checked_and_is_not_shared() {
        reset();
        enter_room();
        let html = tap("action=choose&card=brox_the_defiant&role=defending");
        assert_eq!(checked(&html), ["defending"]);
        let html = tap("action=choose&card=brox_the_defiant&keal=2");
        assert_eq!(checked(&html), ["defending", "2"]);

        // Changing one's mind replaces the pick.
        let html = tap("action=choose&card=brox_the_defiant&role=attacking");
        assert_eq!(checked(&html), ["attacking", "2"]);

        assert_eq!(handed_over(), (0, vec![]), "the opponent is told nothing yet");
        reset();
    }

    #[test]
    fn picks_made_for_another_card_do_not_count() {
        reset();
        enter_room();
        handle_fists_post("action=choose&card=liliel_healing_fairy&role=attacking");
        let html = handle_fists_get(BROX);
        assert!(checked(&html).is_empty());

        // Nor does a pick that names no card of the catalog, or no such
        // role or keal means.
        tap("action=choose&card=no_such_card&role=attacking");
        tap("action=choose&card=brox_the_defiant&role=sideways");
        let html = tap("action=choose&card=brox_the_defiant&keal=9");
        assert!(checked(&html).is_empty());
        reset();
    }

    #[test]
    fn the_picks_survive_the_form_being_drawn_again() {
        reset();
        enter_room();
        tap("action=choose&card=brox_the_defiant&role=attacking");
        // The opponent locks in while this player is still choosing: the
        // dialog is drawn again, and must not lose what was picked.
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy"));
        });
        let html = handle_fists_get(BROX);
        assert!(html.contains("Lock In Choice"));
        assert!(html.contains("Opponent has locked in their choice"));
        assert_eq!(checked(&html), ["attacking"]);
        reset();
    }

    #[test]
    fn locking_in_queues_the_choice_for_the_opponent() {
        reset();
        enter_room();
        let html = lock_in_brox("attacking");
        assert!(html.contains("Waiting for opponent"));
        assert!(html.contains("Cancel round"));
        assert_eq!(handed_over().0, 1);
        room::with_room(|r| {
            let local = r.fists.local.as_ref().unwrap();
            assert_eq!(local.role, CombatRole::Attacking);
            assert_eq!(local.card, "brox_the_defiant");
            assert_eq!(local.keal_idx, 1);
            assert!(r.choice.role.is_none(), "the picks are spent");
        });
        reset();
    }

    #[test]
    fn a_cards_first_fight_of_the_day_counts_towards_its_loyalty_and_shows_on_its_panel() {
        reset();
        enter_room();
        assert!(player_doc::get_loyalty("brox_the_defiant").is_none());
        lock_in_brox("attacking");
        assert_eq!(player_doc::get_loyalty("brox_the_defiant").unwrap().0, 1);
        assert_eq!(handed_over(), (1, vec!["/api/card/panel"]));

        // A second fight the same day counts nothing, and draws nothing again.
        tap("action=reset");
        handed_over();
        lock_in_brox("defending");
        assert_eq!(player_doc::get_loyalty("brox_the_defiant").unwrap().0, 1);
        assert_eq!(handed_over(), (1, vec![]));
        reset();
    }

    #[test]
    fn a_rogue_species_fought_in_a_room_builds_no_loyalty_until_it_is_held() {
        // Orb's Trail has a tameability of 3; this player brings nothing to it.
        reset();
        enter_room();
        let lock_in = || {
            assert_eq!(handle_fists_post("action=choose&card=orbs_trail&role=defending"), "");
            assert_eq!(handle_fists_post("action=choose&card=orbs_trail&keal=1"), "");
            assert_eq!(handle_fists_post("action=lock&card=orbs_trail"), "");
        };
        lock_in();
        room::with_room(|r| assert!(r.fists.local.is_some(), "a rogue still fights"));
        assert!(player_doc::get_loyalty("orbs_trail").is_none(), "but builds no loyalty");

        // Card effects of 3 bring it under control: now the day counts.
        handle_fists_post("action=reset");
        player_doc::set_effects("orbs_trail", 3);
        lock_in();
        assert_eq!(player_doc::get_loyalty("orbs_trail").unwrap().0, 1);
        reset();
    }

    #[test]
    fn locking_in_says_what_is_still_to_pick_and_changes_nothing() {
        reset();
        enter_room();
        let html = tap("action=lock&card=brox_the_defiant");
        assert!(html.contains("Please select Attacking or Defending."));
        assert!(html.contains("Lock In Choice"));

        // A pick clears the message.
        let html = tap("action=choose&card=brox_the_defiant&role=attacking");
        assert!(!html.contains("Please select"));

        let html = tap("action=lock&card=brox_the_defiant");
        assert!(html.contains("Please select a Keal Means."));
        assert_eq!(checked(&html), ["attacking"], "the role picked is still picked");

        assert_eq!(handed_over(), (0, vec![]));
        room::with_room(|r| assert!(r.fists.local.is_none()));
        reset();
    }

    #[test]
    fn an_exhausted_keal_means_cannot_be_picked_or_locked_in() {
        reset();
        enter_room();
        exhaust_brox_keal_means(1);
        let html = tap("action=choose&card=brox_the_defiant&keal=1");
        assert!(checked(&html).is_empty());

        // One that was picked and has run out since no longer counts.
        tap("action=choose&card=brox_the_defiant&role=attacking");
        let html = tap("action=choose&card=brox_the_defiant&keal=2");
        assert_eq!(checked(&html), ["attacking", "2"]);
        exhaust_brox_keal_means(2);
        // (Every keal means is now exhausted, so the form is Final Blows.)
        let html = tap("action=lock&card=brox_the_defiant");
        assert!(html.contains("Please select a Keal Means."));
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn a_second_tap_on_lock_in_asks_for_nothing() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        handed_over();

        let html = tap("action=lock&card=brox_the_defiant");
        assert!(html.contains("Waiting for opponent"));
        assert_eq!(handed_over(), (0, vec![]));

        // And leaves no complaint behind for the next form.
        let html = tap("action=reset");
        assert!(html.contains("Lock In Choice"));
        assert!(!html.contains("Please select"));
        reset();
    }

    #[test]
    fn the_opponents_submission_completes_the_round() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        handed_over();
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy"));
        });
        let (updates, redraw) = handed_over();
        assert_eq!(updates, 0, "nothing to send back");
        assert!(redraw.contains(&"/api/room/fists"));
        let html = handle_fists_get(BROX);
        assert!(html.contains("Combat Result"));
        assert!(html.contains("Did you win"));
        reset();
    }

    #[test]
    fn the_opponent_locking_in_first_is_noted_on_the_form() {
        reset();
        enter_room();
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy"));
        });
        let html = handle_fists_get(BROX);
        assert!(html.contains("Lock In Choice"));
        assert!(html.contains("Opponent has locked in their choice"));
        reset();
    }

    #[test]
    fn the_form_comes_back_for_this_card_when_the_opponent_cancels() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        opponent(|doc| {
            assert!(fists::new_round(doc, THEM));
        });
        let html = handle_fists_get(BROX);
        assert!(html.contains("Brox The Defiant"));
        assert!(html.contains("Lock In Choice"));
        assert!(checked(&html).is_empty());
        reset();
    }

    #[test]
    fn resume_restores_a_round_in_progress() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        let state = crdt::encode_full_state();

        // A page change: the engine starts from nothing.
        reset();
        assert!(!room::in_room());

        resume("ABCD", "Test", ME, THEM, true, &state).unwrap();
        let html = handle_fists_get("?card=liliel_healing_fairy");
        assert!(html.contains("Choice Locked In"));
        room::with_room(|r| {
            assert_eq!(r.fists.local.as_ref().unwrap().card, "brox_the_defiant");
        });

        // The opponent, who stayed, locks in: the round completes here.
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy"));
        });
        assert!(handle_fists_get("?card=liliel_healing_fairy").contains("Combat Result"));
        reset();
    }

    #[test]
    fn fists_complete_shows_result() {
        reset();
        room::with_room_mut(|r| {
            r.connected = true;
            r.fists.local = Some(FistsSubmission {
                role: CombatRole::Attacking,
                card: "brox_the_defiant".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
            r.fists.remote = Some(FistsSubmission {
                role: CombatRole::Defending,
                card: "liliel_healing_fairy".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
        });
        let html = render_fists_result();
        assert!(html.contains("Combat Result"));
        assert!(html.contains("ATTACKER"));
        assert!(html.contains("DEFENDER"));
        assert!(html.contains("Brox The Defiant"));
        assert!(html.contains("Liliel: Healing Fairy"));
        assert!(html.contains("Attack Die Modifier"));
        assert!(html.contains("Did you win"));
        assert!(html.contains(r#"data-engine-body="action=outcome&won=yes""#));
        assert!(html.contains(r#"data-engine-body="action=outcome&won=no""#));
        reset();
    }

    #[test]
    fn fists_outcome_attacker_wins_marks_defender_damage() {
        reset();
        enter_room();
        lock_in_brox("defending");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy")));
        handed_over();

        let html = tap("action=outcome&won=no"); // defender says no → attacker won
        assert!(html.contains("Ouch"));
        assert!(html.contains("Damage has been recorded"));
        assert!(html.contains("New Round"));
        // The answer goes to the opponent, and the card's panel, a view of
        // its own that shows the damage, is drawn again.
        assert_eq!(handed_over(), (1, vec!["/api/card/panel"]));
        // Verify slot 1 of brox was toggled in PLAYER_DOC
        assert!(player_doc::get_slot("brox_the_defiant", 1));
        assert!(!player_doc::get_slot("brox_the_defiant", 2));
        reset();
    }

    #[test]
    fn damage_is_marked_once_when_both_players_answer() {
        reset();
        enter_room();
        lock_in_brox("defending");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy")));

        // This player answers...
        tap("action=outcome&won=no");
        assert!(player_doc::get_slot("brox_the_defiant", 1));
        handed_over();

        // ...and so does the opponent, with the same result.
        opponent(|doc| {
            assert!(fists::report_outcome(doc, THEM, true));
        });
        let (updates, redraw) = handed_over();
        assert_eq!(updates, 0);
        assert!(!redraw.contains(&"/api/card/panel"));

        // Reopening the dialog, or the answer arriving again, marks nothing more.
        let html = handle_fists_get(BROX);
        assert!(html.contains("Damage has been recorded"));
        opponent(|doc| {
            fists::report_outcome(doc, THEM, true);
        });
        assert!(!player_doc::get_slot("brox_the_defiant", 2));
        reset();
    }

    #[test]
    fn an_outcome_reported_by_the_opponent_marks_damage_here() {
        reset();
        enter_room();
        lock_in_brox("defending");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy")));
        handed_over();

        opponent(|doc| {
            assert!(fists::report_outcome(doc, THEM, true));
        });
        let (updates, redraw) = handed_over();
        // Applying it is recorded in the room document and sent back.
        assert_eq!(updates, 1);
        assert!(redraw.contains(&"/api/card/panel"));
        assert!(redraw.contains(&"/api/room/fists"));
        assert!(player_doc::get_slot("brox_the_defiant", 1));

        let html = handle_fists_get(BROX);
        assert!(html.contains("Ouch"));
        reset();
    }

    #[test]
    fn a_finished_round_is_applied_even_if_the_opponent_already_moved_on() {
        reset();
        enter_room();
        lock_in_brox("defending");
        handed_over();

        // While this player was away the opponent attacked, reported a win,
        // closed the dialog and locked in for the next round. It all arrives
        // at once.
        opponent(|doc| {
            fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy"));
            assert!(fists::report_outcome(doc, THEM, true));
            assert!(fists::close(doc, THEM, ME));
            fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy"));
        });
        let (_, redraw) = handed_over();
        assert!(redraw.contains(&"/api/card/panel"));
        assert!(player_doc::get_slot("brox_the_defiant", 1));

        let html = handle_fists_get(BROX);
        assert!(html.contains("Lock In Choice"));
        assert!(html.contains("Opponent has locked in their choice"));
        reset();
    }

    #[test]
    fn a_disputed_outcome_is_reported_and_marks_nothing_more() {
        reset();
        enter_room();
        lock_in_brox("defending");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy")));

        // This player says the defence held; the opponent says the attack won.
        tap("action=outcome&won=yes");
        handed_over();
        opponent(|doc| {
            assert!(fists::report_outcome(doc, THEM, true));
        });
        let (_, redraw) = handed_over();
        assert!(!redraw.contains(&"/api/card/panel"));
        assert!(!player_doc::get_slot("brox_the_defiant", 1));

        let html = handle_fists_get(BROX);
        assert!(html.contains("reported different results"));
        assert!(html.contains("New Round"));
        reset();
    }

    #[test]
    fn fists_outcome_defender_wins_shows_message_no_buttons() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        handed_over();

        let html = tap("action=outcome&won=no"); // attacker says no → defender won
        assert!(html.contains("Too bad"));
        // Defender-won outcomes have no action buttons — closing the dialog
        // after an outcome starts the next round.
        assert!(!html.contains("New Round"));
        assert!(!html.contains("<button"));
        assert_eq!(handed_over(), (1, vec![]));
        reset();
    }

    #[test]
    fn fists_outcome_attacker_sees_the_win() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        handed_over();

        let html = tap("action=outcome&won=yes");
        assert!(html.contains("Nice Play"));
        assert!(html.contains("New Round"));
        // The attacker's own card is untouched.
        assert_eq!(handed_over(), (1, vec![]));
        assert!(!player_doc::get_slot("brox_the_defiant", 1));
        reset();
    }

    #[test]
    fn an_answer_without_a_round_or_without_sense_changes_nothing() {
        reset();
        enter_room();
        let html = tap("action=outcome&won=yes");
        assert!(html.contains("Lock In Choice"));

        lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        handed_over();
        let html = tap("action=outcome&won=maybe");
        assert!(html.contains("Did you win"));
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn fists_reset_starts_a_new_round_for_both() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        handed_over();

        let html = tap("action=reset");
        assert!(html.contains("Lock In Choice"));
        assert!(!html.contains("Opponent has locked in"));
        assert_eq!(handed_over(), (1, vec![]));
        room::with_room(|r| {
            assert!(r.fists.local.is_none());
            assert!(r.fists.remote.is_none());
        });

        // Nothing to reset: nothing to send.
        tap("action=reset");
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn closing_the_dialog_keeps_a_round_in_progress() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        handed_over();

        let html = tap("action=close");
        assert!(html.contains("Waiting for opponent"));
        assert_eq!(handed_over().0, 0, "closing mid-round changes nothing");
        room::with_room(|r| assert!(r.fists.local.is_some()));

        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        handed_over();
        let html = tap("action=close");
        assert!(html.contains("Combat Result"));
        assert_eq!(handed_over().0, 0, "closing on the result changes nothing");
        reset();
    }

    #[test]
    fn closing_the_dialog_after_an_outcome_starts_the_next_round() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        opponent(|doc| fists::submit(doc, THEM, ME, their_defence("liliel_healing_fairy")));
        tap("action=outcome&won=no");
        handed_over();

        let html = tap("action=close");
        assert!(html.contains("Lock In Choice"));
        assert_eq!(handed_over().0, 1);
        reset();
    }

    #[test]
    fn closing_the_dialog_drops_picks_that_were_not_locked_in() {
        reset();
        enter_room();
        tap("action=choose&card=brox_the_defiant&role=attacking");
        tap("action=lock&card=brox_the_defiant"); // refused: no keal means
        let html = tap("action=close");
        assert!(checked(&html).is_empty());
        assert!(!html.contains("Please select"));
        reset();
    }

    #[test]
    fn create_and_join_start_with_no_combat_and_no_known_opponent() {
        reset();
        enter_room();
        lock_in_brox("attacking");
        tap("action=reset");
        tap("action=choose&card=brox_the_defiant&role=attacking");
        leave();

        enter("WXYZ", "Other", "me2", false);
        room::with_room(|r| {
            assert_eq!(r.player_id, "me2");
            assert!(r.peer_id.is_empty());
            assert!(r.fists.local.is_none());
        });
        let html = handle_fists_get(BROX);
        assert!(html.contains("Lock In Choice"));
        assert!(checked(&html).is_empty());
        reset();
    }

    #[test]
    fn a_missing_or_malformed_player_id_gets_a_random_one() {
        reset();
        enter("ABCD", "Test", "", true);
        let first = room::with_room(|r| r.player_id.clone());
        assert!(fists::is_valid_player_id(&first));
        leave();
        enter("ABCD", "Test", "bad id", true);
        let second = room::with_room(|r| r.player_id.clone());
        assert!(fists::is_valid_player_id(&second));
        assert_ne!(first, second);
        reset();
    }

    #[test]
    fn fists_result_no_final_blows_or_motivation_mods_in_regular_result() {
        reset();
        room::with_room_mut(|r| {
            r.connected = true;
            r.fists.local = Some(FistsSubmission {
                role: CombatRole::Attacking,
                card: "brox_the_defiant".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
            r.fists.remote = Some(FistsSubmission {
                role: CombatRole::Defending,
                card: "liliel_healing_fairy".to_string(),
                keal_idx: 1,
                affinity: None,
                copy: 1,
            });
        });
        let html = render_fists_result();
        // Regular combat should NOT show Final Blows or Motivation Modifiers
        assert!(!html.contains("Final Blows"));
        assert!(!html.contains("Motivation Modifiers"));
        assert!(html.contains("Combat Result"));
        assert!(html.contains("Did you win"));
        reset();
    }

    // ── Affinity in a round ──

    const LILIEL: &str = "liliel_healing_fairy";

    fn archetype_of(slug: &str) -> &'static str {
        find_card(slug).unwrap().core_adaptation.unwrap()
    }

    /// An archetype that is neither Brox's nor Liliel's.
    fn another_archetype() -> &'static str {
        let taken = [archetype_of("brox_the_defiant"), archetype_of(LILIEL)];
        player_doc::valid_archetypes().iter().copied().find(|archetype| !taken.contains(archetype)).unwrap()
    }

    /// The number a result gives as the modifier of the attack die, or of
    /// the defence die: none where it shows no such modifier.
    fn modifier(html: &str, die: &str) -> Option<i32> {
        let shown = html.split(&format!(r#"data-modifier="{}">"#, die)).nth(1)?.split('<').next()?;
        shown.trim_start_matches('+').parse().ok()
    }

    /// A round this player attacks with Brox in, the opponent defending
    /// with Liliel having declared `theirs`: the result as drawn here.
    fn brox_attacks(theirs: Option<&str>) -> String {
        let defence = FistsSubmission { affinity: theirs.map(str::to_string), ..their_defence(LILIEL) };
        opponent(|doc| fists::submit(doc, THEM, ME, defence));
        lock_in_brox("attacking")
    }

    /// One this player defends with Brox in, the opponent attacking with Liliel.
    fn brox_defends(theirs: Option<&str>) -> String {
        let attack = FistsSubmission { affinity: theirs.map(str::to_string), ..their_attack(LILIEL) };
        opponent(|doc| fists::submit(doc, THEM, ME, attack));
        lock_in_brox("defending")
    }

    fn fresh_room() {
        reset();
        player_doc::init_player_doc();
        enter_room();
    }

    #[test]
    fn what_is_locked_in_carries_the_affinity_its_player_declared() {
        fresh_room();
        lock_in_brox("attacking");
        let view = crdt::with_doc(|doc| fists::view(doc, ME, THEM));
        assert_eq!(view.combat.local.unwrap().affinity, None, "none declared, none carried");

        fresh_room();
        player_doc::declare_affinity("Avian", "2026-11-21").unwrap();
        lock_in_brox("attacking");
        let view = crdt::with_doc(|doc| fists::view(doc, ME, THEM));
        assert_eq!(view.combat.local.unwrap().affinity.as_deref(), Some("Avian"));
        // And so does Final Blows.
        fresh_room();
        player_doc::declare_affinity("Avian", "2026-11-21").unwrap();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        tap("action=final&card=brox_the_defiant");
        let view = crdt::with_doc(|doc| fists::view(doc, ME, THEM));
        assert_eq!(view.combat.local_final_blows.unwrap().affinity.as_deref(), Some("Avian"));
        reset();
    }

    #[test]
    fn an_attackers_affinity_for_their_card_adds_three_to_the_attack_die() {
        fresh_room();
        let plain = modifier(&brox_attacks(None), "attack").unwrap();

        fresh_room();
        player_doc::declare_affinity(archetype_of("brox_the_defiant"), "2026-11-21").unwrap();
        let html = brox_attacks(None);
        assert_eq!(modifier(&html, "attack"), Some(plain + 3));
        assert!(html.contains(&format!(
            r#"data-affinity="attacker">+3 from affinity ({})</p>"#,
            archetype_of("brox_the_defiant")
        )));
        assert!(!html.contains("Defense Die Modifier"), "the defender declared nothing");

        // An affinity for another archetype than the card's adds nothing.
        fresh_room();
        player_doc::declare_affinity(another_archetype(), "2026-11-21").unwrap();
        let html = brox_attacks(None);
        assert_eq!(modifier(&html, "attack"), Some(plain));
        assert!(!html.contains("from affinity"));
        reset();
    }

    #[test]
    fn a_defenders_affinity_for_their_card_gives_the_defense_die_three() {
        fresh_room();
        let plain = brox_defends(None);
        assert_eq!(modifier(&plain, "defense"), None, "no modifier of the defense die to show");
        let attack = modifier(&plain, "attack").unwrap();

        fresh_room();
        player_doc::declare_affinity(archetype_of("brox_the_defiant"), "2026-11-21").unwrap();
        let html = brox_defends(None);
        assert_eq!(modifier(&html, "defense"), Some(3));
        assert!(html.contains("Defense Die Modifier"));
        assert!(html.contains(&format!(
            r#"data-affinity="defender">+3 from affinity ({})</p>"#,
            archetype_of("brox_the_defiant")
        )));
        assert_eq!(modifier(&html, "attack"), Some(attack), "the attack die is as it was");
        reset();
    }

    #[test]
    fn each_card_has_its_own_players_affinity_and_not_the_others() {
        // This player has declared the archetype of the opponent's card.
        // That is nothing to the opponent's card: its player declared none.
        fresh_room();
        let plain = modifier(&brox_defends(None), "attack").unwrap();
        fresh_room();
        player_doc::declare_affinity(archetype_of(LILIEL), "2026-11-21").unwrap();
        let html = brox_defends(None);
        assert_eq!(modifier(&html, "attack"), Some(plain));
        assert!(!html.contains("from affinity"));

        // The opponent declared it: their attack has three more here, as
        // it has on their own screen, though this player declared nothing.
        fresh_room();
        let html = brox_defends(Some(archetype_of(LILIEL)));
        assert_eq!(modifier(&html, "attack"), Some(plain + 3));
        assert!(html
            .contains(&format!(r#"data-affinity="attacker">+3 from affinity ({})</p>"#, archetype_of(LILIEL))));

        // Both declared their own card's: both dice have it.
        fresh_room();
        player_doc::declare_affinity(archetype_of("brox_the_defiant"), "2026-11-21").unwrap();
        let html = brox_defends(Some(archetype_of(LILIEL)));
        assert_eq!((modifier(&html, "attack"), modifier(&html, "defense")), (Some(plain + 3), Some(3)));

        // What the opponent says they declared is only ever compared with
        // their card's archetype: whatever else it is adds nothing and is
        // never drawn.
        fresh_room();
        let html = brox_defends(Some("<b>Brutal</b>"));
        assert_eq!(modifier(&html, "attack"), Some(plain));
        assert!(!html.contains("<b>Brutal</b>"));
        reset();
    }

    #[test]
    fn affinity_is_on_the_rolls_of_final_blows_too() {
        fresh_room();
        player_doc::declare_affinity(archetype_of("brox_the_defiant"), "2026-11-21").unwrap();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        let attack = FistsSubmission { affinity: Some(archetype_of(LILIEL).to_string()), ..their_attack(LILIEL) };
        opponent(|doc| fists::submit(doc, THEM, ME, attack));
        let html = tap("action=final&card=brox_the_defiant");
        assert!(html.contains("Final Blows"));
        assert!(html.contains(&format!(
            r#"data-affinity="attacker">+3 from affinity ({})</p>"#,
            archetype_of(LILIEL)
        )));
        assert!(html.contains(&format!(
            r#"data-affinity="defender">+3 from affinity ({})</p>"#,
            archetype_of("brox_the_defiant")
        )));
        // And in the numbers, as in a KEAL means result: on the attack die
        // with what the cards make of each other, and alone on the defense die.
        assert_eq!(
            (modifier(&html, "attack"), modifier(&html, "defense")),
            (Some(final_blow_of(LILIEL, "brox_the_defiant") + 3), Some(3))
        );

        // Neither declared: neither line.
        fresh_room();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack(LILIEL)));
        let html = tap("action=final&card=brox_the_defiant");
        assert!(html.contains("Final Blows") && !html.contains("from affinity"));
        assert_eq!(
            (modifier(&html, "attack"), modifier(&html, "defense")),
            (Some(final_blow_of(LILIEL, "brox_the_defiant")), None)
        );
        reset();
    }

    /// What the two cards' archetypal genes and motives add to the roll of
    /// the first attacking the second in a Final Blow.
    fn final_blow_of(attacker: &str, defender: &str) -> i32 {
        let (attacker, defender) = (find_card(attacker).unwrap(), find_card(defender).unwrap());
        typing::final_blow_modifier(
            attacker.core_adaptation.and_then(typing::parse_archetype),
            defender.core_adaptation.and_then(typing::parse_archetype),
            attacker.motivation.and_then(typing::parse_motive),
            defender.motivation.and_then(typing::parse_motive),
        )
    }

    #[test]
    fn a_final_blow_is_rolled_with_the_cards_own_dice_and_the_genes_as_they_stand() {
        // The rules: "This attack uses the same dice as the cards use for
        // KEAL means, but compares the cards' Archetypal Gene". Until 2026-11
        // the tool had both players roll a D20 and doubled the genes' matchup.
        fresh_room();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack(LILIEL)));
        let html = tap("action=final&card=brox_the_defiant");

        // Liliel attacks with her attack die, Brox defends with the die he always rolls.
        let liliel = find_card(LILIEL).unwrap();
        assert!(liliel.die.is_empty(), "Liliel rolls one die to attack and another to defend");
        assert!(html.contains(&format!(
            r#"data-rolls="attacker">Rolls: <strong>{}</strong></p>"#,
            liliel.atk_die.unwrap()
        )));
        assert!(html.contains(r#"data-rolls="defender">Rolls: <strong>D20</strong></p>"#));
        assert!(!html.contains("Both Players Roll"));

        // The genes' matchup is the chart's, not twice it, and is said so.
        let genes = typing::final_blow_modifier(
            liliel.core_adaptation.and_then(typing::parse_archetype),
            find_card("brox_the_defiant").unwrap().core_adaptation.and_then(typing::parse_archetype),
            None,
            None,
        );
        assert!(html.contains(&format!(
            "{} vs {} = {}",
            archetype_of(LILIEL),
            archetype_of("brox_the_defiant"),
            signed(genes)
        )));
        assert!(!html.contains("×2") && !html.contains("Damage Bonus"));
        reset();
    }

    #[test]
    fn a_card_with_one_die_to_attack_and_another_to_defend_shows_the_one_for_its_role() {
        // Sboi rolls one die attacking and another defending. Brox always rolls the same.
        let split = find_card("sboi_threat_plus_plus").unwrap();
        let (attacks_with, defends_with) = (split.atk_die.unwrap(), split.def_die.unwrap());
        assert!(split.die.is_empty() && attacks_with != defends_with);
        let brox = find_card("brox_the_defiant").unwrap();
        let rolls = |who: &str, die: &str| format!(r#"data-rolls="{}">Rolls: <strong>{}</strong></p>"#, who, die);
        let round = |ours: CombatRole, theirs: CombatRole| {
            fresh_room();
            room::with_room_mut(|r| {
                r.connected = true;
                r.fists.local =
                    Some(FistsSubmission { role: ours, card: split.slug.to_string(), keal_idx: 1, affinity: None, copy: 1 });
                r.fists.remote =
                    Some(FistsSubmission { role: theirs, card: brox.slug.to_string(), keal_idx: 1, affinity: None, copy: 1 });
            });
            render_fists_result()
        };

        let html = round(CombatRole::Attacking, CombatRole::Defending);
        assert!(html.contains(&rolls("attacker", attacks_with)), "{}", html);
        assert!(html.contains(&rolls("defender", brox.die)));
        assert!(!html.contains(&rolls("attacker", defends_with)));

        let html = round(CombatRole::Defending, CombatRole::Attacking);
        assert!(html.contains(&rolls("defender", defends_with)), "{}", html);
        assert!(html.contains(&rolls("attacker", brox.die)));
        reset();
    }

    #[test]
    fn every_soul_that_can_fight_has_a_die_to_show_in_either_role() {
        for card in CARDS.iter().filter(|card| !card.keal_means.is_empty()) {
            for role in [CombatRole::Attacking, CombatRole::Defending] {
                assert!(!die_for(card, role).is_empty(), "{} has no die to roll {:?}", card.slug, role);
            }
        }
    }

    // ── More than one copy of a card ──

    const BROX_2: &str = "?card=brox_the_defiant&copy=2";

    /// Two copies of Brox in play, in a room.
    fn two_of_brox() {
        fresh_room();
        copies::add(find_card("brox_the_defiant").unwrap());
        handed_over();
    }

    #[test]
    fn the_fists_form_is_for_the_copy_the_page_shows() {
        two_of_brox();
        // The first copy can no longer fight with its first keal means.
        exhaust_brox_keal_means(1);

        let first = handle_fists_get(BROX);
        assert!(first.contains("Fists: Brox The Defiant (copy 1 of 2)"), "{}", first);
        assert!(first.contains(r#"data-engine-body="action=lock&card=brox_the_defiant""#));
        assert!(first.contains("line-through"), "its first keal means is used up");

        // The second copy is whole, and every button names it.
        let second = handle_fists_get(BROX_2);
        assert!(second.contains("Fists: Brox The Defiant (copy 2 of 2)"));
        assert!(!second.contains("line-through"));
        assert!(second.contains(r#"data-engine-body="action=choose&card=brox_the_defiant~2&role=attacking""#));
        assert!(second.contains(r#"data-engine-body="action=choose&card=brox_the_defiant~2&keal=1""#));
        assert!(second.contains(r#"data-engine-body="action=lock&card=brox_the_defiant~2""#));

        // An address that asks for a copy there is not shows the first.
        assert!(handle_fists_get("?card=brox_the_defiant&copy=7").contains("(copy 1 of 2)"));
        // With one copy in play the title says nothing of copies.
        fresh_room();
        assert!(handle_fists_get(BROX).contains("Fists: Brox The Defiant</p>"));
        reset();
    }

    #[test]
    fn what_is_locked_in_names_the_copy_and_the_card_by_its_own_name() {
        two_of_brox();
        handle_fists_post("action=choose&card=brox_the_defiant~2&role=defending");
        handle_fists_post("action=choose&card=brox_the_defiant~2&keal=1");
        // Picks made for one copy are not the other's.
        assert!(checked(&handle_fists_get(BROX_2)).contains(&"defending".to_string()));
        assert!(checked(&handle_fists_get(BROX)).is_empty());
        handle_fists_post("action=lock&card=brox_the_defiant~2");

        let ours = crdt::with_doc(|doc| fists::view(doc, ME, THEM)).combat.local.unwrap();
        assert_eq!((ours.card.as_str(), ours.copy), ("brox_the_defiant", 2));
        // The first copy is not written at all: a round as it always was.
        assert_eq!(
            serde_json::to_string(&their_attack("brox_the_defiant")).unwrap(),
            r#"{"role":"Attacking","card":"brox_the_defiant","keal_idx":1}"#
        );
        let read: FistsSubmission =
            serde_json::from_str(r#"{"role":"Attacking","card":"brox_the_defiant","keal_idx":1}"#).unwrap();
        assert_eq!(read.copy, 1);
        assert!(serde_json::to_string(&ours).unwrap().ends_with(r#","copy":2}"#));
        reset();
    }

    #[test]
    fn a_lost_round_marks_damage_on_the_copy_that_fought() {
        two_of_brox();
        handle_fists_post("action=choose&card=brox_the_defiant~2&role=defending");
        handle_fists_post("action=choose&card=brox_the_defiant~2&keal=1");
        handle_fists_post("action=lock&card=brox_the_defiant~2");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack(LILIEL)));
        handed_over();

        handle_fists_post("action=outcome&won=no");
        assert!(player_doc::get_slot("brox_the_defiant~2", 1));
        assert!(!player_doc::get_slot("brox_the_defiant", 1), "the first copy is untouched");
        reset();
    }

    #[test]
    fn a_tap_for_a_copy_that_is_not_in_play_asks_for_nothing() {
        fresh_room();
        handle_fists_post("action=choose&card=brox_the_defiant~2&role=attacking");
        handle_fists_post("action=choose&card=brox_the_defiant~2&keal=1");
        handle_fists_post("action=lock&card=brox_the_defiant~2");
        assert!(crdt::with_doc(|doc| fists::view(doc, ME, THEM)).combat.local.is_none());
        assert!(!player_doc::has_card_state("brox_the_defiant~2"));
        reset();
    }

    #[test]
    fn a_copy_taken_out_of_play_before_its_round_is_settled_takes_no_damage() {
        two_of_brox();
        handle_fists_post("action=choose&card=brox_the_defiant~2&role=defending");
        handle_fists_post("action=choose&card=brox_the_defiant~2&keal=1");
        handle_fists_post("action=lock&card=brox_the_defiant~2");
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack(LILIEL)));
        copies::remove(find_card("brox_the_defiant").unwrap(), 2);
        handle_fists_post("action=outcome&won=no");
        assert!(!player_doc::has_card_state("brox_the_defiant~2"), "no copy is made by the damage");
        assert!(!player_doc::get_slot("brox_the_defiant", 1));
        reset();
    }

    // ── A copy handed to the other player ──

    /// What the opponent has handed over, as it is in the room document: by this player.
    fn given_by_me() -> Vec<handed::Given> {
        crdt::with_doc(|doc| handed::from_me(doc, ME)).into_iter().map(|(_, given)| given).collect()
    }

    /// A room with the opponent in it, and Brox in play with his first slot marked.
    fn brox_in_a_room() {
        fresh_room();
        room::with_room_mut(|r| r.connected = true);
        let card = find_card("brox_the_defiant").unwrap();
        damage::ensure_card_state(card.slug, card.keal_means.iter().map(|k| k.count).sum());
        damage::toggle_slot("brox_the_defiant", 1);
        handed_over();
    }

    #[test]
    fn a_copy_can_be_handed_over_only_while_the_opponent_is_in_the_room() {
        fresh_room();
        assert!(!can_hand_over(), "the opponent is known, and away");
        assert!(!hand_over("brox_the_defiant"));
        room::with_room_mut(|r| r.connected = true);
        assert!(can_hand_over());
        reset();
        player_doc::init_player_doc();
        assert!(!can_hand_over() && !hand_over("brox_the_defiant"), "not in a room");
        reset();
    }

    #[test]
    fn handing_a_copy_over_takes_it_out_of_play_here_and_puts_it_on_its_way() {
        brox_in_a_room();
        assert!(hand_over("brox_the_defiant"));
        assert!(!player_doc::has_card_state("brox_the_defiant"), "it has left this player's cards");
        let given = given_by_me();
        assert_eq!(given.len(), 1);
        assert_eq!((given[0].from.as_str(), given[0].to.as_str(), given[0].card.as_str()), (ME, THEM, "brox_the_defiant"));
        assert!(given[0].copy.slots[0] && !given[0].copy.guest);
        assert_eq!(on_their_way("brox_the_defiant"), 1);
        assert_eq!(on_their_way(LILIEL), 0);
        // It is sent to the opponent.
        assert_eq!(handed_over().0, 1);

        // The opponent takes it: nothing is on its way any more.
        opponent(|doc| {
            let (id, _) = handed::for_me(doc, THEM).remove(0);
            handed::take(doc, &id);
        });
        assert_eq!(on_their_way("brox_the_defiant"), 0);
        assert!(!player_doc::has_card_state("brox_the_defiant"), "and it does not come back");
        reset();
    }

    #[test]
    fn the_copy_shown_is_the_one_handed_over_and_a_copy_not_in_play_is_not() {
        brox_in_a_room();
        copies::add(find_card("brox_the_defiant").unwrap());
        damage::toggle_slot("brox_the_defiant~2", 2);
        assert!(!hand_over("brox_the_defiant~3"));
        assert!(hand_over("brox_the_defiant~2"));
        assert_eq!(copies::count("brox_the_defiant"), 1);
        assert!(player_doc::get_slot("brox_the_defiant", 1), "the first copy stays, as it was");
        let given = given_by_me();
        assert!(!given[0].copy.slots[0] && given[0].copy.slots[1]);
        reset();
    }

    #[test]
    fn a_copy_the_opponent_hands_over_comes_into_play_here_as_a_guest_and_is_taken_once() {
        fresh_room();
        handed_over();
        let theirs = handed::Given {
            from: THEM.to_string(),
            to: ME.to_string(),
            card: LILIEL.to_string(),
            copy: handed::Copy { slots: vec![true], wasted: false, effects: 2, guest: false },
        };
        opponent(|doc| handed::give(doc, "one", &theirs));

        let kept = player_doc::card_state(LILIEL).expect("Liliel is in play here");
        assert!(kept.slots[0] && kept.guest);
        assert_eq!(kept.effects, 2);
        assert!(copies::is_guest(LILIEL));
        // Taking it is said to the opponent, and the card's views are drawn again.
        let (updates, redraw) = handed_over();
        assert_eq!(updates, 1);
        for view in ["/api/card/panel", "/api/card/copies", "/api/room/fists"] {
            assert!(redraw.contains(&view), "{}", view);
        }
        assert!(crdt::with_doc(|doc| handed::for_me(doc, ME)).is_empty());

        // Another update from the opponent does not bring it again.
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack(LILIEL)));
        assert_eq!(copies::count(LILIEL), 1);

        // What is addressed to someone else, or names no card, brings nothing.
        let stray = handed::Given { to: "someone-else".to_string(), card: "brox_the_defiant".to_string(), ..theirs.clone() };
        opponent(|doc| handed::give(doc, "two", &stray));
        assert!(!player_doc::has_card_state("brox_the_defiant"));
        let unknown = handed::Given { card: "no_such_card~2".to_string(), ..theirs.clone() };
        opponent(|doc| handed::give(doc, "three", &unknown));
        assert!(crdt::with_doc(|doc| handed::for_me(doc, ME)).is_empty(), "it is taken, and nothing is kept of it");
        reset();
    }

    #[test]
    fn a_guest_handed_back_is_its_owners_own_again() {
        // The opponent's Liliel is a guest here, and is handed back.
        fresh_room();
        room::with_room_mut(|r| r.connected = true);
        let theirs = handed::Given {
            from: THEM.to_string(),
            to: ME.to_string(),
            card: LILIEL.to_string(),
            copy: handed::Copy { slots: vec![true], ..handed::Copy::default() },
        };
        opponent(|doc| handed::give(doc, "one", &theirs));
        assert!(copies::is_guest(LILIEL));
        assert!(hand_over(LILIEL));
        let back = given_by_me().remove(0);
        assert!(back.copy.guest, "it goes as the guest it was");
        assert!(!back.copy.arriving().guest, "and arrives as its owner's own");
        reset();
    }

    #[test]
    fn a_copy_nobody_took_comes_back_when_nobody_is_left_to_take_it() {
        // The opponent leaves the room for good.
        brox_in_a_room();
        hand_over("brox_the_defiant");
        handed_over();
        reclaim_handed();
        assert!(player_doc::get_slot("brox_the_defiant", 1), "it is back, as it was");
        assert!(!copies::is_guest("brox_the_defiant"));
        assert!(given_by_me().is_empty() && on_their_way("brox_the_defiant") == 0);
        // Having it back twice brings one.
        reclaim_handed();
        assert_eq!(copies::count("brox_the_defiant"), 1);

        // This player leaves the room: the same, before the room is forgotten.
        brox_in_a_room();
        hand_over("brox_the_defiant");
        crate::game::connection::leave();
        assert!(!room::in_room());
        assert!(player_doc::get_slot("brox_the_defiant", 1));

        // One that was taken does not come back.
        brox_in_a_room();
        hand_over("brox_the_defiant");
        opponent(|doc| {
            let (id, _) = handed::for_me(doc, THEM).remove(0);
            handed::take(doc, &id);
        });
        reclaim_handed();
        assert!(!player_doc::has_card_state("brox_the_defiant"));
        reset();
    }

    #[test]
    fn a_copy_handed_over_while_this_player_was_away_is_taken_on_their_return() {
        // The room document as it was stored, with a copy on its way here.
        fresh_room();
        let theirs = handed::Given {
            from: THEM.to_string(),
            to: ME.to_string(),
            card: LILIEL.to_string(),
            copy: handed::Copy { slots: vec![true], ..handed::Copy::default() },
        };
        crdt::with_doc(|doc| handed::give(doc, "one", &theirs));
        let stored = crdt::encode_full_state();
        assert!(!player_doc::has_card_state(LILIEL));

        // The next page: the room is returned to.
        reset();
        resume("ABCD", "Test", ME, THEM, true, &stored).unwrap();
        assert!(copies::is_guest(LILIEL));
        assert!(crdt::with_doc(|doc| handed::for_me(doc, ME)).is_empty());
        reset();
    }

    #[test]
    fn a_submission_from_before_affinity_went_with_it_is_read_as_declaring_none() {
        let old: FistsSubmission =
            serde_json::from_str(r#"{"role":"Attacking","card":"brox_the_defiant","keal_idx":1}"#).unwrap();
        assert_eq!(old.affinity, None);
        // And one that declares none is written as it was then.
        assert_eq!(
            serde_json::to_string(&their_attack("brox_the_defiant")).unwrap(),
            r#"{"role":"Attacking","card":"brox_the_defiant","keal_idx":1}"#
        );
    }

    #[test]
    fn fists_form_shows_final_blows_when_all_keal_exhausted() {
        reset();
        enter_room();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        let html = handle_fists_get(BROX);
        assert!(html.contains("Final Blows"));
        assert!(html.contains("All keal means are exhausted"));
        // The die is the card's own (Brox always rolls a D20), not one that
        // every card rolls in a Final Blow.
        assert!(html.contains("You Roll") && html.contains(r#"data-rolls="final">D20</p>"#));
        assert!(!html.contains("Both Players Roll"));
        assert!(html.contains("Your Motivation"));
        // Should NOT contain the normal role selector
        assert!(!html.contains("Your Role"));
        assert!(!html.contains("Lock In Choice"));
        reset();
    }

    #[test]
    fn stating_final_blows_waits_for_the_opponent() {
        reset();
        enter_room();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);

        // The opponent has attacked already: the Final Blows form says so.
        opponent(|doc| fists::submit(doc, THEM, ME, their_attack("liliel_healing_fairy")));
        let html = handle_fists_get(BROX);
        assert!(html.contains("State Final Blows to Opponent"));
        assert!(html.contains("Opponent has locked in their choice"));
        handed_over();

        let html = tap("action=final&card=brox_the_defiant");
        assert!(html.contains("Final Blows"));
        assert!(html.contains("Did you win"));
        // Stated to the opponent; and the card's first fight today shows on
        // its panel.
        assert_eq!(handed_over(), (1, vec!["/api/card/panel"]));
        reset();
    }

    #[test]
    fn final_blows_stated_first_waits_and_can_be_called_off() {
        reset();
        enter_room();
        exhaust_brox_keal_means(1);
        exhaust_brox_keal_means(2);
        let html = tap("action=final&card=brox_the_defiant");
        assert!(html.contains("Final Blows Stated"));
        assert!(html.contains("Cancel round"));
        assert_eq!(handed_over().0, 1);

        let html = tap("action=reset");
        assert!(html.contains("State Final Blows to Opponent"));
        reset();
    }

    #[test]
    fn final_blows_cannot_be_stated_while_a_keal_means_is_left() {
        reset();
        enter_room();
        exhaust_brox_keal_means(1);
        let html = tap("action=final&card=brox_the_defiant");
        assert!(html.contains("Lock In Choice"));
        assert_eq!(handed_over(), (0, vec![]));
        reset();
    }

    #[test]
    fn fists_form_normal_when_keal_not_exhausted() {
        reset();
        enter_room();
        let html = handle_fists_get(BROX);
        assert!(!html.contains("Final Blows"));
        assert!(html.contains("Your Role"));
        assert!(html.contains("Lock In Choice"));
        reset();
    }

    #[test]
    fn fists_no_card_shows_guidance() {
        reset();
        enter_room();
        let html = handle_fists_get("");
        assert!(html.contains("Navigate to a Character"));
        reset();
    }

    #[test]
    fn a_card_that_is_not_in_the_catalog_is_named_safely() {
        reset();
        enter_room();
        let html = handle_fists_get("?card=%3Cb%3Ex");
        assert!(html.contains("Card not found"));
        assert!(!html.contains("<b>"));
        reset();
    }
}
