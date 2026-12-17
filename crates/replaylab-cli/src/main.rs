use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use replaylab_core::{FORMAT_VERSION, Recorder, ReplayLog};
use serde_json::json;

#[derive(Debug, Parser)]
#[command(
    name = "replaylab",
    version,
    about = "Record, verify, and replay deterministic event logs."
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Writes a small counter log that exercises recording and causal links.
    Demo {
        /// Destination event-log path.
        #[arg(short, long, default_value = "demo.rpl")]
        output: PathBuf,
    },
    /// Validates every record and the complete event hash chain.
    Verify {
        /// Event-log path to verify.
        path: PathBuf,
    },
    /// Replays the demonstration counter event schema.
    Replay {
        /// Event-log path to replay.
        path: PathBuf,
    },
}

#[derive(Debug, Default)]
struct Counter {
    value: i64,
}

fn main() -> Result<()> {
    match Args::parse().command {
        Command::Demo { output } => write_demo(&output),
        Command::Verify { path } => verify_log(&path),
        Command::Replay { path } => replay_counter(&path),
    }
}

fn write_demo(path: &Path) -> Result<()> {
    let file = File::create(path)
        .with_context(|| format!("cannot create event log {}", path.display()))?;
    let mut recorder = Recorder::new(file);

    recorder.record(
        1,
        "command",
        Vec::new(),
        json!({"operation": "increment", "amount": 3}),
    )?;
    recorder.record(
        2,
        "command",
        vec![0],
        json!({"operation": "increment", "amount": 2}),
    )?;
    recorder.finish()?;

    println!("wrote a two-event demonstration log to {}", path.display());
    Ok(())
}

fn load_log(path: &Path) -> Result<ReplayLog> {
    let file =
        File::open(path).with_context(|| format!("cannot open event log {}", path.display()))?;
    ReplayLog::from_reader(BufReader::new(file))
        .with_context(|| format!("event log {} failed validation", path.display()))
}

fn verify_log(path: &Path) -> Result<()> {
    let log = load_log(path)?;
    println!(
        "valid: {} event(s), format version {}",
        log.len(),
        FORMAT_VERSION
    );
    Ok(())
}

fn replay_counter(path: &Path) -> Result<()> {
    let log = load_log(path)?;
    let final_state = log.replay_with(Counter::default(), |state, event| {
        if event.kind != "command" {
            return Ok(());
        }

        let operation = event
            .payload
            .get("operation")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| "command is missing a string operation".to_owned())?;

        if operation != "increment" {
            return Err(format!("unsupported counter operation: {operation}"));
        }

        let amount = event
            .payload
            .get("amount")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| "increment command is missing an integer amount".to_owned())?;

        let updated = state
            .value
            .checked_add(amount)
            .ok_or_else(|| "counter value overflowed".to_owned())?;
        state.value = updated;
        Ok::<(), String>(())
    })?;

    println!(
        "replayed {} event(s); final counter value = {}",
        log.len(),
        final_state.value
    );
    Ok(())
}
