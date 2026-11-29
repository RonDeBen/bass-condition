//! Minimal reusable worker/cancellation boundary, not a server or signal policy.
use billy_client::{
    CancellationToken, Client, ConnectionConfig, PlaybackOptions, PrepareOptions, PreparedAudio,
};
use std::{net::SocketAddr, time::Duration};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let source = args
        .next()
        .ok_or("usage: play SOURCE CONTROL_SOCKET UPLOAD_SOCKET")?;
    let control: SocketAddr = args.next().ok_or("missing control socket")?.parse()?;
    let upload: SocketAddr = args.next().ok_or("missing upload socket")?.parse()?;
    let audio = PreparedAudio::from_path(source, PrepareOptions::default())?;
    let client = Client::new(ConnectionConfig {
        control,
        upload,
        request_timeout: Duration::from_secs(2),
    })?;
    let cancellation = CancellationToken::default();
    // An embedding application retains this handle and calls cancel() when needed.
    let worker_cancellation = cancellation.clone();
    let worker = std::thread::spawn(move || {
        client.play(
            &audio,
            &PlaybackOptions::default(),
            &worker_cancellation,
            |_| {},
        )
    });
    let summary = worker.join().map_err(|_| "playback worker panicked")??;
    println!("Complete: {} frames", summary.frames);
    Ok(())
}
