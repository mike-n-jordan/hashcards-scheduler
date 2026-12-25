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

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use maud::Markup;
use maud::html;

use crate::cmd::drill::heatmap::render_heatmap;
use crate::cmd::drill::retention::retention_rate;
use crate::cmd::drill::server::AnswerControls;
use crate::cmd::drill::server::next_step;
use crate::cmd::drill::state::MutableState;
use crate::cmd::drill::state::ServerState;
use crate::cmd::drill::template::page_template;
use crate::error::Fallible;
use crate::fsrs::Grade;
use crate::markdown::MarkdownRenderConfig;
use crate::media::resolve::MediaResolverBuilder;
use crate::types::card::Card;
use crate::types::card::CardType;
use crate::types::performance::Performance;
use crate::types::schedule::Schedule;
use crate::types::timestamp::Timestamp;

pub async fn get_handler(State(state): State<ServerState>) -> (StatusCode, Html<String>) {
    let html = match inner(state).await {
        Ok(html) => html,
        Err(e) => page_template(
            html! {
                div.error {
                    h1 { "Error" }
                    p { (e) }
                }
            },
            None,
        ),
    };
    (StatusCode::OK, Html(html.into_string()))
}

async fn inner(state: ServerState) -> Fallible<Markup> {
    let mutable = state.mutable.lock().unwrap();
    let (body, stylesheet) = if mutable.finished_at.is_some() {
        (render_completion_page(&state, &mutable)?, "/finished.css")
    } else {
        (render_session_page(&state, &mutable)?, "/drill.css")
    };
    let html = page_template(body, Some(stylesheet));
    Ok(html)
}

fn render_session_page(state: &ServerState, mutable: &MutableState) -> Fallible<Markup> {
    let Some(card) = mutable.cards.first() else {
        // A failed save can leave the queue empty with reviews still in memory.
        return Ok(retry_save());
    };
    let undo_disabled = mutable.reviews.is_empty();
    let total_cards = mutable.total_cards;
    let cards_done = mutable.total_cards - mutable.cards.len();
    let percent_done = (cards_done * 100).checked_div(total_cards).unwrap_or(100);
    let progress_bar_style = format!("width: {}%;", percent_done);
    log::info!("card={} reveal={}", card.hash(), mutable.reveal);
    let coll_path = state.directory.clone();
    let deck_path = card.relative_file_path(&coll_path)?;
    let config = MarkdownRenderConfig {
        resolver: MediaResolverBuilder::new()
            .with_collection_path(coll_path)?
            .with_deck_path(deck_path)?
            .build()?,
        resource_hostname: state.config.resource_hostname.clone(),
        port: state.config.port,
    };
    let card_content = render_card(card, mutable.reveal, &config)?;
    let card_controls = if mutable.reveal {
        let grades = grade_buttons(
            &card.schedule,
            mutable.cache.get(card.hash())?,
            state.config.answer_controls,
        );
        html! {
            form action="/" method="post" {
                (undo_button(undo_disabled))
                div.spacer {}
                div.grades {
                    (grades)
                }
                div.spacer {}
                (end_button())
            }
        }
    } else {
        html! {
            form action="/" method="post" {
                (undo_button(undo_disabled))
                div.spacer {}
                input id="reveal" type="submit" name="action" value="Reveal" title="Show the answer. Shortcut: space.";
                div.spacer {}
                (end_button())
            }
        }
    };
    let html = html! {
        div.root {
            div.header {
                div.progress-bar {
                    div.progress-fill style=(progress_bar_style) {}
                }
            }
            div.card-container {
                div.card {
                    div.card-header {
                        h1 {
                            (card.deck_name())
                        }
                    }
                    (card_content)
                }
            }
            div.controls {
                (card_controls)
            }
        }
    };
    Ok(html)
}

pub(super) fn retry_save() -> Markup {
    html! {
        div.error {
            h1 { "Could not save this session" }
            p { "Your grades are still in memory. Keep the server running, check the terminal for details and try again." }
            form action="/" method="post" {
                button type="submit" name="action" value="End" { "Retry save" }
            }
        }
    }
}

fn grade_buttons(schedule: &Schedule, before: Performance, controls: AnswerControls) -> Markup {
    let now = Timestamp::now();
    let button = |grade: Grade, label: &str, title: &str| {
        let id = grade.as_str();
        if *schedule == Schedule::default() {
            return html! {
                input id=(id) type="submit" name="action" value=(label) title=(title);
            };
        }
        let delay = if schedule.repeat_immediately(grade) {
            "Again soon".to_owned()
        } else {
            let after = schedule.review(before, grade, now);
            match after.learning.due_at() {
                Some(at) => {
                    let minutes = (at.into_inner() - now.into_inner()).num_minutes();
                    if minutes % 60 == 0 {
                        format!("{} hr", minutes / 60)
                    } else {
                        format!("{minutes} min")
                    }
                }
                None if after.interval_days == 1 => "1 day".to_owned(),
                None => format!("{} days", after.interval_days),
            }
        };
        html! {
            label.timing {
                input id=(id) type="submit" name="action" value=(label) title=(title)
                    aria-label=(format!("{label}, {delay}"));
                small aria-hidden="true" { (delay) }
            }
        }
    };
    html! {
        (button(Grade::Forgot, "Forgot", "Mark card as forgotten. Shortcut: 1."))
        @if controls == AnswerControls::Full {
            (button(Grade::Hard, "Hard", "Mark card as difficult. Shortcut: 2."))
        }
        (button(Grade::Good, "Good", "Mark card as remembered. Shortcut: 3."))
        @if controls == AnswerControls::Full {
            (button(Grade::Easy, "Easy", "Mark card as very easy. Shortcut: 4."))
        }
    }
}

