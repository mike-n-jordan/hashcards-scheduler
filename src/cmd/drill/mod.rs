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

mod cache;
mod get;
mod heatmap;
mod post;
mod retention;
pub mod server;
mod state;
mod template;

#[cfg(test)]
mod tests {
    use std::fs::create_dir_all;
    use std::fs::write;
    use std::path::Path;

    use portpicker::pick_unused_port;
    use reqwest::StatusCode;
    use tempfile::tempdir;
    use tokio::spawn;

    use crate::cmd::drill::server::AnswerControls;
    use crate::cmd::drill::server::ServerConfig;
    use crate::cmd::drill::server::start_server;
    use crate::collection::Collection;
    use crate::collection::CollectionOptions;
    use crate::error::Fallible;
    use crate::helper::create_tmp_copy_of_test_directory;
    use crate::types::timestamp::Timestamp;
    use crate::utils::wait_for_server;

    const TEST_HOST: &str = "127.0.0.1";
    const TEST_RESOURCE_HOSTNAME: &str = "localhost";

    #[tokio::test]
    async fn test_start_server_on_non_existent_directory() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some("./derpherp".to_string()).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        let result = start_server(config).await;
        assert!(result.is_err());
        let err = result.err().unwrap();
        assert_eq!(err.to_string(), "error: directory does not exist.");
        Ok(())
    }

    #[tokio::test]
    async fn test_start_server_with_no_cards_due() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let dir = tempdir()?.path().to_path_buf().canonicalize()?;
        create_dir_all(&dir)?;
        let session_started_at = Timestamp::now();
        let dir = dir.canonicalize().unwrap().display().to_string();
        let config = ServerConfig {
            collection: Some(dir).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        start_server(config).await?;
        Ok(())
    }

    #[tokio::test]
    async fn test_e2e() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit the CSS endpoints.
        for stylesheet in ["common.css", "drill.css", "finished.css"] {
            let response = reqwest::get(format!("http://{TEST_HOST}:{port}/{stylesheet}")).await?;
            assert!(response.status().is_success());
            assert_eq!(response.headers().get("content-type").unwrap(), "text/css");
        }

        // Hit the `script.js` endpoint.
        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/script.js")).await?;
        assert!(response.status().is_success());
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "text/javascript"
        );

        // Hit the not found endpoint.
        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/herp-derp")).await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        // Hit the file endpoint.
        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/file/foo.jpg")).await?;
        assert!(response.status().is_success());
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "image/jpeg"
        );

        // Hit the file endpoint with a non-existent file.
        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/file/foo.png")).await?;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        // Hit the root endpoint.
        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/")).await?;
        assert!(response.status().is_success());
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "text/html; charset=utf-8"
        );
        let html = response.text().await?;
        assert!(html.contains("baz <span class='cloze'>.............</span>"));

        // Hit reveal.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Reveal")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("baz <span class='cloze-reveal'>quux</span>"));

        // Hit 'Good'.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Good")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("FOO"));

        // Hit reveal.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Reveal")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("BAR"));

        // Hit 'Good'.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Good")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("Session Completed"));

        Ok(())
    }

    #[tokio::test]
    async fn timed_drill_saves_only_graded_cards_and_rejects_early_continue() -> Fallible<()> {
        let dir = tempdir()?;
        write(
            dir.path().join("Daily.md"),
            "Q: cue\nA: action\n\nC: Other [cue]",
        )?;
        write(dir.path().join("Other.md"), "Q: prompt\nA: response")?;
        let collection = CollectionOptions {
            directory: Some(dir.path().display().to_string()),
            habit_deck: Some("Daily".into()),
        };
        let port = pick_unused_port().unwrap();
        let config = ServerConfig {
            collection: collection.clone(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at: Timestamp::now(),
            card_limit: None,
            new_card_limit: None,
            deck_filter: Some("Daily".into()),
            shuffle: false,
            answer_controls: AnswerControls::Binary,
            bury_siblings: true,
        };
        let task = spawn(start_server(config));
        wait_for_server(TEST_HOST, port).await?;
        let client = reqwest::Client::new();
        let url = format!("http://{TEST_HOST}:{port}/");
        let post = |action: &'static str| client.post(&url).form(&[("action", action)]).send();
        let reveal = post("Reveal").await?.text().await?;
        assert!(reveal.contains("Forgot, 1 min") && reveal.contains("Good, 5 min"));
        assert!(!reveal.contains("id=\"easy\""));
        let next = post("Forgot").await?.text().await?;
        assert!(next.contains("Daily") && !next.contains("Session Completed"));
        let coll = Collection::new(collection.clone())?;
        assert!(coll.db.get_all_sessions()?.is_empty());
        post("Undo").await?;
        assert_eq!(post("Reveal").await?.text().await?, reveal);
        post("Good").await?;
        let end = post("End").await?.text().await?;
        assert!(end.contains("Next learning step"));
        assert!(
            post("Continue")
                .await?
                .text()
                .await?
                .contains("Session Completed")
        );
        post("End").await?;
        let reopened = Collection::new(collection)?;
        let sessions = reopened.db.get_all_sessions()?;
        assert_eq!(sessions.len(), 1);
        let reviews = reopened
            .db
            .get_reviews_for_session(sessions[0].session_id)?;
        assert_eq!(reviews.len(), 1);
        let record = &reviews[0].data;
        assert_eq!(record.learning.index(), Some(1));
        let at = record.learning.due_at().unwrap();
        assert_eq!(
            (at.into_inner() - record.reviewed_at.into_inner()).num_seconds(),
            300
        );
        let snapshot = reopened.db.performances()?;
        for card in &reopened.cards {
            let p = snapshot.for_card(card);
            if card.hash() == record.card_hash {
                assert_eq!(card.deck_name(), "Daily");
                assert!(!p.is_due(record.reviewed_at));
                assert!(p.is_due(at));
            } else {
                assert!(p.is_new());
            }
        }
        let shutdown = post("Shutdown").await?;
        assert_eq!(shutdown.status(), StatusCode::OK);
        assert!(shutdown.text().await?.contains("Server stopped"));
        task.await.unwrap()?;
        Ok(())
    }

    #[tokio::test]
    async fn failed_final_save_can_be_retried_without_regrading() -> Fallible<()> {
        let dir = tempdir()?;
        write(dir.path().join("Daily.md"), "Q: cue\nA: action")?;
        let collection = CollectionOptions {
            directory: Some(dir.path().display().to_string()),
            habit_deck: Some("Daily".into()),
        };
        let port = pick_unused_port().unwrap();
        let config = ServerConfig {
            collection: collection.clone(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at: Timestamp::now(),
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        let task = spawn(start_server(config));
        wait_for_server(TEST_HOST, port).await?;
        let db = rusqlite::Connection::open(dir.path().join("hashcards.db"))?;
        db.execute_batch(
            "CREATE TRIGGER stop_save BEFORE INSERT ON reviews
             BEGIN SELECT RAISE(FAIL, 'test failure'); END;",
        )?;
        let client = reqwest::Client::new();
        let url = format!("http://{TEST_HOST}:{port}/");
        let post = |action: &'static str| client.post(&url).form(&[("action", action)]).send();
        post("Reveal").await?;
        let failed = post("Good").await?;
        assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(failed.text().await?.contains("Retry save"));
        assert!(
            client
                .get(&url)
                .send()
                .await?
                .text()
                .await?
                .contains("Retry save")
        );
        assert!(
            Collection::new(collection.clone())?
                .db
                .get_all_sessions()?
                .is_empty()
        );
        db.execute_batch("DROP TRIGGER stop_save;")?;
        assert!(
            post("End")
                .await?
                .text()
                .await?
                .contains("Next learning step")
        );
        let reopened = Collection::new(collection)?;
        let sessions = reopened.db.get_all_sessions()?;
        assert_eq!(sessions.len(), 1);
        let reviews = reopened
            .db
            .get_reviews_for_session(sessions[0].session_id)?;
        assert_eq!(reviews.len(), 1);
        assert_eq!(reviews[0].data.learning.index(), Some(1));
        post("Shutdown").await?;
        task.await.unwrap()?;
        Ok(())
    }

    #[tokio::test]
    async fn test_resource_hostname_rewrites_image_urls() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        write(
            Path::new(&directory).join("Deck.md"),
            "Q: ![](foo.jpg)\nA: BAR",
        )?;
        let session_started_at = Timestamp::now();
        let resource_hostname = "host.containers.internal";
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: resource_hostname.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        let response = reqwest::get(format!("http://{TEST_HOST}:{port}/")).await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains(&format!(
            "src=\"http://{resource_hostname}:{port}/file/foo.jpg\""
        )));

        Ok(())
    }

    #[tokio::test]
    async fn test_undo() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit reveal.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Reveal")])
            .send()
            .await?;
        assert!(response.status().is_success());

        // Hit 'Good'.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Good")])
            .send()
            .await?;
        assert!(response.status().is_success());

        // Hit undo.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Undo")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("baz <span class='cloze'>.............</span>"));

        Ok(())
    }

    #[tokio::test]
    async fn test_undo_initial() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit undo.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Undo")])
            .send()
            .await?;
        assert!(response.status().is_success());

        Ok(())
    }

    #[tokio::test]
    async fn test_answer_without_reveal() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit 'Hard'.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Hard")])
            .send()
            .await?;
        assert!(response.status().is_success());

        Ok(())
    }

    #[tokio::test]
    async fn test_undo_forgetting() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit reveal.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Reveal")])
            .send()
            .await?;
        assert!(response.status().is_success());

        // Hit 'Forgot'.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Forgot")])
            .send()
            .await?;
        assert!(response.status().is_success());

        // Hit undo.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "Undo")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("baz <span class='cloze'>.............</span>"));

        Ok(())
    }

    #[tokio::test]
    async fn test_end() -> Fallible<()> {
        let port = pick_unused_port().unwrap();
        let directory = create_tmp_copy_of_test_directory()?;
        let session_started_at = Timestamp::now();
        let config = ServerConfig {
            collection: Some(directory).into(),
            host: TEST_HOST.to_string(),
            resource_hostname: TEST_RESOURCE_HOSTNAME.to_string(),
            port,
            session_started_at,
            card_limit: None,
            new_card_limit: None,
            deck_filter: None,
            shuffle: false,
            answer_controls: AnswerControls::Full,
            bury_siblings: false,
        };
        spawn(async move { start_server(config).await });
        wait_for_server(TEST_HOST, port).await?;

        // Hit end.
        let response = reqwest::Client::new()
            .post(format!("http://{TEST_HOST}:{port}/"))
            .form(&[("action", "End")])
            .send()
            .await?;
        assert!(response.status().is_success());
        let html = response.text().await?;
        assert!(html.contains("Session Completed"));

        Ok(())
    }
}
