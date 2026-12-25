//! A stand-in for the payment checker phone (plan `finance-revision` 5A.3) until the Android
//! app passes the one-phone test: it pairs with the director's code, checks in and sends
//! messages through the same application calls as `/api/v1/payment-checker/phone/*`. Like the
//! phone, it can only send messages; it confirms nothing.

use anyhow::Context;
use clap::Subcommand;
use medina_application::payment_checker::{self, MessageInput};
use medina_application::ports::payment_checker::DeviceConfig;
use medina_infrastructure::postgres::PgDirectory;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Subcommand)]
pub enum PhoneSimAction {
    /// Pair with the 8-digit code the director was shown; prints the phone's token.
    Pair {
        #[arg(long)]
        code: String,
    },
    /// Check in (clears the silent-phone warning) and print what the phone reads.
    Heartbeat {
        #[arg(long, env = "MEDINA_PHONE_TOKEN")]
        token: String,
    },
    /// Send one message as the phone received it.
    Send {
        #[arg(long, env = "MEDINA_PHONE_TOKEN")]
        token: String,
        /// The sender as the phone shows it, such as MPESA.
        #[arg(long)]
        sender: String,
        /// The whole message.
        #[arg(long)]
        text: String,
        /// The phone's own id for the message; blank: a new one. Send the same id twice to
        /// see it recorded once.
        #[arg(long)]
        id: Option<String>,
        /// When the phone got it (RFC 3339); blank: now.
        #[arg(long)]
        at: Option<String>,
    },
}

fn print_config(config: &DeviceConfig) {
    println!("branch: {} ({})", config.branch_name, config.branch_id);
    println!("senders: {}", config.senders.join(", "));
    if config.patterns.is_empty() {
        println!("patterns: none yet (finance adds them from real messages)");
    }
    for p in &config.patterns {
        println!(
            "pattern: {} [{}] for {}",
            p.name,
            p.sender,
            p.account_kind.as_str()
        );
    }
}

pub async fn run(store: &PgDirectory, action: PhoneSimAction) -> anyhow::Result<()> {
    match action {
        PhoneSimAction::Pair { code } => {
            let paired = payment_checker::pair_device(store, &code, Some("cli-sim"))
                .await
                .context("pairing refused")?;
            println!("paired; token (shown once): {}", paired.token);
            print_config(&paired.config);
        }
        PhoneSimAction::Heartbeat { token } => {
            let session = payment_checker::authenticate_device(store, &token, Some("cli-sim"))
                .await
                .context("token refused")?;
            print_config(&payment_checker::heartbeat(store, &session).await?);
        }
        PhoneSimAction::Send {
            token,
            sender,
            text,
            id,
            at,
        } => {
            let session = payment_checker::authenticate_device(store, &token, Some("cli-sim"))
                .await
                .context("token refused")?;
            let received_at = match at {
                Some(a) => OffsetDateTime::parse(&a, &Rfc3339).context("--at is RFC 3339")?,
                None => OffsetDateTime::now_utc(),
            };
            let results = payment_checker::receive_messages(
                store,
                &session,
                vec![MessageInput {
                    client_message_id: id.unwrap_or_else(|| uuid::Uuid::now_v7().to_string()),
                    sender,
                    text,
                    received_at,
                }],
            )
            .await?;
            for r in results {
                println!("{}: {:?}", r.client_message_id, r.outcome);
            }
        }
    }
    Ok(())
}
