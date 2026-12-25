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

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;

use tokio::sync::oneshot::Sender;

use crate::cmd::drill::cache::Cache;
use crate::cmd::drill::server::ServerConfig;
use crate::db::Database;
use crate::db::ReviewRecord;
use crate::fsrs::Grade;
use crate::types::card::Card;
use crate::types::performance::Performance;
use crate::types::performance::ReviewedPerformance;
use crate::types::timestamp::Timestamp;

#[derive(Clone)]
pub struct ServerState {
    pub config: Arc<ServerConfig>,
    pub learning_cards: Arc<Vec<Card>>,
    pub directory: PathBuf,
    pub macros: Vec<(String, String)>,
    pub mutable: Arc<Mutex<MutableState>>,
    pub shutdown_tx: Arc<Mutex<Option<Sender<()>>>>,
}

pub struct MutableState {
    pub total_cards: usize,
    pub session_started_at: Timestamp,
    pub reveal: bool,
    pub db: Database,
    pub cache: Cache,
    pub cards: Vec<Card>,
    pub reviews: Vec<Review>,
    pub finished_at: Option<Timestamp>,
}

pub struct Review {
    pub card: Card,
    pub grade: Grade,
    pub before: Performance,
    pub after: ReviewedPerformance,
}

impl Review {
    pub fn should_repeat(&self) -> bool {
        self.card.schedule.repeat_immediately(self.grade)
    }

    pub fn record(&self) -> ReviewRecord {
        ReviewRecord {
            card_hash: self.card.hash(),
            reviewed_at: self.after.last_reviewed_at,
            grade: self.grade,
            stability: self.after.stability,
            difficulty: self.after.difficulty,
            interval_raw: self.after.interval_raw,
            interval_days: self.after.interval_days,
            due_date: self.after.due_date,
            learning: self.after.learning,
        }
    }
}
