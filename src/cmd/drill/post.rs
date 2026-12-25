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

use axum::Form;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Html;
use axum::response::IntoResponse;
use axum::response::Redirect;
use axum::response::Response;
use maud::DOCTYPE;
use maud::html;
use serde::Deserialize;

use crate::cmd::drill::get::retry_save;
use crate::cmd::drill::server::continue_learning;
use crate::cmd::drill::state::MutableState;
use crate::cmd::drill::state::Review;
use crate::cmd::drill::state::ServerState;
use crate::cmd::drill::template::page_template;
use crate::db::ReviewRecord;
use crate::error::Fallible;
use crate::fsrs::Grade;
use crate::types::card::Card;
use crate::types::card_hash::CardHash;
use crate::types::performance::Performance;
use crate::types::timestamp::Timestamp;

#[derive(Debug, Deserialize)]
enum Action {
    Reveal,
    Undo,
    End,
    Forgot,
    Hard,
    Good,
    Easy,
    Continue,
    Shutdown,
}

impl Action {
    pub fn grade(&self) -> Grade {
        match self {
            Action::Forgot => Grade::Forgot,
            Action::Hard => Grade::Hard,
            Action::Good => Grade::Good,
            Action::Easy => Grade::Easy,
            _ => panic!("Action does not correspond to a grade"),
        }
    }
}

#[derive(Deserialize)]
pub struct FormData {
    action: Action,
}

pub async fn post_handler(
    State(state): State<ServerState>,
    Form(form): Form<FormData>,
) -> Response {
    match action_handler(state, form.action) {
        Ok(response) => response,
        Err(e) => {
            log::error!("{e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not update the drill. Check the terminal and return to the session.",
            )
                .into_response()
        }
    }
}

fn action_handler(state: ServerState, action: Action) -> Fallible<Response> {
    let mut mutable = state.mutable.lock().unwrap();
    // A resubmitted form must not grade or save the completed session twice.
    if mutable.finished_at.is_some() && !matches!(action, Action::Continue | Action::Shutdown) {
        return Ok(Redirect::to("/").into_response());
    }
    match action {
        Action::Reveal => {
            if !mutable.reveal && !mutable.cards.is_empty() {
                mutable.reveal = true;
            }
        }
        Action::Undo => {
            if let Some(last_review) = mutable.reviews.pop() {
                if last_review.should_repeat() {
                    // Remove the card from the back of the queue.
                    mutable.cards.pop();
                }
                let card: Card = last_review.card;
                let hash: CardHash = card.hash();
                mutable.cards.insert(0, card);
                // There may already have been an earlier grade for this card.
                mutable.cache.update(hash, last_review.before)?;
                mutable.reveal = false;
            }
        }
        Action::End => {
            return Ok(finish_session(&mut mutable));
        }
        Action::Continue => {
            if mutable.finished_at.is_some() {
                continue_learning(&state, &mut mutable, Timestamp::now())?;
            }
        }
        Action::Shutdown => {
            // Only allow shutdown if session is finished
            if mutable.finished_at.is_some() {
                // Release the lock before sending shutdown signal.
                drop(mutable);
                let mut shutdown_tx = state.shutdown_tx.lock().unwrap();
                // Since this is a one-shot channel, `send()` linearly consumes
                // `tx`. Therefore we have to mutate the cell and put a `None`
                // in its place using the `take()` method.
                if let Some(tx) = shutdown_tx.take() {
                    let _ = tx.send(());
                }
                // A redirect or an external stylesheet would need a new connection.
                let page = html! {
                    (DOCTYPE)
                    html lang="en" {
                        head {
                            meta charset="utf-8";
                            meta name="viewport" content="width=device-width, initial-scale=1";
                            title { "Hashcards — Server stopped" }
                            style { "html { color-scheme: light dark } body { margin: 15vh auto; padding: 1rem; text-align: center; font: 1.1rem system-ui, sans-serif }" }
                        }
                        body {
                            h1 { "Server stopped" }
                            p { "Your session is saved. You can close this tab." }
                        }
                    }
                };
                return Ok(Html(page.into_string()).into_response());
            }
        }
        Action::Forgot | Action::Hard | Action::Good | Action::Easy => {
            if mutable.reveal && !mutable.cards.is_empty() {
                let reviewed_at: Timestamp = Timestamp::now();
                let card: Card = mutable.cards.remove(0);
                let hash: CardHash = card.hash();
                let grade: Grade = action.grade();
                let before = mutable.cache.get(hash)?;
                let after = card.schedule.review(before, grade, reviewed_at);
                let review = Review {
                    card,
                    grade,
                    before,
                    after,
                };
                mutable.cache.update(hash, Performance::Reviewed(after))?;
                if review.should_repeat() {
                    mutable.cards.push(review.card.clone());
                }
                mutable.reviews.push(review);
                mutable.reveal = false;

                // Was this the last card?
                if mutable.cards.is_empty() {
                    return Ok(finish_session(&mut mutable));
                }
            }
        }
    }
    Ok(Redirect::to("/").into_response())
}

fn finish_session(mutable: &mut MutableState) -> Response {
    log::debug!("Session completed");
    let session_ended_at = Timestamp::now();
    let reviews: Vec<ReviewRecord> = mutable.reviews.iter().map(Review::record).collect();
    if let Err(e) = mutable
        .db
        .save_session(mutable.session_started_at, session_ended_at, reviews)
    {
        log::error!("{e}");
        let body = page_template(retry_save(), None);
        return (StatusCode::INTERNAL_SERVER_ERROR, Html(body.into_string())).into_response();
    }
    mutable.finished_at = Some(session_ended_at);
    Redirect::to("/").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_action_grade() {
        assert_eq!(Action::Forgot.grade(), Grade::Forgot);
        assert_eq!(Action::Hard.grade(), Grade::Hard);
        assert_eq!(Action::Good.grade(), Grade::Good);
        assert_eq!(Action::Easy.grade(), Grade::Easy);
    }
}
