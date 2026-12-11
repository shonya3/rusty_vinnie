//! Live network smoke tests for the pathofexile2.com parser.
//!
//! Run with:
//! `cargo test -p poe_forum --test live_poe2 -- --ignored`

use poe_forum::{Subforum, ThreadSource, WebsiteLanguage};

#[tokio::test]
#[ignore = "hits the live pathofexile2.com API"]
async fn fetches_patch_notes_list() {
    let threads = poe_forum::fetch_subforum_threads_list(
        WebsiteLanguage::En,
        Subforum::Poe2PatchNotes,
        &ThreadSource::Forum { time_offset: None },
    )
    .await
    .expect("fetch should succeed");

    assert!(
        threads
            .iter()
            .any(|thread| thread.poe2_post_id() == Some("683")),
        "expected the 1.0 patch notes in {threads:#?}"
    );
}

#[tokio::test]
#[ignore = "hits the live pathofexile2.com API"]
async fn converts_patch_notes_content() {
    let details = poe_forum::get_poe2_post_details("683")
        .await
        .expect("fetch should succeed")
        .expect("post should have content");

    assert!(
        details.content.contains("The Complete Six-Act Campaign"),
        "content was: {}",
        &details.content[..details.content.len().min(500)]
    );
    assert!(details.image_src.is_some());
}
