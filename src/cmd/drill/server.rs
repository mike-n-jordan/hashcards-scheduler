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

use std::collections::HashSet;
use std::fmt::Display;
use std::fmt::Formatter;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::extract::Path;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::routing::post;
use clap::ValueEnum;
use http::HeaderName;
use http::header::CACHE_CONTROL;
use http::header::CONTENT_TYPE;
use tokio::net::TcpListener;
use tokio::select;
use tokio::signal;
use tokio::sync::oneshot::Receiver;
use tokio::sync::oneshot::channel;

use crate::cmd::drill::cache::Cache;
use crate::cmd::drill::get::get_handler;
use crate::cmd::drill::post::post_handler;
use crate::cmd::drill::state::MutableState;
use crate::cmd::drill::state::ServerState;
use crate::collection::Collection;
use crate::collection::CollectionOptions;
use crate::db::Performances;
use crate::error::Fallible;
use crate::error::fail;
use crate::rng::TinyRng;
use crate::rng::shuffle;
use crate::server::constants::CACHE_CONTROL_IMMUTABLE;
use crate::server::constants::CONTENT_TYPE_CSS;
use crate::server::file_handler::file_handler_logic;
use crate::server::highlight::HIGHLIGHT_CSS_URL;
use crate::server::highlight::HIGHLIGHT_JS_URL;
use crate::server::highlight::highlight_css_handler;
use crate::server::highlight::highlight_js_handler;
use crate::server::js::escape_js_string_literal;
use crate::server::katex::KATEX_CSS_URL;
use crate::server::katex::KATEX_JS_URL;
use crate::server::katex::KATEX_MHCHEM_JS_URL;
use crate::server::katex::katex_css_handler;
use crate::server::katex::katex_font_handler;
use crate::server::katex::katex_js_handler;
use crate::server::katex::katex_mhchem_js_handler;
use crate::server::resources::common_css_handler;
use crate::server::resources::favicon_handler;
use crate::types::card::Card;
use crate::types::timestamp::Timestamp;

#[derive(ValueEnum, Clone, Copy, PartialEq)]
pub enum AnswerControls {
    /// Show all four rating buttons (Forgot/Hard/Good/Easy).
    Full,
    /// Show only two rating buttons (Forgot/Good).
    Binary,
}

impl Display for AnswerControls {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            AnswerControls::Full => write!(f, "full"),
            AnswerControls::Binary => write!(f, "binary"),
        }
    }
}

pub struct ServerConfig {
    pub collection: CollectionOptions,
    pub host: String,
    pub resource_hostname: String,
    pub port: u16,
    pub session_started_at: Timestamp,
    pub card_limit: Option<usize>,
    pub new_card_limit: Option<usize>,
    pub deck_filter: Option<String>,
    pub shuffle: bool,
    pub answer_controls: AnswerControls,
    pub bury_siblings: bool,
}

pub async fn start_server(config: ServerConfig) -> Fallible<()> {
    let Collection {
        directory,
        db,
        cards,
        macros,
    } = Collection::new(config.collection.clone())?;

    let performances = db.performances()?;
    // If a card is in the directory, but not in the DB, it is new. Add it to
    // the database.
    for card in cards.iter() {
        if !performances.contains(card.hash()) {
            db.insert_card(card.hash(), config.session_started_at)?;
        }
    }

    // Keep only the selected decks' learning candidates for subsequent rounds.
    let learning_cards: Vec<Card> = cards
        .iter()
        .filter(|card| card.schedule.has_steps() && config.includes(card))
        .cloned()
        .collect();
    let due = cards
        .into_iter()
        .filter(|card| {
            performances
                .for_card(card)
                .is_due(config.session_started_at)
        })
        .collect();
    let (cards, cache) = prepare_queue(&performances, due, &config)?;
    if cards.is_empty() {
        println!("No cards due right now.");
        if let Some(at) = next_step(&learning_cards, &performances) {
            println!(
                "Next learning step at {}.",
                at.into_inner().format("%Y-%m-%d %H:%M:%S")
            );
        }
        return Ok(());
    }

    let (shutdown_tx, shutdown_rx) = channel();
    let bind = format!("{}:{}", config.host, config.port);
    let state = ServerState {
        directory,
        macros,
        learning_cards: Arc::new(learning_cards),
        mutable: Arc::new(Mutex::new(MutableState {
            total_cards: cards.len(),
            session_started_at: config.session_started_at,
            reveal: false,
            db,
            cache,
            cards,
            reviews: Vec::new(),
            finished_at: None,
        })),
        shutdown_tx: Arc::new(Mutex::new(Some(shutdown_tx))),
        config: Arc::new(config),
    };
    let app = Router::new();

    let app = app.route("/", get(get_handler));
    let app = app.route("/", post(post_handler));
    let app = app.route("/favicon.ico", get(favicon_handler));
    let app = app.route("/file/{*path}", get(file_handler));
    let app = app.route("/katex/fonts/{*path}", get(katex_font_handler));
    let app = app.route("/script.js", get(script_handler));
    let app = app.route("/common.css", get(common_css_handler));
    let app = app.route("/drill.css", get(drill_css_handler));
    let app = app.route("/finished.css", get(finished_css_handler));
    let app = app.route(HIGHLIGHT_CSS_URL, get(highlight_css_handler));
    let app = app.route(HIGHLIGHT_JS_URL, get(highlight_js_handler));
    let app = app.route(KATEX_CSS_URL, get(katex_css_handler));
    let app = app.route(KATEX_JS_URL, get(katex_js_handler));
    let app = app.route(KATEX_MHCHEM_JS_URL, get(katex_mhchem_js_handler));

    let app = app.fallback(not_found_handler);
    let app = app.with_state(state.clone());

    // Start the server with graceful shutdown on Ctrl+C or shutdown button.
    log::debug!("Starting server on {bind}");
    let listener = TcpListener::bind(bind).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(shutdown_rx))
        .await?;

    // Check if session was complete when server shut down
    let mutable = state.mutable.lock().unwrap();
    if mutable.finished_at.is_some() {
        // Session was complete, exit with code 0
        Ok(())
    } else {
        // Session was not complete, exit with error code
        fail("Session interrupted before completion")
    }
}

