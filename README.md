# Hashcards Scheduler

This fork of [Hashcards 0.5.0](https://github.com/eudoxia0/hashcards) adds
[per-deck scheduling](#deck-scheduling). Give a deck of cues and actions a
short initial learning sequence and a daily review while the rest of the
collection follows normal FSRS scheduling.

## Quick start

With [Cargo][cargo] installed, try the preset on the two cue–action pairs in
[the example deck](example/Habits.md).

```sh
git clone https://github.com/mike-n-jordan/hashcards-scheduler.git
cd hashcards-scheduler
cargo build --release --locked
./target/release/hashcards due example --habit-deck Habits
./target/release/hashcards drill example --habit-deck Habits --from-deck Habits --answer-controls binary
```

For your own cards, replace `example` with your collection directory and
`Habits` with the deck name. Back up the collection's `hashcards.db` first.

* `--habit-deck Habits` applies the daily preset to one deck for this command.
  Use the flag each time you run `drill`, `due`, `browse`, `check` or `export`,
  or save the settings in the deck header below.
* `--from-deck Habits` restricts the session to that deck. Omit this option to
  include your other decks with their usual schedules.
* `--answer-controls binary` gives you **Forgot** and **Good**. Omit it for
  all four buttons. This choice applies to the whole session.

## Deck scheduling

To keep the preset in Markdown, put this TOML block at the very top of the
deck file. If it already has a header, add the settings to that block.

```toml
---
name = "Habits"
maximum_interval_days = 1
learning_steps_minutes = [1, 5, 10, 40, 120, 360, 1440]
graduating_interval_days = 1
easy_interval_days = 1
interval_modifier = 0.9
---
```

The preset follows [Alexey Guzey’s habit exercise](https://guzey.com/things/software/anki/#implementation).
Guzey suggests a modifier below 100%. This fork uses 90% and enforces the cap
directly. The header works without the CLI preset.

### How to grade

The buttons preview when the card will come back. The first grade follows
[Anki’s learning step convention](https://docs.ankiweb.net/manual/deck-options#learning-steps).

| Grade | First review with the preset | Later reviews |
| --- | --- | --- |
| Forgot | 1 minute | Start over at one minute, including after graduation |
| Hard | 3 minutes | Repeat the current step, averaging the first two delays on step one |
| Good | 5 minutes | Advance to 10, 40, 120, 360 and 1,440 minutes, then graduate |
| Easy | Next day | Skip remaining steps and graduate |

After graduation, any successful grade schedules the next local calendar day
with this preset. A timed step waits for the full delay on the local clock,
including across midnight. There is no early review window.

Finish a round or press **End** to save. **Continue learning** starts another
round when a timer expires. You can also shut down the server and run the same
command later. Each round respects deck selection, limits and sibling burial.
`due` counts what is ready now, including new and overdue cards. Pass
`tomorrow` or a future date to count cards scheduled for that day.

### Custom schedules

Each field is optional. For daily reviews without timed steps, set only
`maximum_interval_days = 1`. Switch it to `7` for a weekly ceiling. Existing
reviews can become due sooner when you lower the cap. Raising it leaves
already scheduled reviews in place.

* Day settings accept whole numbers from 1 to 65,535. The default FSRS
  ceiling is 256 days. The maximum also limits learning delays.
* Learning steps are positive whole minutes. An omitted or empty list keeps
  Hashcards’ immediate repeat behavior for Forgot and Hard. With just one
  step, Good graduates immediately and Hard adds half the delay, rounded
  up to a minute and limited to one additional day.
* The graduating and easy intervals set the first day-based delay on Good
  and Easy respectively. When absent, the fork uses FSRS. A positive
  `interval_modifier` multiplies the raw FSRS delay before rounding and
  clamping. Fixed intervals and minute steps do not use that multiplier.
* A schedule in one file applies to every file with the same deck name.
  Conflicting definitions and identical cards with different schedules
  produce an error. Deck names are case-sensitive.
* Settings do not affect card hashes. Existing cards start learning at
  their next review with steps enabled, retaining FSRS state and history.

## Hashcards

![Screenshot of the app, showing a front/back flashcard.](.github/screenshots/screenshot.webp)

A plain text-based spaced repetition system. Features:

- **Plain Text:** all your flashcards are stored as plain text files, so you can
  operate on them with standard tools, write with your editor of choice, and
  track changes in a VCS.
- **Content Addressable:** cards are identified by the hash of their text. This
  means a card's progress is reset when the card is edited.
- **Low Friction:** you create flashcards by typing into a text file, using a
  lightweight notation to denote flashcard sides and cloze deletions.
- **Simple:** the only card types are front-back and cloze cards. More complex
  workflows (e.g.: Anki-style note types, card templates, automation) be can
  implemented using a Makefile and some scripts.
- **Efficient:** uses [FSRS] for scheduling reviews, maximizing learning while
  minimizing time spent reviewing.

Announcement blog post: [Hashcards: A Plain-Text Spaced Repetition System][blog].

## Example

The following Markdown file is a valid hashcards deck:

```
Q: How many neurons are there in the human brain?
A: ~80 billion.

C: An [agonist] is a ligand that binds to a receptor and [activates it].

Q: How many synapses are there in a human brain?
A: ~100 trillion

C: In the nervous system, [chemical] communication happens [between] neurons.
```

For a larger example, see the [upstream author’s flashcards][fc].

## Installation

The quick start runs this fork directly. To keep it alongside a stock install
on macOS or Linux, run these commands from the checkout after building.

```sh
mkdir -p "$HOME/.cargo/bin"
install -m 755 target/release/hashcards "$HOME/.cargo/bin/hashcards-scheduler"
hashcards-scheduler --version
```

Use `hashcards-scheduler` for the `hashcards` commands in the upstream tutorial
below. The upstream releases and crates.io package do not include this fork’s
scheduling features.

## Tutorial

Create a directory for your flashcards, and add a Markdown file with some cards:

```bash
$ mkdir cards
$ cd cards
$ cat > Geography.md << 'EOF'
Q: What is Coulomb's constant?
A: The proportionality constant of the electric force.

Q: What is an object with zero net charge called?
A: Neutral.
EOF
```

A Markdown file is called a "deck", and the name of the file, sans extension, is
the name of the deck. This will be shown on top of the flashcard during reviews,
this saves you from having to specify the context in each of the flashcards.

Start drilling:

```bash
$ hashcards drill
```

This opens a web interface at `http://localhost:8000` where you can review your
cards. The interface is simple: you read the question, mentally recall the
answer, and click reveal (or press space). Then you grade yourself on how you
did, with one of four choices:

1. Forgot (shortcut: `1`)
2. Hard (shortcut: `2`)
3. Good (shortcut: `3`)
4. Easy (shortcut: `4`)

Be honest. If you got the answer almost right, press "Forgot". If you mis-grade
something, you can undo (shortcut: `u`). The session ends when every card has
been graded "Good" or higher. You can end the session prematurely by clicking
"End", this will save your changes.

To learn how to write good flashcards, read [Effective Spaced Repetition][esr].

## Commands

This section documents the hashcards command line interface.

### `drill`

Start a drilling session.

```bash
$ hashcards drill [DIRECTORY]
```

Note: your progress is not saved until the session ends, either when you run out
of cards, or when you click "End".

Options:

- `--card-limit=<N>`: Limit the session to at most N cards.
- `--new-card-limit=<N>`: Limit the number of new cards in the session.
- `--host=<HOST>`: Bind the web server to a specific host address (default:
  127.0.0.1).
- `--port=<PORT>`: Use a specific port (default: 8000).
- `--resource-hostname=<HOSTNAME>`: Use a specific hostname when rewriting
  linked media resource URLs (default: localhost).
- `--from-deck=<NAME>`: Only drill cards from a deck with the given name.
- `--open-browser=<true|false>`: Whether or not to open the browser after the
  server starts (default: true).

### `stats`

Print collection statistics to standard output.

```bash
$ hashcards stats [DIRECTORY]
```

Options:

- `--format=<FORMAT>`: Output format (`html` or `json`)

At present, only JSON output is supported.

### `check`

Check the integrity of a collection.

```bash
$ hashcards check [DIRECTORY]
```

### `orphans`

Manage orphan cards (cards that exist in the database, but not in the
collection, i.e., cards that were deleted from the collection).

```bash
$ hashcards orphans list [DIRECTORY]
$ hashcards orphans delete [DIRECTORY]
```

Example:

```
$ hashcards orphans list Cards
04effc035b71692b66a90a622559479516526e7720c41afa22b29562915d58af
059e4e0fd5c3d0ab7ef0cc902cdc402a555ec4152b842fe584109de6c8082ce3
061b8c27e0f437d0c6ae735e829b39cc3bf0ad8218cb16387dcb4271c20b244d
$ hashcards orphans delete Cards
04effc035b71692b66a90a622559479516526e7720c41afa22b29562915d58af
059e4e0fd5c3d0ab7ef0cc902cdc402a555ec4152b842fe584109de6c8082ce3
061b8c27e0f437d0c6ae735e829b39cc3bf0ad8218cb16387dcb4271c20b244d
$ hashcards orphans list Cards
# no output
```

### `export`

Export a collection to a JSON file.

```bash
$ hashcards export [DIRECTORY]
```

Options:

- `--output=<PATH>`: The path to the output. By default, the export is printed
  to stdout.

## Format

This section describes the text format used by hashcards.

### Basic Cards

Question-answer flashcards are written like this:

```
Q: What are the possible values of electric charge?
A: Any integer multiple of the fundamental charge.
```

Both the question and the answer can span multiple lines:

```
Q: List the elements of the Platinum group.
A:

- ruthenium
- rhodium
- palladium
- osmium
- iridium
- platinum
```

### Cloze Cards

Cloze cards start with the `C:` tag, and use square brackets to denote cloze
deletions:

```
C: The [order] of a group is [the cardinality of its underlying set].
```

Again, cloze cards can span multiple lines:

```
C:
Better is the sight of the eyes than the wandering of the
desire: this is also vanity and vexation of spirit.

— [Ecclesiastes] [6]:[9]
```

### Term-definition Cards

A shorthand for writing a cloze card for a term definition. Writing:

```
T: lithification
D: The process of turning loose sediment into rock.
```

Is equivalent to writing:

```
C: Term: [lithification]

Definition: [The process of turning loose sediment into rock.]
```

### Separators

Optionally, cards can be separated by horizontal rules, like so:

```
C: A semigroup with an identity element is called a [monoid].

---

C: A semigroup without associativity is called a [magma].

---

C: A magma where the operation is [associative] is called a [semigroup].
```

This can help visually separate the cards better.

## Features

This section documents specific hashcards features.

### LaTeX Support

Cards support LaTeX math via KaTeX.

Use `$...$` for inline math:

```
Q: What is the combinatorial meaning of $\binom{n}{k}$?
A: From a set of size $n$, we can choose $\binom{n}{k}$ subsets of size $k$.
```

And `$$...$$` for display math:

```
C: The [amount of substance] of a sample, denoted $n$, is defined as:

$$
n = \frac{N}{N_A}
$$

where $N$ is [the number of elementary entities] and $N_A$ is [Avogadro's constant].
```

You can define custom LaTeX macros by creating a `macros.tex` file in your
collection root:

```
\C \mathbb{C}
\R \mathbb{R}
```

Macro definitions can refer to arguments: `#1` for the first, `#2` for the
second and so on.

### Images

Ordinary Markdown image syntax works:

```
Q: Identify this painting:

![](art/diagram.png)

A: _The Siren_, by John William Waterhouse.
```

By default, image paths are resolved relative to the deck (the Markdown file)
that contains the flashcard. For example, if you have:

```
cards/
  Art Theory/
    Art.md
    Images/
      TheMermaid.jpg
      Circe.jpg
      Odysseus.jpg
```

Then flashcards in `Art.md` can reference images with paths like
`Images/Circe.jpg`.

By prefixing a path with `@/`, you can point to images relative to the
collection root directory, e.g., a path like `@/Art Theory/Images/Circe.jpg`
will always resolve to the same path, even if the deck is moved around within
the collection.

### Audio

Works like images:

```
Q: How do you pronounce "پرنده" in Persian?
A: ![](audio/parande.mp3)
```

### Deck Names

By default, the filename of a deck is the name of a deck, e.g. a file
`Medicine.md` will be parsed as a deck called `Medicine`. It is possible to
override the name using [TOML](https://toml.io/en/) frontmatter, like so:

```
---
name = "Medicine"
---

C: The mitochondria is the [powerhouse] of the cell.
```

Regardless of the filename, cards in this deck will have `Medicine` as their
deck name. This is particularly useful when you want to organize a large number
of cards into different files, while keeping their deck name the same. For
example, when taking notes from a textbook, you might have something like so:

```
Principles of Neural Science/
  Ch1.md
  Ch2.md
  ...
```

But you don't want the cards in those Markdown files to have `Ch1`, `Ch2`, etc.
as their deck name. TOML frontmatter allows you to give each chapter deck the same
deck name.

### Sibling Burial

A single cloze card in the Markdown text with _n_ cloze deletions corresponds to _n_ distinct cloze cards in the database, one per deletion. These cards are called "siblings". 

Hashcards supports "sibling burial": by default, within a session, only one sibling in a particular sibling group will be shown. This is to prevent the text of one card spoiling the answer of another card. The idea is you might do multiple sessions in a single day, and each session shows a different sibling, until you run out of siblings for all cards due today.

You can turn this off by passing `--bury-siblings=false` to the `drill` command.

## Database

hashcards stores card performance data and the review history in an SQLite3
database. The file is called `hashcards.db` and is found in the root of the card
directory (i.e., the path you pass to the `drill` command).

The first saved learning review adds a [learning_reviews](src/learning.sql)
table keyed by review ID and a lookup index. The three original tables keep
their schema. A timed review records a zero-based step index and an exact
local `due_at`. A row with both fields null marks graduation. JSON exports
show a one-based `learningStep` and `dueAt` on timed reviews. The current
performance reflects the active cap while past reviews keep their recorded
dates and raw FSRS intervals.

Stock Hashcards can still read the database. It ignores step timing and
custom schedules, so use this fork for ongoing reviews. As with any change
of scheduler, keep a backup of `hashcards.db` before your first session.

The `cards` table has the following schema:

| Column             | Type               | Description                                                                                                                         |
|--------------------|--------------------|-------------------------------------------------------------------------------------------------------------------------------------|
| `card_hash`        | `text primary key` | The hash of the card.                                                                                                               |
| `added_at`         | `text not null`    | The timestamp when the card was first added to the database, in timestamp format.                                                   |
| `last_reviewed_at` | `text`             | The timestamp when the card was most recently reviewed. `null` if the card is new.                                                  |
| `stability`        | `real`             | The card's stability. `null` if the card is new.                                                                                    |
| `difficulty`       | `real`             | The card's difficulty. `null` if the card is new.                                                                                   |
| `interval_raw`     | `real`             | The FSRS-calculated interval, before rounding and clamping. A real number of days until the next review. `null` if the card is new. |
| `interval_days`    | `integer`          | Calendar days until the scheduled review. Zero for a same-day step. `null` if the card is new.                                        |
| `due_date`         | `text`             | The date when the card is next due, in `YYYY-MM-DD` format. `null` if the card is new.                                              |
| `review_count`     | `integer not null` | The number of times the card has been reviewed.                                                                                     |

The `sessions` table has the following schema:

| Column       | Type                  | Description                                                  |
|--------------|-----------------------|--------------------------------------------------------------|
| `session_id` | `integer primary key` | The ID of the session.                                       |
| `started_at` | `text not null`       | The timestamp when the session started, in timestamp format. |
| `ended_at`   | `text not null`       | The timestamp when the session ended, in timestamp format.   |

The `reviews` table has the following schema:

| Column          | Type                  | Description                                                                                                                        |
|-----------------|-----------------------|------------------------------------------------------------------------------------------------------------------------------------|
| `review_id`     | `integer primary key` | The review ID.                                                                                                                     |
| `session_id`    | `integer not null`    | The ID of the session this review was performed in, a foreign key.                                                                 |
| `card_hash`     | `text not null`       | The hash of the card that was reviewed, a foreign key.                                                                             |
| `reviewed_at`   | `text not null`       | The timestamp when the review was performed (i.e., when the user submitted a grade).                                               |
| `grade`         | `text not null`       | One of `forgot`, `hard`, `good`, or `easy`.                                                                                        |
| `stability`     | `real not null`       | The card's stability after this review.                                                                                            |
| `difficulty`    | `real not null`       | The card's difficulty after this review.                                                                                           |
| `interval_raw`  | `real not null`       | The FSRS interval, in days, before any scheduling adjustments.                                                                       |
| `interval_days` | `integer not null`    | Calendar days until the scheduled review. Zero for a same-day step.                                                                 |
| `due_date`      | `text not null`       | The date, in the user's local time, when the card is next due, in `YYYY-MM-DD` format.                                             |

Note: "timestamp format" is `YYYY-MM-DDTHH:MM:SS.MMM`, e.g. `2025-10-04T17:09:51.517`.

## Prior Art

- [org-fc](https://github.com/l3kn/org-fc)
- [org-drill](https://orgmode.org/worg/org-contrib/org-drill.html)
- [hascard](https://hackage.haskell.org/package/hascard)
- [carddown](https://github.com/martintrojer/carddown)
- [My implementation of a personal mnemonic medium](https://notes.andymatuschak.org/My_implementation_of_a_personal_mnemonic_medium)

[FSRS]: https://github.com/open-spaced-repetition/fsrs4anki
[blog]: https://borretti.me/article/hashcards-plain-text-spaced-repetition
[cargo]: https://doc.rust-lang.org/cargo/
[esr]: https://borretti.me/article/effective-spaced-repetition
[fc]: https://github.com/eudoxia0/flashcards
[rustup]: https://rustup.rs/

## License

© 2025–2026 by [Fernando Borretti][fb]. Licensed under the [Apache 2.0][apache2] license.

[fb]: https://borretti.me/
[apache2]: https://www.apache.org/licenses/LICENSE-2.0
