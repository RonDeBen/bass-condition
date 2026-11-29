use billy_client::{
    CancellationToken, Client, ConnectionConfig, PlaybackOptions, PrepareOptions, PreparedAudio,
};
use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    time::Duration,
};

#[derive(Parser)]
#[command(about = "Audio-only native preparation and blocking HTTP playback (no motors)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prepare local MP3/PCM WAV and play over HTTP; hardware approval required.
    Play {
        #[command(flatten)]
        input: Input,
        #[command(flatten)]
        endpoint: Endpoint,
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        repeat: u32,
        /// Diagnostic reference mode (status after each post-prefill block).
        #[arg(long)]
        status_per_block: bool,
        /// Persist sanitized receipts; refuses to overwrite existing files.
        #[arg(long)]
        report: Option<PathBuf>,
    },
    /// Observe typed audio state; hardware approval required.
    Status {
        #[command(flatten)]
        endpoint: Endpoint,
    },
    /// Stop only this identity and wait for terminal cleanup; hardware approval required.
    Stop {
        #[command(flatten)]
        endpoint: Endpoint,
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        playback_id: u32,
    },
    /// Offline native preparation smoke check: metadata only, no network.
    Prepare {
        #[command(flatten)]
        input: Input,
    },
}

#[derive(Args)]
struct Input {
    file: PathBuf,
    #[arg(long, default_value_t = 0.125)]
    gain: f64,
    /// Output-frame excerpt origin (16000 Hz mono frame indices).
    #[arg(long, default_value_t = 0)]
    start_frame: u32,
    /// Output-frame excerpt length; defaults to remaining prepared frames.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    frames: Option<u32>,
}

#[derive(Args)]
struct Endpoint {
    /// Explicit IP literal; no discovery, DNS or proxy configuration.
    #[arg(long)]
    host: IpAddr,
    #[arg(long, default_value_t = 8080, value_parser = clap::value_parser!(u16).range(1..))]
    control_port: u16,
    #[arg(long, default_value_t = 8081, value_parser = clap::value_parser!(u16).range(1..))]
    upload_port: u16,
    #[arg(long, default_value_t = 2000, value_parser = clap::value_parser!(u64).range(1..=30000))]
    request_timeout_ms: u64,
}

impl Endpoint {
    fn client(&self) -> Result<Client, Box<dyn std::error::Error>> {
        Ok(Client::new(ConnectionConfig {
            control: SocketAddr::new(self.host, self.control_port),
            upload: SocketAddr::new(self.host, self.upload_port),
            request_timeout: Duration::from_millis(self.request_timeout_ms),
        })?)
    }
}

fn prepare(input: Input) -> Result<PreparedAudio, Box<dyn std::error::Error>> {
    let audio = PreparedAudio::from_path(input.file, PrepareOptions { gain: input.gain })?;
    if input.start_frame == 0 && input.frames.is_none() {
        return Ok(audio);
    }
    let end = match input.frames {
        Some(frames) => input
            .start_frame
            .checked_add(frames)
            .ok_or("excerpt frame overflow")?,
        None => audio.frames(),
    };
    Ok(audio.excerpt(input.start_frame..end)?)
}

fn run(cli: Cli) -> Result<bool, Box<dyn std::error::Error>> {
    match cli.command {
        Command::Prepare { input } => {
            let audio = prepare(input)?;
            println!(
                "{}",
                json!({ "frames": audio.frames(), "bytes": audio.pcm().len(),
                "rate": 16000, "channels": 1, "bits": 16, "seconds": audio.duration().as_secs_f64() })
            );
            Ok(true)
        }
        Command::Status { endpoint } => {
            println!(
                "{}",
                serde_json::to_string_pretty(&endpoint.client()?.status()?)?
            );
            Ok(true)
        }
        Command::Stop {
            endpoint,
            playback_id,
        } => {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &endpoint
                        .client()?
                        .stop(playback_id, Duration::from_secs(3))?
                )?
            );
            Ok(true)
        }
        Command::Play {
            input,
            endpoint,
            repeat,
            status_per_block,
            report,
        } => {
            let cancellation = CancellationToken::default();
            let signal = cancellation.clone();
            ctrlc::set_handler(move || signal.cancel())?;
            let gain = input.gain;
            let start_frame = input.start_frame;
            let audio = prepare(input)?;
            // Open receipts before networking; never overwrite source audio or existing work.
            let mut target = report
                .map(|p| OpenOptions::new().write(true).create_new(true).open(p))
                .transpose()?;
            let client = endpoint.client()?;
            let options = PlaybackOptions {
                status_per_block,
                ..Default::default()
            };
            let configuration = json!({
                "gain": gain, "start_frame": start_frame, "selected_frames": audio.frames(),
                "rate": 16000, "channels": 1, "bits": 16,
                "status_per_block": status_per_block,
                "status_interval_ms": options.status_interval.as_millis(),
                "retry_wait_ms": options.retry_wait.as_millis(),
                "full_retry_timeout_ms": options.full_retry_timeout.as_millis(),
                "request_timeout_ms": endpoint.request_timeout_ms
            });
            let mut success = true;
            if let Some(target) = target.as_mut() {
                target.write_all(b"[\n")?;
            }
            // Stream bounded per-repeat receipts; prepare once, no unbounded trial log.
            for trial in 0..repeat {
                let receipt: Value = match client.play(&audio, &options, &cancellation, |_| {}) {
                    Ok(summary) => {
                        println!(
                            "Complete: {} frames, {} blocks, {} full rejections",
                            summary.frames,
                            summary.metrics.accepted_blocks,
                            summary.metrics.full_rejections
                        );
                        json!({ "trial": trial + 1, "configuration": configuration, "result": "complete", "summary": summary })
                    }
                    Err(error) => {
                        eprintln!("Playback failed: {error}");
                        success = false;
                        json!({ "trial": trial + 1, "configuration": configuration, "result": "failed", "error": error })
                    }
                };
                if let Some(target) = target.as_mut() {
                    if trial != 0 {
                        target.write_all(b",\n")?;
                    }
                    serde_json::to_writer(&mut *target, &receipt)?;
                    target.flush()?;
                }
                if !success {
                    break;
                }
            }
            if let Some(target) = target.as_mut() {
                target.write_all(b"\n]\n")?;
            }
            Ok(success)
        }
    }
}

fn main() -> std::process::ExitCode {
    match run(Cli::parse()) {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_unscoped_stop_and_invalid_repeats() {
        assert!(Cli::try_parse_from(["billy-cli", "stop", "--host", "127.0.0.1"]).is_err());
        assert!(Cli::try_parse_from([
            "billy-cli",
            "play",
            "synthetic.wav",
            "--host",
            "127.0.0.1",
            "--repeat",
            "0"
        ])
        .is_err());
        assert!(
            Cli::try_parse_from(["billy-cli", "prepare", "synthetic.wav", "--frames", "0"])
                .is_err()
        );
        assert!(
            Cli::try_parse_from(["billy-cli", "status", "--host", "http://127.0.0.1"]).is_err()
        );
    }
}
