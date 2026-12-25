// SPDX-License-Identifier: Apache-2.0

//! Deck-specific timing. FSRS always tracks memory and the raw interval.
//! Only the next review time and the drill queue depend on these settings.

use chrono::Duration;
use serde::Deserialize;

use crate::error::Fallible;
use crate::error::fail;
use crate::fsrs::Grade;
use crate::types::date::Date;
use crate::types::performance::MAX_INTERVAL;
use crate::types::performance::Performance;
use crate::types::performance::ReviewedPerformance;
use crate::types::performance::update_performance;
use crate::types::timestamp::Timestamp;

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Schedule {
    maximum_interval_days: Option<u16>,
    learning_steps_minutes: Vec<u32>,
    graduating_interval_days: Option<u16>,
    easy_interval_days: Option<u16>,
    interval_modifier: Option<f64>,
}

/// A missing record means that this card hasn't used a learning schedule yet.
/// Retain graduation explicitly to distinguish it from a pre-existing review.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Learning {
    #[default]
    Unscheduled,
    Step {
        index: usize,
        due_at: Timestamp,
    },
    Graduated,
}

impl Learning {
    pub fn due_at(self) -> Option<Timestamp> {
        match self {
            Self::Step { due_at, .. } => Some(due_at),
            _ => None,
        }
    }

    pub fn index(self) -> Option<usize> {
        match self {
            Self::Step { index, .. } => Some(index),
            _ => None,
        }
    }
}

impl Schedule {
    /// Guzey's habit-rehearsal settings, with a 90% interval modifier.
    pub fn habits() -> Self {
        Self {
            maximum_interval_days: Some(1),
            learning_steps_minutes: vec![1, 5, 10, 40, 120, 360, 1440],
            graduating_interval_days: Some(1),
            easy_interval_days: Some(1),
            interval_modifier: Some(0.9),
        }
    }

    pub fn has_steps(&self) -> bool {
        !self.learning_steps_minutes.is_empty()
    }

    pub fn validate(&self) -> Fallible<()> {
        for (name, value) in [
            ("maximum_interval_days", self.maximum_interval_days),
            ("graduating_interval_days", self.graduating_interval_days),
            ("easy_interval_days", self.easy_interval_days),
        ] {
            if value == Some(0) {
                return fail(format!("{name} must be at least one day"));
            }
        }
        if self.learning_steps_minutes.contains(&0) {
            return fail("learning_steps_minutes must contain only positive whole minutes");
        }
        if self
            .interval_modifier
            .is_some_and(|x| !x.is_finite() || x <= 0.0)
        {
            return fail("interval_modifier must be a positive, finite multiplier");
        }
        Ok(())
    }

    /// Apply a newly tightened cap at selection time, without touching saved
    /// history. Never push a review later just because a cap was raised.
    pub fn effective(&self, performance: Performance) -> Performance {
        let Performance::Reviewed(mut p) = performance else {
            return Performance::New;
        };
        if self.learning_steps_minutes.is_empty() {
            p.learning = Learning::Unscheduled;
        }
        if let Some(maximum) = self.maximum_interval_days {
            let days = Duration::days(i64::from(maximum));
            let limit = Timestamp::new(p.last_reviewed_at.into_inner() + days);
            if let Learning::Step { due_at, .. } = &mut p.learning {
                *due_at = (*due_at).min(limit);
            }
            if p.due_date > limit.date() {
                p.due_date = limit.date();
                p.interval_days = days.num_days();
            }
        }
        Performance::Reviewed(p)
    }

