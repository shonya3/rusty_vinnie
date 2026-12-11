use ::ea_live_updates::LiveUpdate;
use dotenv::dotenv;
use futures::lock::Mutex;
use poise::serenity_prelude::{self as serenity};
use std::{
    collections::HashSet,
    sync::atomic::AtomicBool,
    sync::Arc,
};

mod announce;
mod challenges;
mod channel;
mod commands;
#[allow(unused)]
mod ea_live_updates;
pub mod emoji;
mod interval;
mod message;
mod message_handler;
mod newsletter;
pub mod poe_teasers;
mod ready_handler;
mod status;
pub mod time;
mod unused;

pub const EMBED_DESCRIPTION_MAX_CHARS: usize = 4096;
pub const EMBED_DESCRIPTION_CUSTOM_MAX_CHARS: usize = 1000;

pub type DbClient = libsql::Database;
pub type SerenityContext = poise::serenity_prelude::Context;

// Types used by all command functions
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type PoiseContext<'a> = poise::Context<'a, Data, Error>;

async fn event_handler(
    ctx: &SerenityContext,
    event: &serenity::FullEvent,
    _framework: poise::FrameworkContext<'_, Data, Error>,
    data: &Data,
) -> Result<(), Error> {
    match event {
        serenity::FullEvent::Ready { .. } => ready_handler::handle_ready(ctx, data).await,
        serenity::FullEvent::Message { new_message: msg } => {
            message_handler::handle_message(ctx, msg).await
        }
        _ => {}
    }
    Ok(())
}

// Custom user data passed to all command functions
pub struct Data {
    pub db: Arc<DbClient>,
    pub published_live_updates: Arc<Mutex<HashSet<LiveUpdate>>>,
    pub newsletters: Arc<newsletters::AppNewsletters>,
    pub ready_handled: Arc<AtomicBool>,
}

#[tokio::main]
async fn main() {
    println!("App Start");
    dotenv().ok();

    let token = std::env::var("DISCORD_TOKEN").expect("no DISCORD_TOKEN env");
    let intents = serenity::GatewayIntents::non_privileged()
        | serenity::GatewayIntents::MESSAGE_CONTENT
        | serenity::GatewayIntents::GUILD_MEMBERS
        | serenity::GatewayIntents::GUILD_PRESENCES;

    let framework = poise::Framework::builder()
        .setup(move |ctx, _ready, framework| {
            Box::pin(async move {
                poise::builtins::register_globally(ctx, &framework.options().commands).await?;

                let db_url = std::env::var("DB_URL")
                    .expect("DB_URL environment variable not set.");
                let db_token = std::env::var("DB_TOKEN")
                    .expect("DB_TOKEN environment variable not set.");

                let db = libsql::Builder::new_remote(db_url, db_token)
                    .build()
                    .await
                    .expect("Failed to create Database from environment. Ensure DB_URL and DB_TOKEN are set and valid.");

                let conn = db.connect().expect("Failed to get connection for schema setup");
                poe_teasers::db_layer::ensure_schema_exists(&conn)
                    .await
                    .expect("Failed to ensure database schema exists.");
                Ok(Data {
                    db: Arc::new(db),
                    published_live_updates: Default::default(),
                    newsletters: Arc::new(newsletters::AppNewsletters::new()),
                    ready_handled: Arc::new(AtomicBool::new(false)),
                })
            })
        })
        .options(poise::FrameworkOptions {
            event_handler: |ctx, event, framework, data| {
                Box::pin(event_handler(ctx, event, framework, data))
            },
            commands: vec![
              newsletter::last_epoch::epoch_thread(),
              commands::fresh_news(),
              commands::news(),
            ],
            ..Default::default()
        })
        .build();

    let client = serenity::ClientBuilder::new(token, intents)
        .framework(framework)
        .await;
    client.unwrap().start().await.unwrap();
}

pub mod newsletters {
    use last_epoch_forum::Subforum as LastEpochSubforum;
    use poe_forum::{Subforum, WebsiteLanguage};

    use crate::{
        newsletter::{
            diablo::DiabloNewsletter, last_epoch::LastEpochNewsletter, poe::PoeNewsletter,
        },
        time::Timezone,
    };

    pub struct AppNewsletters {
        pub poe1: PoeNewsletter,
        pub poe2: PoeNewsletter,
        pub epoch: LastEpochNewsletter,
        pub diablo: DiabloNewsletter,
    }

    impl Default for AppNewsletters {
        fn default() -> Self {
            Self::new()
        }
    }

    impl AppNewsletters {
        pub fn new() -> Self {
            let poe1 = PoeNewsletter::new(
                vec![
                    (WebsiteLanguage::En, Subforum::News),
                    (WebsiteLanguage::Ru, Subforum::News),
                    (WebsiteLanguage::En, Subforum::PatchNotes),
                    (WebsiteLanguage::Ru, Subforum::PatchNotes),
                ],
                Timezone::Moscow,
            );

            let poe2 = PoeNewsletter::new(
                vec![
                    (WebsiteLanguage::En, Subforum::Poe2PatchNotes),
                    (WebsiteLanguage::En, Subforum::Poe2News),
                    (WebsiteLanguage::En, Subforum::EarlyAccessPatchNotesEn),
                    (WebsiteLanguage::Ru, Subforum::EarlyAccessPatchNotesRu),
                    (WebsiteLanguage::En, Subforum::EarlyAccessAnnouncementsEn),
                    (WebsiteLanguage::Ru, Subforum::EarlyAccessAnnouncementsRu),
                ],
                Timezone::Moscow,
            );

            let epoch = LastEpochNewsletter::new(vec![
                LastEpochSubforum::DeveloperBlogs,
                LastEpochSubforum::News,
                LastEpochSubforum::PatchNotes,
            ]);

            Self {
                poe1,
                poe2,
                epoch,
                diablo: DiabloNewsletter,
            }
        }
    }
}
