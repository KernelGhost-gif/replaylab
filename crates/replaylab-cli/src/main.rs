use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use replaylab_core::{
    Checkpoint, FORMAT_VERSION, Recorder, ReplayBranch, ReplayEvidence, ReplayLog,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Debug, Parser)]
#[command(
    name = "replaylab",
    version,
    about = "Record, verify, checkpoint, branch, analyze, and replay deterministic event logs."
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Writes a small counter log that exercises recording and causal links.
    Demo {
        #[arg(short, long, default_value = "demo.rpl")]
        output: PathBuf,
    },
    /// Validates every record and the complete event hash chain.
    Verify {
        path: PathBuf,
    },
    /// Replays the demonstration counter event schema.
    Replay {
        path: PathBuf,
    },
    /// Replays through an event and saves the resulting counter state.
    Checkpoint {
        path: PathBuf,
        #[arg(long)]
        sequence: u64,
        #[arg(short, long, default_value = "checkpoint.json")]
        output: PathBuf,
    },
    /// Writes a new counter event suffix anchored to a checkpoint.
    BranchDemo {
        #[arg(long)]
        checkpoint: PathBuf,
        #[arg(short, long, default_value = "branch.rpl")]
        output: PathBuf,
        /// Increment amount used by this experimental branch.
        #[arg(long, default_value_t = 7)]
        amount: i64,
    },
    /// Verifies and replays a branch from its parent checkpoint.
    ReplayBranch {
        #[arg(long)]
        checkpoint: PathBuf,
        path: PathBuf,
    },
    /// Displays the causal dependency graph for an event log.
    Graph {
        path: PathBuf,
        /// Also include transitive ancestry and descendants of this sequence.
        #[arg(long)]
        sequence: Option<u64>,
    },
    /// Finds the first semantic divergence between branches from one checkpoint.
    DiffBranches {
        #[arg(long)]
        checkpoint: PathBuf,
        left: PathBuf,
        right: PathBuf,
    },
    /// Replays a root log and writes an integrity-checked evidence document.
    Evidence {
        path: PathBuf,
        #[arg(short, long, default_value = "replay-evidence.json")]
        output: PathBuf,
    },
    /// Replays a branch and writes an integrity-checked evidence document.
    BranchEvidence {
        #[arg(long)]
        checkpoint: PathBuf,
        path: PathBuf,
        #[arg(short, long, default_value = "branch-evidence.json")]
        output: PathBuf,
    },
    /// Compares before/after replay evidence and reports changed JSON paths.
    CompareEvidence {
        before: PathBuf,
        after: PathBuf,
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
        Command::BranchDemo {
            checkpoint,
            output,
            amount,
        } => write_branch_demo(&checkpoint, &output, amount),
        Command::ReplayBranch { checkpoint, path } => replay_branch(&checkpoint, &path),
        Command::Graph { path, sequence } => show_graph(&path, sequence),
        Command::DiffBranches {
            checkpoint,
            left,
            right,
        } => diff_branches(&checkpoint, &left, &right),
        Command::Evidence { path, output } => write_evidence(&path, &output),
        Command::BranchEvidence {
            checkpoint,
            path,
            output,
        } => write_branch_evidence(&checkpoint, &path, &output),
        Command::CompareEvidence { before, after } => compare_evidence(&before, &after),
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
    let file =
        File::open(path).with_context(|| format!("cannot open checkpoint {}", path.display()))?;
    Checkpoint::from_reader(BufReader::new(file))
        .with_context(|| format!("checkpoint {} failed validation", path.display()))
}

fn load_evidence(path: &Path) -> Result<ReplayEvidence> {
    let file =
        File::open(path).with_context(|| format!("cannot open evidence {}", path.display()))?;
    ReplayEvidence::from_reader(BufReader::new(file))
        .with_context(|| format!("evidence {} failed validation", path.display()))
}

fn apply_counter(
    state: &mut Counter,
    event: &replaylab_core::Event,
) -> std::result::Result<(), String> {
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

fn write_branch_demo(checkpoint_path: &Path, output: &Path, amount: i64) -> Result<()> {
    let checkpoint = load_checkpoint(checkpoint_path)?;
    let file = File::create(output)
        .with_context(|| format!("cannot create branch {}", output.display()))?;
    let mut recorder = Recorder::from_checkpoint(file, &checkpoint)?;
    let logical_time = checkpoint.logical_time().saturating_add(1);

    recorder.record(
        logical_time,
        "command",
        vec![checkpoint.sequence()],
        json!({"operation": "increment", "amount": amount}),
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
    let branch = load_branch(&checkpoint, branch_path)?;
    let final_state = branch.replay_with(apply_counter)?;

    println!(
        "replayed {} branch event(s) from checkpoint {}; final counter value = {}",
        branch.len(),
        branch.checkpoint().sequence(),
        final_state.value
    );
    Ok(())
}

fn show_graph(path: &Path, sequence: Option<u64>) -> Result<()> {
    let log = load_log(path)?;
    let graph = log.causal_graph();
    let query = match sequence {
        Some(sequence) => Some(json!({
            "sequence": sequence,
            "ancestors": graph.ancestors_of(sequence)?,
            "descendants": graph.descendants_of(sequence)?,
        })),
        None => None,
    };

    let output = json!({
        "event_count": log.len(),
        "node_count": graph.node_count(),
        "edge_count": graph.edge_count(),
        "nodes": graph.nodes().collect::<Vec<_>>(),
        "edges": graph.edges(),
        "query": query,
    });
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

fn load_branch(checkpoint: &Checkpoint, path: &Path) -> Result<ReplayBranch> {
    let file =
        File::open(path).with_context(|| format!("cannot open branch {}", path.display()))?;
    ReplayBranch::from_reader(checkpoint.clone(), BufReader::new(file))
        .with_context(|| format!("branch {} failed validation", path.display()))
}

fn diff_branches(checkpoint_path: &Path, left_path: &Path, right_path: &Path) -> Result<()> {
    let checkpoint = load_checkpoint(checkpoint_path)?;
    let left = load_branch(&checkpoint, left_path)?;
    let right = load_branch(&checkpoint, right_path)?;
    let report = left.compare(&right)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn write_evidence(path: &Path, output: &Path) -> Result<()> {
    let log = load_log(path)?;
    let evidence = log.replay_evidence(Counter::default(), apply_counter)?;
    let file = File::create(output)
        .with_context(|| format!("cannot create evidence {}", output.display()))?;
    evidence.write_to(file)?;

    println!(
        "saved replay evidence: outcome={:?}, final_state_hash={}, evidence_hash={}",
        evidence.outcome(),
        evidence.final_state_hash(),
        evidence.hash()
    );
    Ok(())
}

fn write_branch_evidence(
    checkpoint_path: &Path,
    branch_path: &Path,
    output: &Path,
) -> Result<()> {
    let checkpoint = load_checkpoint(checkpoint_path)?;
    let branch = load_branch(&checkpoint, branch_path)?;
    let evidence = branch.replay_evidence(apply_counter)?;
    let file = File::create(output)
        .with_context(|| format!("cannot create evidence {}", output.display()))?;
    evidence.write_to(file)?;

    println!(
        "saved branch evidence: outcome={:?}, final_state_hash={}, evidence_hash={}",
        evidence.outcome(),
        evidence.final_state_hash(),
        evidence.hash()
    );
    Ok(())
}

fn compare_evidence(before_path: &Path, after_path: &Path) -> Result<()> {
    let before = load_evidence(before_path)?;
    let after = load_evidence(after_path)?;
    let report = before.compare(&after)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