    pub fn review(
        &self,
        previous: Performance,
        grade: Grade,
        now: Timestamp,
    ) -> ReviewedPerformance {
        let mut p = update_performance(previous, grade, now);
        if *self == Self::default() {
            return p;
        }
        let learning = match previous {
            Performance::New => Learning::Unscheduled,
            Performance::Reviewed(old) => old.learning,
        };
        let has_steps = self.has_steps();
        let in_learning = has_steps && learning != Learning::Graduated;

        if has_steps {
            p.learning = self.next_step(learning, grade, now);
            if let Some(due_at) = p.learning.due_at() {
                p.due_date = due_at.date();
                p.interval_days = (p.due_date.into_inner() - now.date().into_inner()).num_days();
                return p;
            }
        }

        // Without learning steps a lapse is still due today, as in Hashcards.
        if grade == Grade::Forgot {
            return p;
        }
        let fixed_days = match grade {
            Grade::Easy if in_learning || previous.is_new() => self.easy_interval_days,
            Grade::Good if in_learning || previous.is_new() => self.graduating_interval_days,
            _ => None,
        };
        let maximum = self.maximum_interval_days.unwrap_or(MAX_INTERVAL);
        let days = match fixed_days {
            Some(days) => days.min(maximum),
            None => (p.interval_raw * self.interval_modifier.unwrap_or(1.0))
                .round()
                .clamp(1.0, f64::from(maximum)) as u16,
        };
        p.interval_days = i64::from(days);
        p.due_date = Date::new(now.date().into_inner() + Duration::days(p.interval_days));
        p
    }

    /// Like Anki, Forgot uses the first delay. Good advances one position,
    /// even on the first presentation. Hard holds the step, Easy graduates.
    fn next_step(&self, learning: Learning, grade: Grade, now: Timestamp) -> Learning {
        let steps = &self.learning_steps_minutes;
        let current = learning.index().unwrap_or(0);
        let next = match grade {
            Grade::Forgot => 0,
            Grade::Easy => return Learning::Graduated,
            _ if learning == Learning::Graduated => return Learning::Graduated,
            Grade::Hard => current,
            Grade::Good => current.saturating_add(1),
        };
        // A shorter list in an edited header may have removed the current step.
        let Some(&delay) = steps.get(next) else {
            return Learning::Graduated;
        };
        let mut minutes = i64::from(delay);
        if grade == Grade::Hard && next == 0 {
            minutes = match steps.get(1) {
                Some(second) => (minutes + i64::from(*second) + 1) / 2,
                None => minutes + ((minutes + 1) / 2).min(1440),
            };
        }
        if let Some(max) = self.maximum_interval_days {
            minutes = minutes.min(i64::from(max) * 1440);
        }
        Learning::Step {
            index: next,
            due_at: Timestamp::new(now.into_inner() + Duration::minutes(minutes)),
        }
    }