fn render_card(card: &Card, reveal: bool, config: &MarkdownRenderConfig) -> Fallible<Markup> {
    let html = match card.card_type() {
        CardType::Basic => {
            if reveal {
                html! {
                    div .question .rich-text {
                        (card.html_front(config)?)
                    }
                    div .answer .rich-text {
                        (card.html_back(config)?)
                    }
                }
            } else {
                html! {
                    div .question .rich-text {
                        (card.html_front(config)?)
                    }
                    div .answer .rich-text {}
                }
            }
        }
        CardType::Cloze => {
            if reveal {
                html! {
                    div .prompt .rich-text {
                        (card.html_back(config)?)
                    }
                }
            } else {
                html! {
                    div .prompt .rich-text {
                        (card.html_front(config)?)
                    }
                }
            }
        }
    };
    Ok(html! {
        div.card-content {
            (html)
        }
    })
}

const TS_FORMAT: &str = "%Y-%m-%d %H:%M:%S";

fn render_completion_page(state: &ServerState, mutable: &MutableState) -> Fallible<Markup> {
    let total_cards = mutable.total_cards;
    let cards_reviewed = mutable.total_cards - mutable.cards.len();
    let start = mutable.session_started_at.into_inner();
    let end = mutable.finished_at.unwrap().into_inner();
    let duration_s = (end - start).num_seconds();
    let pace: f64 = if cards_reviewed == 0 {
        0.0
    } else {
        duration_s as f64 / cards_reviewed as f64
    };
    let pace = format!("{:.2}", pace);
    let retention_rate = format!("{:.2}%", retention_rate(&mutable.reviews));
    let start_ts = start.format(TS_FORMAT).to_string();
    let end_ts = end.format(TS_FORMAT).to_string();
    let heatmap = render_heatmap(&mutable.db, mutable.session_started_at.date())?;
    let next = if state.learning_cards.is_empty() {
        None
    } else {
        next_step(&state.learning_cards, &mutable.db.performances()?)
    };
    let html = html! {
        div.finished {
            h1 {
                "Session Completed 🎉"
            }
            div.summary {
                "Reviewed "
                (cards_reviewed)
                (if cards_reviewed == 1 { " card in " } else { " cards in " })
                (duration_s)
                (if duration_s == 1 { " second." } else { " seconds." })
            }
            @if let Some(at) = next {
                @let wait = (at.into_inner() - Timestamp::now().into_inner()).num_milliseconds().max(0);
                form.learning-next action="/" method="post" {
                    div {
                        strong id="learning-status" aria-live="polite" {
                            @if wait == 0 { "Learning cards are ready" }
                            @else { "Next learning step" }
                        }
                        time datetime=(at) { (at.into_inner().format(TS_FORMAT)) }
                    }
                    button type="submit" name="action" value="Continue" data-wait-ms=(wait) { "Continue learning" }
                }
            }
            h2 {
                "Session Stats"
            }
            div.stats {
                table {
                    tbody {
                        tr {
                            td .key { "Total Cards" }
                            td .val { (total_cards) }
                        }
                        tr {
                            td .key { "Cards Reviewed" }
                            td .val { (cards_reviewed) }
                        }
                        tr {
                            td .key { "Started" }
                            td .val { (start_ts) }
                        }
                        tr {
                            td .key { "Finished" }
                            td .val { (end_ts) }
                        }
                        tr {
                            td .key { "Duration (seconds)" }
                            td .val { (duration_s) }
                        }
                        tr {
                            td .key { "Pace (s/card)" }
                            td .val { (pace) }
                        }
                        tr {
                            td .key { "Retention Rate" }
                            td .val { (retention_rate) }
                        }
                    }
                }
            }
            h2 {
                "Last 12 Weeks"
            }
            (heatmap)
            div.shutdown-container {
                form action="/" method="post" {
                    input #shutdown .shutdown-button type="submit" name="action" value="Shutdown" title="Shut down the server";
                }
            }
        }
    };
    Ok(html)
}

fn undo_button(disabled: bool) -> Markup {
    if disabled {
        html! {
            input id="undo" type="submit" name="action" value="Undo" disabled;
        }
    } else {
        html! {
            input id="undo" type="submit" name="action" value="Undo" title="Undo last action. Shortcut: u.";
        }
    }
}

fn end_button() -> Markup {
    html! {
        input id="end" type="submit" name="action" value="End" title="End the session (changes are saved)";
    }
}