async fn script_handler(
    State(state): State<ServerState>,
) -> (StatusCode, [(HeaderName, &'static str); 1], String) {
    let mut content = String::new();
    content.push_str("let MACROS = {};\n");
    for (name, definition) in &state.macros {
        let name = escape_js_string_literal(name);
        let definition = escape_js_string_literal(definition);
        content.push_str(&format!("MACROS['{name}'] = '{definition}';\n"));
    }
    content.push_str("MACROS[','] = '{\\\\char`,}';\n");
    content.push('\n');
    content.push_str(include_str!("script.js"));
    (StatusCode::OK, [(CONTENT_TYPE, "text/javascript")], content)
}

fn css_response(
    bytes: &'static [u8],
) -> (StatusCode, [(HeaderName, &'static str); 2], &'static [u8]) {
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, CONTENT_TYPE_CSS),
            (CACHE_CONTROL, CACHE_CONTROL_IMMUTABLE),
        ],
        bytes,
    )
}

async fn drill_css_handler() -> (StatusCode, [(HeaderName, &'static str); 2], &'static [u8]) {
    css_response(include_bytes!("drill.css"))
}

async fn finished_css_handler() -> (StatusCode, [(HeaderName, &'static str); 2], &'static [u8]) {
    css_response(include_bytes!("finished.css"))
}

async fn not_found_handler() -> (StatusCode, Html<String>) {
    (StatusCode::NOT_FOUND, Html("Not Found".to_string()))
}

async fn file_handler(
    State(state): State<ServerState>,
    Path(path): Path<String>,
) -> impl IntoResponse {
    file_handler_logic(state.directory.clone(), path).await
}

async fn shutdown_signal(shutdown_rx: Receiver<()>) {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    let shutdown = async {
        shutdown_rx.await.ok();
    };

    select! {
        _ = ctrl_c => {
            log::debug!("Received Ctrl+C, shutting down gracefully");
        },
        _ = shutdown => {
            log::debug!("Received shutdown signal, shutting down gracefully");
        },
    }
}

impl ServerConfig {
    fn includes(&self, card: &Card) -> bool {
        self.deck_filter
            .as_ref()
            .is_none_or(|name| card.deck_name() == name)
    }
}

pub(super) fn next_step(cards: &[Card], performances: &Performances) -> Option<Timestamp> {
    cards
        .iter()
        .filter_map(|card| performances.for_card(card).learning_due())
        .min()
}

/// Open another saved session for elapsed learning steps only. Check the
/// server clock and reload progress, even if a stale browser says it's time.
pub(super) fn continue_learning(
    state: &ServerState,
    mutable: &mut MutableState,
    now: Timestamp,
) -> Fallible<()> {
    let performances = mutable.db.performances()?;
    let due = state
        .learning_cards
        .iter()
        .filter(|card| {
            performances
                .for_card(card)
                .learning_due()
                .is_some_and(|at| at <= now)
        })
        .cloned()
        .collect();
    let (cards, cache) = prepare_queue(&performances, due, &state.config)?;
    if !cards.is_empty() {
        mutable.total_cards = cards.len();
        mutable.session_started_at = now;
        mutable.reveal = false;
        mutable.cache = cache;
        mutable.cards = cards;
        mutable.reviews.clear();
        mutable.finished_at = None;
    }
    Ok(())
}

fn prepare_queue(
    performances: &Performances,
    deck: Vec<Card>,
    config: &ServerConfig,
) -> Fallible<(Vec<Card>, Cache)> {
    let mut deck = filter_deck(performances, deck, config);
    if config.shuffle {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        deck = shuffle(deck, &mut TinyRng::from_seed(seed));
    }
    let mut cache = Cache::new();
    for card in &deck {
        cache.insert(card.hash(), performances.for_card(card))?;
    }
    Ok((deck, cache))
}

fn filter_deck(
    performances: &Performances,
    mut deck: Vec<Card>,
    config: &ServerConfig,
) -> Vec<Card> {
    deck.retain(|card| config.includes(card));

    // Apply the new card limit.
    let deck: Vec<Card> = match config.new_card_limit {
        Some(limit) => {
            let mut new_count = 0;
            let mut result = Vec::new();
            for card in deck.into_iter() {
                if performances.for_card(&card).is_new() {
                    if new_count < limit {
                        result.push(card);
                        new_count += 1;
                    }
                } else {
                    result.push(card);
                }
            }
            result
        }
        None => deck,
    };

    let deck = if config.bury_siblings {
        bury_siblings(deck)
    } else {
        deck
    };

    // Apply the card limit.
    match config.card_limit {
        Some(limit) => deck.into_iter().take(limit).collect(),
        None => deck,
    }
}

fn bury_siblings(deck: Vec<Card>) -> Vec<Card> {
    let mut seen_families = HashSet::new();
    let mut result = Vec::new();
    for card in deck.into_iter() {
        if let Some(family) = card.family_hash() {
            if seen_families.contains(&family) {
                continue;
            }
            seen_families.insert(family);
        }
        result.push(card);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use crate::cmd::drill::server::AnswerControls;
    use crate::cmd::drill::server::ServerConfig;
    use crate::cmd::drill::server::filter_deck;
    use crate::db::Database;
    use crate::error::Fallible;
    use crate::types::card::Card;
    use crate::types::card::CardContent;
    use crate::types::card_hash::CardHash;
    use crate::types::date::Date;
    use crate::types::performance::Performance;
    use crate::types::performance::ReviewedPerformance;
    use crate::types::timestamp::Timestamp;

    const ANSWER: &str = "answer";

    fn insert_card(db: &Database, card: &Card, is_new: bool) -> Fallible<()> {
        let now = Timestamp::now();
        db.insert_card(card.hash(), now)?;
        db.update_card_performance(
            card.hash(),
            if is_new {
                Performance::New
            } else {
                Performance::Reviewed(ReviewedPerformance {
                    last_reviewed_at: now,
                    stability: 1.0,
                    difficulty: 1.0,
                    interval_raw: 1.0,
                    interval_days: 1,
                    due_date: Date::today(),
                    review_count: 1,
                    learning: Default::default(),
                })
            },
        )?;
        Ok(())
    }

    fn base_config() -> ServerConfig {
        ServerConfig {
            collection: Default::default(),
            host: "127.0.0.1".to_string(),
            resource_hostname: "localhost".to_string(),
            port: 0,
            session_started_at: Timestamp::now(),
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        }
    }

    /// check `filter_deck` behaviour across a range of decks.
    #[test]
    fn test_filter_deck() -> Fallible<()> {
        struct CaseCard {
            label: String,
            card: Card,
            is_new: bool,
        }

        fn card(label: &'static str, deck: &'static str, is_new: bool) -> CaseCard {
            CaseCard {
                label: label.to_string(),
                card: Card::new(
                    deck.to_string(),
                    PathBuf::from("test.md"),
                    (0, 0),
                    CardContent::new_basic(label, ANSWER),
                ),
                is_new,
            }
        }

        // we can't reuse label for card content for cloze cards, because we need to find right
        // card by label in HashMap later
        fn cloze_card(
            label: &str,
            prompt: &str,
            start: usize,
            deck: &str,
            is_new: bool,
        ) -> CaseCard {
            CaseCard {
                label: label.to_string(),
                card: Card::new(
                    deck.to_string(),
                    PathBuf::from("test.md"),
                    (0, 0),
                    CardContent::new_cloze(prompt, start, start + 1),
                ),
                is_new,
            }
        }

        struct Case {
            name: &'static str,
            cards: Vec<CaseCard>,
            card_limit: Option<usize>,
            new_card_limit: Option<usize>,
            deck_filter: Option<String>,
            bury_siblings: bool,
            /// Labels of the cards expected to survive filtering.
            expected: &'static [&'static str],
        }

        let cases = [
            Case {
                name: "pull all cards",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    card("new", "first", true),
                    cloze_card("cloze", "cloze", 0, "first", false),
                ],
                card_limit: None,
                new_card_limit: None,
                deck_filter: None,
                bury_siblings: false,
                expected: &["first", "second", "new", "cloze"],
            },
            Case {
                name: "pull all cards from specific deck",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    card("new", "first", true),
                ],
                card_limit: None,
                new_card_limit: None,
                deck_filter: Some("first".to_string()),
                bury_siblings: false,
                expected: &["first", "new"],
            },
            Case {
                name: "pull N cards",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    card("third", "third", false),
                ],
                card_limit: Some(2),
                new_card_limit: None,
                deck_filter: None,
                bury_siblings: false,
                expected: &["first", "second"],
            },
            Case {
                name: "pull N new cards",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    card("new", "first", true),
                    card("new2", "first", true),
                    card("new3", "first", true),
                ],
                card_limit: None,
                new_card_limit: Some(2),
                deck_filter: None,
                bury_siblings: false,
                expected: &["first", "second", "new", "new2"],
            },
            Case {
                name: "bury all siblings",
                cards: vec![
                    cloze_card("cloze0", "cloze", 0, "first", false),
                    cloze_card("cloze1", "cloze", 1, "first", false),
                    cloze_card("cloze2", "cloze", 2, "first", false),
                    cloze_card("cloze3", "cloze", 3, "first", false),
                ],
                card_limit: None,
                new_card_limit: None,
                deck_filter: None,
                bury_siblings: true,
                expected: &["cloze0"],
            },
            Case {
                name: "don't bury siblings",
                cards: vec![
                    cloze_card("cloze0", "cloze", 0, "first", false),
                    cloze_card("cloze1", "cloze", 1, "first", false),
                    cloze_card("cloze2", "cloze", 2, "first", false),
                    cloze_card("cloze3", "cloze", 3, "first", false),
                ],
                card_limit: None,
                new_card_limit: None,
                deck_filter: None,
                bury_siblings: false,
                expected: &["cloze0", "cloze1", "cloze2", "cloze3"],
            },
            Case {
                name: "pull N new cards with card limit",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    card("new", "first", true),
                    card("new2", "first", true),
                    card("new3", "first", true),
                    card("third", "third", false),
                    card("fourth", "fourth", false),
                ],
                card_limit: Some(5),
                new_card_limit: Some(2),
                deck_filter: None,
                bury_siblings: false,
                expected: &["first", "second", "new", "new2", "third"],
            },
            Case {
                name: "pull N cards with bury siblings",
                cards: vec![
                    card("first", "first", false),
                    card("second", "second", false),
                    cloze_card("cloze0", "cloze", 0, "first", false),
                    cloze_card("cloze1", "cloze", 1, "first", false),
                    cloze_card("cloze2", "cloze", 2, "first", false),
                    card("third", "third", false),
                    card("new", "first", true),
                    card("new2", "first", true),
                ],
                card_limit: Some(5),
                new_card_limit: None,
                deck_filter: None,
                bury_siblings: true,
                expected: &["first", "second", "cloze0", "third", "new"],
            },
        ];

        for case in cases {
            let db = Database::new(":memory:")?;

            let deck: Vec<Card> = case
                .cards
                .iter()
                .map(|case_card| {
                    insert_card(&db, &case_card.card, case_card.is_new)?;
                    Ok(case_card.card.clone())
                })
                .collect::<Fallible<_>>()?;

            let config = ServerConfig {
                card_limit: case.card_limit,
                deck_filter: case.deck_filter,
                new_card_limit: case.new_card_limit,
                bury_siblings: case.bury_siblings,
                ..base_config()
            };
            let result = filter_deck(&db.performances()?, deck, &config);

            let got: Vec<CardHash> = result.iter().map(|card| card.hash()).collect();

            let by_label: HashMap<String, CardHash> = case
                .cards
                .iter()
                .map(|cc| (cc.label.clone(), cc.card.hash()))
                .collect();

            let want: Vec<CardHash> = case
                .expected
                .iter()
                .map(|l| by_label[&l.to_string()])
                .collect();

            assert_eq!(got, want, "case: {}", case.name);
        }
        Ok(())
    }
}
