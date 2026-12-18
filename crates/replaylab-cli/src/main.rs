use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use replaylab_core::{Checkpoint, FORMAT_VERSION, Recorder, ReplayBranch, ReplayLog};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Parser)]
#[command(
    name = "replaylab",
    version,
    about = "Record, verify, checkpoint, branch, and replay deterministic event logs."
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
    /// Replays through an event and saves the resulting counter state.
    Checkpoint {
        /// Event-log path to replay.
        path: PathBuf,
        /// Sequence number to include in the checkpoint state.
        #[arg(long)]
        sequence: u64,
        /// Destination checkpoint path.
        #[arg(short, long, default_value = "checkpoint.json")]
        output: PathBuf,
    },
    /// Writes a new counter event suffix anchored to a checkpoint.
    BranchDemo {
        /// Parent checkpoint file.
        #[arg(long)]
        checkpoint: PathBuf,
        /// Destination branch event-log path.
        #[arg(short, long, default_value = "branch.rpl")]
        output: PathBuf,
    },
    /// Verifies and replays a branch from its parent checkpoint.
    ReplayBranch {
        /// Parent checkpoint file.
        #[arg(long)]
        checkpoint: PathBuf,
        /// Branch event-log path.
        path: PathBuf,
    },
}

#[derive(Debug, Default, Deserialize, Serialize)]
struct Counter {
    value: i64,
}

fn main() -> Result<()> {
    match Args::parse().command {
        Command::Demo { output } => write_demo(&output),
        Command::Verify { path } => verify_log(&path),
        Command::Replay { path } => replay_counter(&path),
        Command::Checkpoint {
            path,
            sequence,
            output,
        } => write_checkpoint(&path, sequence, &output),
        Command::BranchDemo { checkpoint, output } => {
            write_branch_demo(&checkpoint, &output)
        }
        Command::ReplayBranch { checkpoint, path } => {
            replay_branch(&checkpoint, &path)
        }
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

fn load_checkpoint(path: &Path) -> Result<Checkpoint> {
    let file = File::open(path)
        .with_context(|| format!("cannot open checkpoint {}", path.display()))?;
    Checkpoint::from_reader(BufReader::new(file))
        .with_context(|| format!("checkpoint {} failed validation", path.display()))
}

fn apply_counter(state: &mut Counter, event: &replaylab_core::Event) -> std::result::Result<(), String> {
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
    Ok(())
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
    let final_state = log.replay_with(Counter::default(), apply_counter)?;

    println!(
        "replayed {} event(s); final counter value = {}",
        log.len(),
        final_state.value
    );
    Ok(())
}

fn write_checkpoint(path: &Path, sequence: u64, output: &Path) -> Result<()> {
    let log = load_log(path)?;
    let state = log.replay_until(Some(sequence), Counter::default(), apply_counter)?;
    let checkpoint = log.checkpoint(sequence, &state)?;

    let file = File::create(output)
        .with_context(|| format!("cannot create checkpoint {}", output.display()))?;
    checkpoint.write_to(file)?;

    println!(
        "saved checkpoint after event {sequence}; counter value = {}",
        state.value
    );
    Ok(())
}

fn write_branch_demo(checkpoint_path: &Path, output: &Path) -> Result<()> {
    let checkpoint = load_checkpoint(checkpoint_path)?;
    let file = File::create(output)
        .with_context(|| format!("cannot create branch {}", output.display()))?;
    let mut recorder = Recorder::from_checkpoint(file, &checkpoint)?;
    let logical_time = checkpoint.logical_time().saturating_add(1);

    recorder.record(
        logical_time,
        "command",
        vec![checkpoint.sequence()],
        json!({"operation": "increment", "amount": 7}),
    )?;
    recorder.finish()?;

    println!(
        "wrote branch suffix from checkpoint sequence {} to {}",
        checkpoint.sequence(),
        output.display()
    );
    Ok(())
}

fn replay_branch(checkpoint_path: &Path, branch_path: &Path) -> Result<()> {
    let checkpoint = load_checkpoint(checkpoint_path)?;
    let file = File::open(branch_path)
        .with_context(|| format!("cannot open branch {}", branch_path.display()))?;
    let branch = ReplayBranch::from_reader(checkpoint, BufReader::new(file))
        .with_context(|| format!("branch {} failed validation", branch_path.display()))?;
    let final_state = branch.replay_with(apply_counter)?;

    println!(
        "replayed {} branch event(s) from checkpoint {}; final counter value = {}",
        branch.len(),
        branch.checkpoint().sequence(),
        final_state.value
    );
    Ok(())
}
