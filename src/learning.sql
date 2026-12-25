-- Additive, created on the first saved learning review. Keep the three
-- upstream tables intact so stock Hashcards can still read this database.
create table if not exists learning_reviews (
    review_id integer primary key references reviews (review_id) on delete cascade,
    step_index integer check (step_index >= 0),
    due_at text,
    check ((step_index is null) = (due_at is null))
) strict;

-- Locate the review matching a card's current last_reviewed_at. A later
-- review by stock Hashcards must not revive an old learning step.
create index if not exists reviews_by_card_and_time on reviews (card_hash, reviewed_at);