    pub fn repeat_immediately(&self, grade: Grade) -> bool {
        self.learning_steps_minutes.is_empty() && matches!(grade, Grade::Forgot | Grade::Hard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Timestamp {
        Timestamp::try_from("2026-03-16T23:57:30.123".to_owned()).unwrap()
    }

    fn daily() -> Schedule {
        Schedule {
            maximum_interval_days: Some(1),
            learning_steps_minutes: vec![1, 5, 10, 40, 120, 360, 1440],
            ..Schedule::default()
        }
    }

    #[test]
    fn unconfigured_decks_keep_fsrs_and_the_repeat_queue() {
        let defaults = Schedule::default();
        for grade in [Grade::Forgot, Grade::Hard, Grade::Good, Grade::Easy] {
            let p = defaults.review(Performance::New, grade, start());
            assert_eq!(p, update_performance(Performance::New, grade, start()));
            let previous = Performance::Reviewed(p);
            assert_eq!(
                defaults.review(previous, grade, start()),
                update_performance(previous, grade, start())
            );
            assert_eq!(
                defaults.repeat_immediately(grade),
                matches!(grade, Grade::Forgot | Grade::Hard)
            );
        }
    }

    #[test]
    fn cap_keeps_memory_and_the_raw_interval() {
        let schedule = Schedule {
            maximum_interval_days: Some(1),
            ..Schedule::default()
        };
        for grade in [Grade::Forgot, Grade::Hard, Grade::Good, Grade::Easy] {
            let baseline = update_performance(Performance::New, grade, start());
            let actual = schedule.review(Performance::New, grade, start());
            assert_eq!(
                actual.interval_days,
                if grade == Grade::Forgot { 0 } else { 1 }
            );
            assert_eq!(actual.stability, baseline.stability);
            assert_eq!(actual.difficulty, baseline.difficulty);
            assert_eq!(actual.interval_raw, baseline.interval_raw);
            assert_eq!(
                schedule.effective(Performance::Reviewed(baseline)),
                Performance::Reviewed(actual)
            );
        }
    }

    #[test]
    fn steps_respect_the_clock_across_midnight_and_graduate_once() {
        let schedule = daily();
        let mut now = start();
        let mut card = Performance::New;
        for (index, minutes) in [1, 5, 10, 40, 120, 360, 1440].into_iter().enumerate() {
            let grade = if index == 0 {
                Grade::Forgot
            } else {
                Grade::Good
            };
            let p = schedule.review(card, grade, now);
            let due_at = Timestamp::new(now.into_inner() + Duration::minutes(minutes));
            assert_eq!(p.learning, Learning::Step { index, due_at });
            assert_eq!(p.due_date, due_at.date());
            assert_eq!(p.review_count, index + 1);
            card = Performance::Reviewed(p);
            assert!(!card.is_due(Timestamp::new(
                due_at.into_inner() - Duration::milliseconds(1)
            )));
            assert!(card.is_due(due_at));
            now = due_at;
        }
        let p = schedule.review(card, Grade::Good, now);
        assert_eq!(p.learning, Learning::Graduated);
        assert_eq!(p.interval_days, 1);
        assert!(!Performance::Reviewed(p).is_due(now));
        let next = Timestamp::new(p.due_date.into_inner().and_hms_opt(0, 0, 0).unwrap());
        assert!(Performance::Reviewed(p).is_due(next));
        for grade in [Grade::Hard, Grade::Good, Grade::Easy] {
            let mature = schedule.review(Performance::Reviewed(p), grade, next);
            assert_eq!(mature.learning, Learning::Graduated);
            assert_eq!(mature.interval_days, 1);
        }
        let lapse = schedule.review(Performance::Reviewed(p), Grade::Forgot, next);
        assert_eq!(lapse.learning.index(), Some(0));
    }

    #[test]
    fn grade_choices_control_progress_without_immediate_requeues() {
        let schedule = daily();
        let now = start();
        let after = |minutes| Timestamp::new(now.into_inner() + Duration::minutes(minutes));
        let first = schedule.review(Performance::New, Grade::Good, now);
        assert_eq!(
            first.learning,
            Learning::Step {
                index: 1,
                due_at: after(5)
            }
        );
        let initial_hard = schedule.review(Performance::New, Grade::Hard, now);
        assert_eq!(
            initial_hard.learning,
            Learning::Step {
                index: 0,
                due_at: after(3)
            }
        );
        let next = Performance::Reviewed(first);
        let hard = schedule.review(next, Grade::Hard, after(5));
        assert_eq!(
            hard.learning,
            Learning::Step {
                index: 1,
                due_at: after(10)
            }
        );
        let forgot = schedule.review(next, Grade::Forgot, after(5));
        assert_eq!(
            forgot.learning,
            Learning::Step {
                index: 0,
                due_at: after(6)
            }
        );
        let easy = schedule.review(next, Grade::Easy, after(5));
        assert_eq!(easy.learning, Learning::Graduated);
        assert_eq!(easy.interval_days, 1);
        assert!(!schedule.repeat_immediately(Grade::Hard));
        assert!(!schedule.repeat_immediately(Grade::Forgot));
    }

    #[test]
    fn existing_history_starts_learning_on_the_next_review() {
        let old = update_performance(Performance::New, Grade::Easy, start());
        let next = Timestamp::new(start().into_inner() + Duration::days(1));
        let previous = daily().effective(Performance::Reviewed(old));
        assert!(previous.is_due(next));
        let first = daily().review(previous, Grade::Good, next);
        assert_eq!(first.review_count, old.review_count + 1);
        assert_eq!(first.learning.index(), Some(1));
    }

    #[test]
    fn explicit_intervals_apply_only_at_graduation_and_are_capped() {
        let schedule = Schedule {
            learning_steps_minutes: vec![2],
            maximum_interval_days: Some(7),
            graduating_interval_days: Some(3),
            easy_interval_days: Some(14),
            interval_modifier: Some(0.5),
        };
        let good = schedule.review(Performance::New, Grade::Good, start());
        assert_eq!(good.interval_days, 3);
        assert_eq!(good.learning, Learning::Graduated);
        let easy = schedule.review(Performance::New, Grade::Easy, start());
        assert_eq!(easy.interval_days, 7);
        let mature = schedule.review(Performance::Reviewed(good), Grade::Good, start());
        assert_eq!(
            mature.interval_days,
            (mature.interval_raw * 0.5).round() as i64
        );
        assert_eq!(mature.interval_days, 2);
    }
}
