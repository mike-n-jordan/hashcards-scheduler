// Copyright 2025–2026 Fernando Borretti
// Modified in the Hashcards Scheduler fork for per-deck scheduling.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::collections::HashMap;
use std::collections::HashSet;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use axum::response::IntoResponse;
use maud::Markup;
use maud::html;
use percent_encoding::NON_ALPHANUMERIC;
use percent_encoding::utf8_percent_encode;

use crate::cmd::browse::server::BrowseState;
use crate::cmd::browse::templates::page_template;
use crate::db::Performances;
use crate::error::Fallible;
use crate::types::card::Card;
use crate::types::card_hash::CardHash;
use crate::types::timestamp::Timestamp;

struct DeckStats {
    deck_name: String,
    total: usize,
    due: usize,
    new: usize,
}

pub async fn index_handler(State(state): State<BrowseState>) -> impl IntoResponse {
    match index_view(state) {
        Ok(html) => (StatusCode::OK, Html(html.into_string())),
        Err(e) => {
            let html = page_template(
                "error - hashcards",
                None,
                html! {
                    div.error {
                        h1 { "Error" }
                        p { (e) }
                    }
                },
            );
            (StatusCode::INTERNAL_SERVER_ERROR, Html(html.into_string()))
        }
    }
}

fn index_view(state: BrowseState) -> Fallible<Markup> {
    let performances = state.db.lock().unwrap().performances()?;
    let deck_stats = compute_deck_stats(&state.cards, &performances, Timestamp::now());
    // Group deck stats by the initial character of each deck.
    let groups: Vec<(char, Vec<DeckStats>)> = group_deck_stats(deck_stats);
    // Compute totals.
    let total_cards: usize = groups
        .iter()
        .flat_map(|(_, g)| g.iter())
        .map(|d| d.total)
        .sum();
    let total_due: usize = groups
        .iter()
        .flat_map(|(_, g)| g.iter())
        .map(|d| d.due)
        .sum();
    let total_new: usize = groups
        .iter()
        .flat_map(|(_, g)| g.iter())
        .map(|d| d.new)
        .sum();
    let body = render(groups, total_cards, total_due, total_new);
    Ok(page_template("hashcards", Some("/home.css"), body))
}

fn compute_deck_stats(
    cards: &[Card],
    performances: &Performances,
    now: Timestamp,
) -> Vec<DeckStats> {
    let mut decks: HashMap<String, Vec<&Card>> = HashMap::new();
    for card in cards {
        decks
            .entry(card.deck_name().clone())
            .or_default()
            .push(card);
    }
    let mut output: Vec<DeckStats> = Vec::new();
    for (deck_name, cards) in decks {
        // Count a cloze family once for display, but each sibling has its own schedule.
        let mut visible: HashSet<CardHash> = HashSet::new();
        let mut due = 0;
        let mut new = 0;
        for card in cards {
            visible.insert(card.family_hash().unwrap_or_else(|| card.hash()));
            let p = performances.for_card(card);
            if p.is_new() {
                new += 1;
            } else if p.is_due(now) {
                due += 1;
            }
        }
        let total = visible.len();
        let deck_stats = DeckStats {
            deck_name,
            total,
            due,
            new,
        };
        output.push(deck_stats);
    }
    // Sort alphabetically, case-insensitive.
    output.sort_by_key(|a| a.deck_name.to_lowercase());
    output
}

fn group_deck_stats(deck_stats: Vec<DeckStats>) -> Vec<(char, Vec<DeckStats>)> {
    let mut groups: Vec<(char, Vec<DeckStats>)> = Vec::new();
    for stats in deck_stats.into_iter() {
        let letter = stats
            .deck_name
            .chars()
            .next()
            .map(|c| {
                if c.is_ascii_alphabetic() {
                    c.to_ascii_uppercase()
                } else {
                    '#'
                }
            })
            .unwrap_or('#');
        match groups.last_mut() {
            Some(last) if last.0 == letter => last.1.push(stats),
            _ => groups.push((letter, vec![stats])),
        }
    }
    groups
}

fn render(
    groups: Vec<(char, Vec<DeckStats>)>,
    total_cards: usize,
    total_due: usize,
    total_new: usize,
) -> Markup {
    html! {
        nav .breadcrumbs {
            span .crumb-current { "Home" }
        }
        main .deck-list-page {
            table .deck-list {
                thead {
                    tr {
                        th {
                            "Deck"
                        }
                        th {
                            "Cards"
                        }
                        th {
                            "Due"
                        }
                        th {
                            "New"
                        }
                    }
                }
                tbody {
                    @for (letter, group_decks) in &groups {
                        tr .group-row {
                            td colspan="4" {
                                (letter)
                            }
                        }
                        @for deck in group_decks {
                            tr .deck-row {
                                td .deck-cell {
                                    a href=(deck_url(&deck.deck_name)) {
                                        (deck.deck_name)
                                    }
                                }
                                td .stat-cell {
                                    (deck.total)
                                }
                                td .stat-cell .zero[deck.due == 0] {
                                    (deck.due)
                                }
                                td .stat-cell .zero[deck.new == 0] {
                                    (deck.new)
                                }
                            }
                        }
                    }
                }
                tfoot {
                    tr {
                        td .total-cell {
                            "Total"
                        }
                        td .stat-cell {
                            (total_cards)
                        }
                        td .stat-cell {
                            (total_due)
                        }
                        td .stat-cell {
                            (total_new)
                        }
                    }
                }
            }
        }
    }
}

fn deck_url(deck_name: &str) -> String {
    format!("/deck/{}", utf8_percent_encode(deck_name, NON_ALPHANUMERIC))
}
