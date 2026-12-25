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

use rusqlite::Connection;
use rusqlite::OptionalExtension;
use rusqlite::Params;
use rusqlite::Row;
use rusqlite::Transaction;
use rusqlite::config::DbConfig;
use rusqlite::params;

use crate::error::Fallible;
use crate::error::fail;
use crate::fsrs::Grade;
use crate::types::card::Card;
use crate::types::card_hash::CardHash;
use crate::types::date::Date;
use crate::types::performance::Performance;
use crate::types::performance::ReviewedPerformance;
use crate::types::schedule::Learning;
use crate::types::timestamp::Timestamp;

pub struct Database {
    conn: Connection,
}

pub struct ReviewRecord {
    pub card_hash: CardHash,
    pub reviewed_at: Timestamp,
    pub grade: Grade,
    pub stability: f64,
    pub difficulty: f64,
    pub interval_raw: f64,
    pub interval_days: i64,
    pub due_date: Date,
    pub learning: Learning,
}

pub struct SessionRow {
    pub session_id: i64,
    pub started_at: Timestamp,
    pub ended_at: Timestamp,
}

pub struct ReviewRow {
    pub review_id: i64,
    pub data: ReviewRecord,
}

/// A single snapshot for drill, due and browse. A card may have been added
/// to the Markdown collection since the last session.
pub struct Performances(HashMap<CardHash, Performance>);

impl Performances {
    pub fn for_card(&self, card: &Card) -> Performance {
        let saved = self
            .0
            .get(&card.hash())
            .copied()
            .unwrap_or(Performance::New);
        card.schedule.effective(saved)
    }

    pub fn contains(&self, hash: CardHash) -> bool {
        self.0.contains_key(&hash)
    }
}

fn read_learning(row: &Row) -> rusqlite::Result<Learning> {
    let present: Option<i64> = row.get("learning_id")?;
    let index: Option<u32> = row.get("step_index")?;
    Ok(match (present, index) {
        (None, _) => Learning::Unscheduled,
        (Some(_), None) => Learning::Graduated,
        (Some(_), Some(index)) => Learning::Step {
            index: index as usize,
            due_at: row.get("due_at")?,
        },
    })
}

fn read_performance(row: &Row) -> rusqlite::Result<Performance> {
    let last_reviewed_at: Option<Timestamp> = row.get("last_reviewed_at")?;
    match last_reviewed_at {
        None => Ok(Performance::New),
        Some(last_reviewed_at) => Ok(Performance::Reviewed(ReviewedPerformance {
            last_reviewed_at,
            stability: row.get("stability")?,
            difficulty: row.get("difficulty")?,
            interval_raw: row.get("interval_raw")?,
            interval_days: row.get("interval_days")?,
            due_date: row.get("due_date")?,
            review_count: row.get::<_, u32>("review_count")? as usize,
            learning: read_learning(row)?,
        })),
    }
}

impl Database {
    /// Create or open a database handle at the given path. If the file does
    /// not exist, a new database is created and the tables are created.
    pub fn new(database_path: &str) -> Fallible<Self> {
        let mut conn = Connection::open(database_path)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, true)?;
        {
            let tx = conn.transaction()?;
            if !probe_schema_exists(&tx)? {
                tx.execute_batch(include_str!("schema.sql"))?;
                tx.commit()?;
            }
        }
        Ok(Self { conn })
    }

    /// Insert a new card in the database.
    ///
    /// If a card with the given hash exists, returns an error.
    pub fn insert_card(&self, card_hash: CardHash, added_at: Timestamp) -> Fallible<()> {
        if self.card_exists(card_hash)? {
            return fail("Card already exists");
        }
        let sql = "insert into cards (card_hash, added_at, review_count) values (?, ?, 0);";
        self.conn.execute(sql, params![card_hash, added_at])?;
        Ok(())
    }

    /// Return the set of all card hashes in the database.
    pub fn card_hashes(&self) -> Fallible<HashSet<CardHash>> {
        let sql = "select card_hash from cards;";
        let mut stmt = self.conn.prepare(sql)?;
        let card_iter = stmt.query_map([], |row| {
            let card_hash: CardHash = row.get(0)?;
            Ok(card_hash)
        })?;
        let mut card_hashes = HashSet::new();
        for card in card_iter {
            card_hashes.insert(card?);
        }
        Ok(card_hashes)
    }

    // Keep read-only operations on existing 0.5.0 collections free of migrations.
    fn card_query(&self) -> Fallible<&'static str> {
        if self.conn.table_exists(None, "learning_reviews")? {
            Ok(
                "select c.*, l.review_id as learning_id, l.step_index, l.due_at
                from cards c left join learning_reviews l on l.review_id = (
                    select max(r.review_id) from reviews r
                    where r.card_hash = c.card_hash and r.reviewed_at = c.last_reviewed_at
                )",
            )
        } else {
            Ok("select c.*, null as learning_id, null as step_index, null as due_at from cards c")
        }
    }

    pub fn performances(&self) -> Fallible<Performances> {
        let mut stmt = self.conn.prepare(self.card_query()?)?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get("card_hash")?, read_performance(row)?))
        })?;
        Ok(Performances(rows.collect::<rusqlite::Result<_>>()?))
    }

    pub fn get_card_performance_opt(&self, card_hash: CardHash) -> Fallible<Option<Performance>> {
        let sql = format!("{} where c.card_hash = ?", self.card_query()?);
        Ok(self
            .conn
            .query_row(&sql, [card_hash], read_performance)
            .optional()?)
    }

    #[cfg(test)]
    /// Get a card's performance information. If the card does not exist,
    /// returns an error.
    pub fn get_card_performance(&self, card_hash: CardHash) -> Fallible<Performance> {
        match self.get_card_performance_opt(card_hash)? {
            Some(performance) => Ok(performance),
            None => fail(format!(
                "No performance data found for card with hash {card_hash}"
            )),
        }
    }

    #[cfg(test)]
    /// Seed test data without inserting a review.
    ///
    /// If no card with the given hash exists, returns an error.
    pub fn update_card_performance(
        &self,
        card_hash: CardHash,
        performance: Performance,
    ) -> Fallible<()> {
        if !self.card_exists(card_hash)? {
            return fail("Card not found");
        }
        let (
            last_reviewed_at,
            stability,
            difficulty,
            interval_raw,
            interval_days,
            due_date,
            review_count,
        ) = match performance {
            Performance::New => (None, None, None, None, None, None, 0),
            Performance::Reviewed(rp) => (
                Some(rp.last_reviewed_at),
                Some(rp.stability),
                Some(rp.difficulty),
                Some(rp.interval_raw),
                Some(rp.interval_days as i32),
                Some(rp.due_date),
                rp.review_count as i32,
            ),
        };
        let sql = "update cards set last_reviewed_at = ?, stability = ?, difficulty = ?, interval_raw = ?, interval_days = ?, due_date = ?, review_count = ? where card_hash = ?;";
        let params = params![
            last_reviewed_at,
            stability,
            difficulty,
            interval_raw,
            interval_days,
            due_date,
            review_count,
            card_hash
        ];
        self.conn.execute(sql, params)?;
        Ok(())
    }

    /// Save history, step timing and the card snapshot in one transaction.
    /// Only graded cards change, including when ending a session early.
    pub fn save_session(
        &mut self,
        started_at: Timestamp,
        ended_at: Timestamp,
        reviews: Vec<ReviewRecord>,
    ) -> Fallible<()> {
        let tx = self.conn.transaction()?;
        let sql = "insert into sessions (started_at, ended_at) values (?, ?) returning session_id;";
        let session_id: i64 = tx.query_row(sql, params![started_at, ended_at], |row| row.get(0))?;
        if reviews.iter().any(|r| r.learning != Learning::Unscheduled) {
            tx.execute_batch(include_str!("learning.sql"))?;
        }
        for review in reviews {
            let sql = "insert into reviews (session_id, card_hash, reviewed_at, grade, stability, difficulty, interval_raw, interval_days, due_date) values (?, ?, ?, ?, ?, ?, ?, ?, ?);";
            tx.execute(
                sql,
                params![
                    session_id,
                    review.card_hash,
                    review.reviewed_at,
                    review.grade,
                    review.stability,
                    review.difficulty,
                    review.interval_raw,
                    review.interval_days as i32,
                    review.due_date
                ],
            )?;
            if review.learning != Learning::Unscheduled {
                tx.execute(
                    "insert into learning_reviews (review_id, step_index, due_at) values (?, ?, ?)",
                    params![
                        tx.last_insert_rowid(),
                        review.learning.index().map(|i| i as i64),
                        review.learning.due_at()
                    ],
                )?;
            }
            tx.execute(
                "update cards set last_reviewed_at = ?, stability = ?, difficulty = ?,
                    interval_raw = ?, interval_days = ?, due_date = ?, review_count = review_count + 1
                 where card_hash = ?",
                params![
                    review.reviewed_at, review.stability, review.difficulty, review.interval_raw,
                    review.interval_days, review.due_date, review.card_hash,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete a set of cards.
    pub fn delete_cards(&mut self, cards: &[CardHash]) -> Fallible<()> {
        let tx = self.conn.transaction()?;
        for card_hash in cards {
            let sql = "delete from reviews where card_hash = ?;";
            tx.execute(sql, params![card_hash])?;
            let sql = "delete from cards where card_hash = ?;";
            tx.execute(sql, params![card_hash])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Does a card with the given hash exist?
    fn card_exists(&self, card_hash: CardHash) -> Fallible<bool> {
        let sql = "select count(*) from cards where card_hash = ?;";
        let count: i64 = self.conn.query_row(sql, [card_hash], |row| row.get(0))?;
        Ok(count > 0)
    }

    /// Count the number of reviews performed in the given date.
    pub fn count_reviews_in_date(&self, date: Date) -> Fallible<usize> {
        let sql = "select count(*) from reviews where substr(reviewed_at, 1, 10) = ?;";
        let count: i64 = self.conn.query_row(sql, params![date], |row| row.get(0))?;
        Ok(count as usize)
    }

    /// Count the number of reviews performed on each date in the given closed
    /// range, returning a map from date to count. Dates with no reviews are not
    /// in the map.
    pub fn review_counts_in_range(&self, start: Date, end: Date) -> Fallible<HashMap<Date, usize>> {
        let sql = "
            select
                substr(reviewed_at, 1, 10) as d,
                count(*) from reviews
            where
                substr(reviewed_at, 1, 10) >= ?
                and
                substr(reviewed_at, 1, 10) <= ?
            group by d;
        ";
        let mut stmt = self.conn.prepare(sql)?;
        let mut rows = stmt.query(params![start, end])?;
        let mut counts: HashMap<Date, usize> = HashMap::new();
        while let Some(row) = rows.next()? {
            let date: Date = row.get(0)?;
            let count: i64 = row.get(1)?;
            counts.insert(date, count as usize);
        }
        Ok(counts)
    }

    /// Get the list of all sessions in the database.
    pub fn get_all_sessions(&self) -> Fallible<Vec<SessionRow>> {
        let sql = "select session_id, started_at, ended_at from sessions order by started_at;";
        let mut stmt = self.conn.prepare(sql)?;
        let session_iter = stmt.query_map([], |row| {
            Ok(SessionRow {
                session_id: row.get(0)?,
                started_at: row.get(1)?,
                ended_at: row.get(2)?,
            })
        })?;
        let mut sessions = Vec::new();
        for session in session_iter {
            sessions.push(session?);
        }
        Ok(sessions)
    }

    pub fn get_reviews_for_card(&self, card_hash: CardHash) -> Fallible<Vec<ReviewRow>> {
        self.reviews("r.card_hash = ?", [card_hash])
    }

    pub fn get_reviews_for_session(&self, session_id: i64) -> Fallible<Vec<ReviewRow>> {
        self.reviews("r.session_id = ?", [session_id])
    }

    fn reviews(&self, filter: &'static str, params: impl Params) -> Fallible<Vec<ReviewRow>> {
        let query = if self.conn.table_exists(None, "learning_reviews")? {
            "select r.*, l.review_id as learning_id, l.step_index, l.due_at
             from reviews r left join learning_reviews l on l.review_id = r.review_id"
        } else {
            "select r.*, null as learning_id, null as step_index, null as due_at from reviews r"
        };
        let sql = format!("{query} where {filter} order by r.reviewed_at, r.review_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params, |row| {
            Ok(ReviewRow {
                review_id: row.get("review_id")?,
                data: ReviewRecord {
                    card_hash: row.get("card_hash")?,
                    reviewed_at: row.get("reviewed_at")?,
                    grade: row.get("grade")?,
                    stability: row.get("stability")?,
                    difficulty: row.get("difficulty")?,
                    interval_raw: row.get("interval_raw")?,
                    interval_days: row.get("interval_days")?,
                    due_date: row.get("due_date")?,
                    learning: read_learning(row)?,
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn probe_schema_exists(tx: &Transaction) -> Fallible<bool> {
    let sql = "select count(*) from sqlite_master where type='table' AND name=?;";
    let count: i64 = tx.query_row(sql, ["cards"], |row| row.get(0))?;
    Ok(count > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsrs::Grade;
    use crate::types::performance::ReviewedPerformance;

    fn make_record(card_hash: CardHash, at: Timestamp, learning: Learning) -> ReviewRecord {
        let due_date = learning.due_at().unwrap_or(at).date();
        ReviewRecord {
            card_hash,
            reviewed_at: at,
            grade: Grade::Good,
            stability: 3.17,
            difficulty: 5.28,
            interval_raw: 3.17,
            interval_days: (due_date.into_inner() - at.date().into_inner()).num_days(),
            due_date,
            learning,
        }
    }

    #[test]
    fn learning_is_optional_and_survives_reopen_graduation_and_deletion() -> Fallible<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hashcards.db").display().to_string();
        let card = CardHash::hash_bytes(b"one");
        let at = Timestamp::try_from("2026-01-01T23:59:00.001".to_string())?;
        let due_at = Timestamp::new(at.into_inner() + chrono::Duration::minutes(5));
        let step = Learning::Step { index: 1, due_at };
        let mut db = Database::new(&path)?;
        db.insert_card(card, at)?;
        let before = Timestamp::new(at.into_inner() - chrono::Duration::days(1));
        db.save_session(
            before,
            before,
            vec![make_record(card, before, Learning::Unscheduled)],
        )?;
        assert!(!db.conn.table_exists(None, "learning_reviews")?);
        db.save_session(at, at, vec![make_record(card, at, step)])?;
        drop(db);

        let mut db = Database::new(&path)?;
        let p = db.get_card_performance(card)?;
        assert_eq!(p, db.performances()?.0[&card]);
        assert_eq!(p.learning_due(), Some(due_at));
        assert!(!p.is_due(at));
        assert!(p.is_due(due_at));
        db.save_session(
            due_at,
            due_at,
            vec![make_record(card, due_at, Learning::Graduated)],
        )?;
        drop(db);

        let mut db = Database::new(&path)?;
        let Performance::Reviewed(p) = db.get_card_performance(card)? else {
            panic!()
        };
        assert_eq!(p.review_count, 3);
        assert_eq!(p.learning, Learning::Graduated);
        let history = db.get_reviews_for_card(card)?;
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].data.learning, Learning::Unscheduled);
        assert_eq!(history[1].data.learning, step);
        assert_eq!(history[2].data.learning, Learning::Graduated);
        assert_eq!(db.get_reviews_for_session(2)?[0].data.learning, step);
        db.delete_cards(&[card])?;
        let remaining: i64 =
            db.conn
                .query_row("select count(*) from learning_reviews", [], |r| r.get(0))?;
        assert_eq!(remaining, 0);
        Ok(())
    }

    #[test]
    fn later_stock_review_does_not_inherit_a_stale_timer() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let hash = CardHash::hash_bytes(b"one");
        let at = Timestamp::now();
        db.insert_card(hash, at)?;
        let due_at = Timestamp::new(at.into_inner() + chrono::Duration::minutes(5));
        let step = Learning::Step { index: 1, due_at };
        db.save_session(at, at, vec![make_record(hash, at, step)])?;
        let after = Timestamp::new(at.into_inner() + chrono::Duration::minutes(1));
        db.save_session(
            after,
            after,
            vec![make_record(hash, after, Learning::Unscheduled)],
        )?;
        assert_eq!(db.get_card_performance(hash)?.learning_due(), None);
        assert_eq!(db.get_reviews_for_card(hash)?[0].data.learning, step);
        Ok(())
    }

    #[test]
    fn failed_session_rolls_back_reviews_timers_and_card_progress() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let at = Timestamp::now();
        let valid = CardHash::hash_bytes(b"valid");
        let missing = CardHash::hash_bytes(b"missing");
        db.insert_card(valid, at)?;
        let step = Learning::Step {
            index: 0,
            due_at: at,
        };
        let reviews = vec![make_record(valid, at, step), make_record(missing, at, step)];
        assert!(db.save_session(at, at, reviews).is_err());
        assert_eq!(db.get_card_performance(valid)?, Performance::New);
        assert!(db.get_all_sessions()?.is_empty());
        assert!(db.get_reviews_for_card(valid)?.is_empty());
        assert!(!db.conn.table_exists(None, "learning_reviews")?);
        Ok(())
    }

    #[test]
    fn test_probe_schema_exists() -> Fallible<()> {
        let mut conn = Connection::open_in_memory()?;
        let tx = conn.transaction()?;
        assert!(!probe_schema_exists(&tx)?);
        Ok(())
    }

    /// Insert a card, and see that its hash is returned by `card_hashes`, and
    /// that `get_card_performance` returns an initial empty performance, and
    /// `due_today` returns it since it's new.
    #[test]
    fn test_insert_card() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        db.insert_card(card_hash, now)?;
        let hashes = db.card_hashes()?;
        assert!(hashes.contains(&card_hash));
        let performance = db.get_card_performance(card_hash)?;
        assert_eq!(performance, Performance::New);
        assert!(db.performances()?.0[&card_hash].is_due(now));
        Ok(())
    }

    /// Inserting a card twice returns an error.
    #[test]
    fn test_insert_twice() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        db.insert_card(card_hash, now)?;
        let result = db.insert_card(card_hash, now);
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(err.to_string(), "error: Card already exists");
        Ok(())
    }

    /// Updating a card's performance, and checking that `get_card_performance`
    /// works and that `due_today` returns the card.
    #[test]
    fn test_update_performance() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        db.insert_card(card_hash, now)?;
        let performance = Performance::Reviewed(ReviewedPerformance {
            last_reviewed_at: now,
            stability: 2.0,
            difficulty: 2.0,
            interval_raw: 1.0,
            interval_days: 1,
            due_date: now.date(),
            review_count: 1,
            learning: Default::default(),
        });
        db.update_card_performance(card_hash, performance)?;
        let fetched_performance = db.get_card_performance(card_hash)?;
        assert_eq!(fetched_performance, performance);
        assert!(db.performances()?.0[&card_hash].is_due(now));
        Ok(())
    }

    /// A forgotten reviewed card is persisted as due today and is selected
    /// when a later session queries today's due cards.
    #[test]
    fn test_forgotten_reviewed_card_is_due_in_later_same_day_session() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        let three_days = chrono::Duration::days(3);
        db.insert_card(card_hash, now)?;

        let previous = ReviewedPerformance {
            last_reviewed_at: Timestamp::new(now.into_inner() - three_days),
            stability: 3.17,
            difficulty: 5.28,
            interval_raw: 3.17,
            interval_days: 3,
            due_date: now.date(),
            review_count: 1,
            learning: Default::default(),
        };
        let forgotten = crate::types::performance::update_performance(
            Performance::Reviewed(previous),
            Grade::Forgot,
            now,
        );
        db.update_card_performance(card_hash, Performance::Reviewed(forgotten))?;

        assert_eq!(forgotten.interval_days, 0);
        assert_eq!(forgotten.due_date, now.date());
        let perf = db.performances()?.0[&card_hash];
        assert!(perf.is_due(now));
        let tomorrow = Timestamp::new(now.into_inner() + chrono::Duration::days(1));
        assert!(perf.is_due(tomorrow));
        Ok(())
    }

    /// `get_card_performance` fails if the card does not exist.
    #[test]
    fn test_get_performance_nonexistent() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let result = db.get_card_performance(card_hash);
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(
            err.to_string(),
            format!("error: No performance data found for card with hash {card_hash}")
        );
        Ok(())
    }

    /// `update_card_performance` fails if the card does not exist.
    #[test]
    fn test_update_performance_nonexistent() -> Fallible<()> {
        let db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let performance = Performance::New;
        let result = db.update_card_performance(card_hash, performance);
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(err.to_string(), "error: Card not found");
        Ok(())
    }

    /// Save history, step timing and the card snapshot in one transaction.
    /// Only graded cards change, including when ending a session early.
    #[test]
    fn test_save_session() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        db.insert_card(card_hash, now)?;
        let review = ReviewRecord {
            card_hash,
            reviewed_at: now,
            grade: Grade::Good,
            stability: 2.0,
            difficulty: 2.0,
            interval_raw: 1.0,
            interval_days: 1,
            due_date: now.date(),
            learning: Default::default(),
        };
        db.save_session(now, now, vec![review])?;

        let sessions = db.get_all_sessions()?;
        assert_eq!(sessions.len(), 1);
        let session = &sessions[0];
        assert_eq!(session.started_at, now);
        assert_eq!(session.ended_at, now);
        let reviews = db.get_reviews_for_session(session.session_id)?;
        assert_eq!(reviews.len(), 1);
        let fetched_review = &reviews[0];
        assert_eq!(fetched_review.data.card_hash, card_hash);
        assert_eq!(fetched_review.data.reviewed_at, now);
        assert_eq!(fetched_review.data.grade, Grade::Good);
        assert_eq!(fetched_review.data.stability, 2.0);
        assert_eq!(fetched_review.data.difficulty, 2.0);
        assert_eq!(fetched_review.data.interval_raw, 1.0);
        assert_eq!(fetched_review.data.interval_days, 1);
        assert_eq!(fetched_review.data.due_date, now.date());
        Ok(())
    }

    /// `get_reviews_for_card` returns only the reviews for the given card,
    /// ordered from least to most recent.
    #[test]
    fn test_get_reviews_for_card() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let card_a = CardHash::hash_bytes(b"a");
        let card_b = CardHash::hash_bytes(b"b");
        let day1 = Timestamp::try_from("2026-05-20T09:00:00.000".to_string())?;
        let day2 = Timestamp::try_from("2026-05-22T09:00:00.000".to_string())?;
        db.insert_card(card_a, day1)?;
        db.insert_card(card_b, day1)?;
        let mk = |card_hash: CardHash, ts: Timestamp| ReviewRecord {
            card_hash,
            reviewed_at: ts,
            grade: Grade::Good,
            stability: 1.0,
            difficulty: 1.0,
            interval_raw: 0.0,
            interval_days: 0,
            due_date: ts.date(),
            learning: Default::default(),
        };
        db.save_session(day1, day1, vec![mk(card_a, day1), mk(card_b, day1)])?;
        db.save_session(day2, day2, vec![mk(card_a, day2)])?;

        let reviews = db.get_reviews_for_card(card_a)?;
        assert_eq!(reviews.len(), 2);
        assert_eq!(reviews[0].data.reviewed_at, day1);
        assert_eq!(reviews[1].data.reviewed_at, day2);
        assert!(reviews.iter().all(|r| r.data.card_hash == card_a));
        Ok(())
    }

    /// `review_counts_in_range` returns review counts grouped by date.
    #[test]
    fn test_review_counts_in_range() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let day1 = Timestamp::try_from("2026-05-20T09:00:00.000".to_string())?;
        let day2_a = Timestamp::try_from("2026-05-22T08:00:00.000".to_string())?;
        let day2_b = Timestamp::try_from("2026-05-22T20:00:00.000".to_string())?;
        let day3 = Timestamp::try_from("2026-05-24T12:00:00.000".to_string())?;
        db.insert_card(card_hash, day1)?;
        let mk = |ts: Timestamp| ReviewRecord {
            card_hash,
            reviewed_at: ts,
            grade: Grade::Good,
            stability: 1.0,
            difficulty: 1.0,
            interval_raw: 0.0,
            interval_days: 0,
            due_date: ts.date(),
            learning: Default::default(),
        };
        db.save_session(day1, day1, vec![mk(day1)])?;
        db.save_session(day2_a, day2_b, vec![mk(day2_a), mk(day2_b)])?;
        db.save_session(day3, day3, vec![mk(day3)])?;

        // Whole range: all three days.
        let counts = db.review_counts_in_range(
            Date::try_from("2026-05-20".to_string())?,
            Date::try_from("2026-05-24".to_string())?,
        )?;
        assert_eq!(counts.len(), 3);
        assert_eq!(counts[&Date::try_from("2026-05-20".to_string())?], 1);
        assert_eq!(counts[&Date::try_from("2026-05-22".to_string())?], 2);
        assert_eq!(counts[&Date::try_from("2026-05-24".to_string())?], 1);

        // Narrower range: excludes endpoints outside the window.
        let counts = db.review_counts_in_range(
            Date::try_from("2026-05-21".to_string())?,
            Date::try_from("2026-05-23".to_string())?,
        )?;
        assert_eq!(counts.len(), 1);
        assert_eq!(counts[&Date::try_from("2026-05-22".to_string())?], 2);
        Ok(())
    }

    /// Delete a card and see that it is gone.
    #[test]
    fn test_delete_card() -> Fallible<()> {
        let mut db = Database::new(":memory:")?;
        let card_hash = CardHash::hash_bytes(b"a");
        let now = Timestamp::now();
        db.insert_card(card_hash, now)?;
        db.delete_cards(&[card_hash])?;
        let result = db.get_card_performance(card_hash);
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(
            err.to_string(),
            format!("error: No performance data found for card with hash {card_hash}")
        );
        Ok(())
    }
}
