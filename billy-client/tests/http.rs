use billy_client::*;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    Full,
    LostAck,
    MalformedAck,
    WrongId,
    BadStatus,
    StopFailure,
    BadBegin,
    LostBegin,
    BadComplete,
    PowerFailure,
    Redirect,
    Oversized,
    BadFull,
    NeverComplete,
    StopStuck,
    Chunked,
    DeviceError,
}

struct Device {
    mode: Mode,
    id: u32,
    total: u32,
    received: u32,
    occupancy: u32,
    peak: u32,
    checksum: u64,
    begins: u32,
    uploads: u64,
    stops: u32,
    statuses: u32,
    state: &'static str,
    drain_polls: u32,
    rejected_last: bool,
}
impl Device {
    fn status(&self) -> Value {
        json!({
            "playback_id": if self.mode == Mode::WrongId && self.received > 0 {self.id + 1} else {self.id},
            "state": if self.mode == Mode::DeviceError && self.received > 0 && self.state != "Stopped" {"Error"} else {self.state},
            "transport": "Http",
            "error": if self.mode == Mode::DeviceError && self.received > 0 && self.state != "Stopped" {Some("Starved")} else {None},
            "total_frames": self.total, "received_frames": self.received,
            "submitted_frames": if self.state == "Complete" && self.mode == Mode::BadComplete {self.received - 1} else {self.received},
            "queued_frames": 0, "underruns": 0, "i2s_errors": 0,
            "wifi_ps": if self.mode == Mode::PowerFailure && self.state == "Complete" {0} else {1},
            "wifi_ps_read_error": 0,
            "memory": {
                "internal_8bit": {"free": if self.received > 0 && self.state != "Stopped" {80000} else {220000}, "minimum": 75000, "largest": 60000},
                "internal_dma": {"free": if self.received > 0 && self.state != "Stopped" {70000} else {210000}, "minimum": 65000, "largest": 50000}
            }
        })
    }
    fn request(&mut self, path: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
        let (code, value) = match path {
            "/audio/begin" => {
                assert!(matches!(self.state, "Idle" | "Complete" | "Stopped"));
                self.id += 1;
                self.begins += 1;
                self.total = shared_models::audio_wire::begin(body).unwrap();
                self.received = 0;
                self.occupancy = 0;
                self.checksum = 0;
                self.drain_polls = 0;
                self.state = "Prefill";
                if self.mode == Mode::LostBegin {
                    return None;
                }
                (
                    200,
                    json!({"playback_id":self.id,"block_bytes": if self.mode == Mode::BadBegin {1} else {8192},
                    "slots":2,"prefill_frames":self.total.min(8192),"transport":"Http"}),
                )
            }
            "/audio/chunk" => {
                self.uploads += 1;
                assert_eq!(u32::from_le_bytes(body[..4].try_into().unwrap()), self.id);
                assert_eq!(
                    u32::from_le_bytes(body[4..8].try_into().unwrap()),
                    self.received
                );
                let frames = (body.len() as u32 - 8) / 2;
                assert!(frames > 0 && frames <= 4096);
                assert!(frames == 4096 || self.received + frames == self.total);
                if self.mode == Mode::Full {
                    return Some((429, br#"{"accepted":false}"#.to_vec()));
                }
                if self.mode == Mode::BadFull {
                    return Some((429, br#"{"accepted":true}"#.to_vec()));
                }
                if self.occupancy == 2 && !self.rejected_last {
                    self.rejected_last = true;
                    self.occupancy -= 1; // A finite two-slot consumer releases storage.
                    return Some((429, br#"{"accepted":false}"#.to_vec()));
                }
                self.rejected_last = false;
                self.occupancy += 1;
                self.peak = self.peak.max(self.occupancy);
                for byte in &body[8..] {
                    self.checksum = self.checksum.wrapping_mul(31).wrapping_add(*byte as u64);
                }
                self.received += frames;
                self.state = if self.received == self.total {
                    "Draining"
                } else if self.occupancy == 2 {
                    "Playing"
                } else {
                    "Prefill"
                };
                match self.mode {
                    Mode::LostAck => return None,
                    Mode::MalformedAck => return Some((200, br#"{"queued":false}"#.to_vec())),
                    Mode::Redirect => return Some((307, br#"{}"#.to_vec())),
                    Mode::Oversized => return Some((200, vec![b' '; 8193])),
                    _ => {}
                }
                (200, json!({"queued":true}))
            }
            "/audio/stop" => {
                self.stops += 1;
                let id = u32::from_le_bytes(body.try_into().unwrap());
                if id != self.id {
                    (409, json!({"accepted":false}))
                } else if self.mode == Mode::StopFailure {
                    (500, json!({"accepted":false}))
                } else {
                    self.state = if self.mode == Mode::StopStuck {
                        "Cleaning"
                    } else {
                        "Stopped"
                    };
                    self.occupancy = 0;
                    (202, json!({"stop_requested":true}))
                }
            }
            "/audio/status" => {
                self.statuses += 1;
                if self.mode == Mode::BadStatus && self.received > 0 {
                    return Some((500, b"{}".to_vec()));
                }
                if self.state == "Draining" {
                    self.drain_polls += 1;
                    if self.drain_polls >= 3 && self.mode != Mode::NeverComplete {
                        self.state = "Complete";
                        self.occupancy = 0;
                    }
                }
                (200, self.status())
            }
            _ => panic!("unexpected route"),
        };
        Some((code, serde_json::to_vec(&value).unwrap()))
    }
}

struct Server {
    client: Client,
    device: Arc<Mutex<Device>>,
    done: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn new(mode: Mode) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let endpoint = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let device = Arc::new(Mutex::new(Device {
            mode,
            id: 0,
            total: 0,
            received: 0,
            occupancy: 0,
            peak: 0,
            checksum: 0,
            begins: 0,
            uploads: 0,
            stops: 0,
            statuses: 0,
            state: "Idle",
            drain_polls: 0,
            rejected_last: false,
        }));
        let done = Arc::new(AtomicBool::new(false));
        let state = device.clone();
        let end = done.clone();
        let worker = thread::spawn(move || {
            while !end.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((socket, _)) => serve(socket, &state),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        });
        let client = Client::new(ConnectionConfig {
            control: endpoint,
            upload: endpoint,
            request_timeout: Duration::from_millis(200),
        })
        .unwrap();
        Self {
            client,
            device,
            done,
            worker: Some(worker),
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn serve(mut socket: TcpStream, device: &Mutex<Device>) {
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut reader = BufReader::new(&mut socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap().to_owned();
    let mut length = 0;
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
            length = n.trim().parse::<usize>().unwrap();
        }
    }
    assert!(length <= 8200);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    drop(reader);
    let (reply, chunked) = {
        let mut device = device.lock().unwrap();
        (device.request(&path, &body), device.mode == Mode::Chunked)
    };
    if let Some((code, data)) = reply {
        if chunked {
            let headers = format!(
                "HTTP/1.1 {code} Test\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
            );
            let _ = socket.write_all(headers.as_bytes());
            for part in data.chunks(7) {
                let _ = write!(socket, "{:x}\r\n", part.len());
                let _ = socket.write_all(part);
                let _ = socket.write_all(b"\r\n");
            }
            let _ = socket.write_all(b"0\r\n\r\n");
            return;
        }
        let headers = format!("HTTP/1.1 {code} Test\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n", data.len());
        let _ = socket
            .write_all(headers.as_bytes())
            .and_then(|_| socket.write_all(&data));
    }
}

fn audio(frames: usize) -> PreparedAudio {
    PreparedAudio::from_pcm((0..frames * 2).map(|n| (n % 251) as u8).collect()).unwrap()
}
fn options() -> PlaybackOptions {
    PlaybackOptions {
        full_retry_timeout: Duration::from_millis(80),
        cleanup_timeout: Duration::from_millis(100),
        ..Default::default()
    }
}

#[test]
fn ordered_two_slot_submission_drain_and_fresh_repeat() {
    let server = Server::new(Mode::Normal);
    let source = audio(4096 * 7 + 9);
    let checksum = source
        .pcm()
        .iter()
        .fold(0u64, |n, &b| n.wrapping_mul(31).wrapping_add(b as u64));
    for expected_id in [1, 2] {
        let summary = server
            .client
            .play(&source, &options(), &CancellationToken::default(), |_| {})
            .unwrap();
        assert_eq!(summary.playback_id, expected_id);
        assert_eq!(summary.frames, source.frames());
        assert_eq!(summary.metrics.accepted_frames, source.frames());
        assert_eq!(summary.metrics.accepted_blocks, 8);
        assert_eq!(summary.metrics.full_rejections, 6);
        assert_eq!(server.device.lock().unwrap().checksum, checksum);
        assert!(summary.metrics.status_requests < summary.metrics.upload_requests);
        assert_eq!(server.device.lock().unwrap().peak, 2);
    }
    assert_eq!(server.device.lock().unwrap().stops, 0);
}

#[test]
fn uncertain_uploads_are_never_retried_and_cleanup_is_explicit() {
    for mode in [
        Mode::LostAck,
        Mode::MalformedAck,
        Mode::Redirect,
        Mode::Oversized,
        Mode::BadFull,
    ] {
        let server = Server::new(mode);
        let error = server
            .client
            .play(&audio(1), &options(), &CancellationToken::default(), |_| {})
            .unwrap_err();
        assert!(matches!(
            error.failure,
            Failure::Uncertain {
                operation: Operation::Upload
            }
        ));
        assert_eq!(server.device.lock().unwrap().uploads, 1);
        assert_eq!(server.device.lock().unwrap().stops, 1);
        assert!(error.cleanup_failure.is_none());
    }
}

#[test]
fn full_deadline_and_cancellation_stop_known_identity() {
    let server = Server::new(Mode::Full);
    let error = server
        .client
        .play(
            &audio(4096),
            &options(),
            &CancellationToken::default(),
            |_| {},
        )
        .unwrap_err();
    // A request started just before the retry deadline can itself time out;
    // acceptance then remains uncertain and must not be retried.
    assert!(
        matches!(
            error.failure,
            Failure::Deadline("full retry")
                | Failure::Uncertain {
                    operation: Operation::Upload
                }
        ),
        "{:?}",
        error.failure
    );
    assert_eq!(server.device.lock().unwrap().stops, 1);
    let server = Server::new(Mode::Normal);
    let token = CancellationToken::default();
    let error = server
        .client
        .play(&audio(16384), &options(), &token, |event| {
            if matches!(event, Progress::Queued { .. }) {
                token.cancel();
            }
        })
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert_eq!(server.device.lock().unwrap().uploads, 1);
    assert_eq!(server.device.lock().unwrap().stops, 1);
    assert_eq!(server.device.lock().unwrap().state, "Stopped");
}

#[test]
fn cancellation_before_begin_never_contacts_receiver() {
    let server = Server::new(Mode::Normal);
    let token = CancellationToken::default();
    token.cancel();
    assert!(matches!(
        server
            .client
            .play(&audio(1), &options(), &token, |_| {})
            .unwrap_err()
            .failure,
        Failure::Cancelled
    ));
    assert_eq!(server.device.lock().unwrap().statuses, 0);
    assert_eq!(server.device.lock().unwrap().begins, 0);
}

#[test]
fn begin_uncertainty_never_guesses_identity_and_known_bad_geometry_is_cleaned() {
    let server = Server::new(Mode::LostBegin);
    let error = server
        .client
        .play(&audio(1), &options(), &CancellationToken::default(), |_| {})
        .unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Uncertain {
            operation: Operation::Begin
        }
    ));
    assert_eq!(error.playback_id, None);
    assert_eq!(server.device.lock().unwrap().stops, 0);
    let server = Server::new(Mode::BadBegin);
    let error = server
        .client
        .play(&audio(1), &options(), &CancellationToken::default(), |_| {})
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Protocol(_)));
    assert_eq!(server.device.lock().unwrap().uploads, 0);
    assert_eq!(server.device.lock().unwrap().stops, 1);
}

#[test]
fn status_identity_accounting_and_policy_failures_are_not_completion() {
    for mode in [
        Mode::WrongId,
        Mode::BadStatus,
        Mode::BadComplete,
        Mode::PowerFailure,
    ] {
        let server = Server::new(mode);
        let error = server
            .client
            .play(&audio(1), &options(), &CancellationToken::default(), |_| {})
            .unwrap_err();
        match mode {
            Mode::WrongId => assert!(matches!(error.failure, Failure::IdentityChanged)),
            Mode::BadStatus => assert!(matches!(
                error.failure,
                Failure::Rejected {
                    operation: Operation::Status,
                    ..
                }
            )),
            Mode::BadComplete => assert!(matches!(error.failure, Failure::Protocol(_))),
            Mode::PowerFailure => assert!(matches!(error.failure, Failure::PowerPolicy)),
            _ => unreachable!(),
        }
        assert_eq!(server.device.lock().unwrap().stops, 1);
    }
}

#[test]
fn receipts_preserve_failure_status_and_sampled_heap_minima_through_cleanup() {
    let server = Server::new(Mode::DeviceError);
    let error = server
        .client
        .play(&audio(1), &options(), &CancellationToken::default(), |_| {})
        .unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Device {
            state: State::Error
        }
    ));
    let failed = error.status_at_failure.unwrap();
    assert_eq!(failed.error.as_deref(), Some("Starved"));
    assert_eq!(failed.memory.unwrap().internal.free, 80000);
    assert_eq!(error.metrics.last_status.unwrap().state, State::Stopped);
    let minima = error.metrics.sampled_memory_minima.unwrap();
    assert_eq!(minima.internal.free, 80000);
    assert_eq!(minima.dma.free, 70000);
    assert!(error.cleanup_failure.is_none());
}

#[test]
fn primary_cancellation_and_cleanup_failure_are_both_reported() {
    let server = Server::new(Mode::StopFailure);
    let token = CancellationToken::default();
    let error = server
        .client
        .play(&audio(1), &options(), &token, |event| {
            if matches!(event, Progress::Queued { .. }) {
                token.cancel();
            }
        })
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert!(matches!(
        error.cleanup_failure,
        Some(Failure::Rejected {
            operation: Operation::Stop,
            status: 500
        })
    ));
}

#[test]
fn identity_scoped_stop_does_not_stop_another_playback() {
    let server = Server::new(Mode::Normal);
    let error = server
        .client
        .stop(9, Duration::from_millis(100))
        .unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Rejected {
            operation: Operation::Stop,
            status: 409
        }
    ));
    assert_eq!(server.device.lock().unwrap().state, "Idle");
}

#[test]
fn generated_song_length_has_bounded_receipts_and_checksum_receiver() {
    let server = Server::new(Mode::Normal);
    let source = audio(292 * 16000);
    let mut opts = options();
    opts.retry_wait = Duration::from_millis(1);
    opts.status_interval = Duration::from_millis(50);
    let expected = source
        .pcm()
        .iter()
        .fold(0u64, |n, &b| n.wrapping_mul(31).wrapping_add(b as u64));
    let summary = server
        .client
        .play(&source, &opts, &CancellationToken::default(), |_| {})
        .unwrap();
    assert_eq!(summary.frames, 292 * 16000);
    assert_eq!(server.device.lock().unwrap().checksum, expected);
    assert_eq!(server.device.lock().unwrap().peak, 2);
    assert!(summary.metrics.status_requests < summary.metrics.accepted_blocks / 4);
}

#[test]
fn golden_json_deserializes_typed_contract() {
    use shared_models::audio_status::{Begin, Queued, Stop};
    let begin: Begin =
        serde_json::from_str(include_str!("../../fixtures/audio-v1/begin.json")).unwrap();
    assert_eq!(begin.prefill_frames, 5);
    let status: Status =
        serde_json::from_str(include_str!("../../fixtures/audio-v1/status.json")).unwrap();
    assert_eq!(status.received_frames, 5);
    assert_eq!(status.state, State::Complete);
    assert_eq!(status.memory.unwrap().internal.minimum, 190000);
    let queued: Queued =
        serde_json::from_str(include_str!("../../fixtures/audio-v1/queued.json")).unwrap();
    let stop: Stop =
        serde_json::from_str(include_str!("../../fixtures/audio-v1/stop.json")).unwrap();
    assert!(queued.queued && stop.stop_requested);
}

#[test]
fn chunked_firmware_style_responses_and_reference_sampling() {
    let source = audio(4096 * 8);
    let server = Server::new(Mode::Chunked);
    let ordinary = server
        .client
        .play(&source, &options(), &CancellationToken::default(), |_| {})
        .unwrap();
    let opts = PlaybackOptions {
        status_per_block: true,
        ..options()
    };
    let reference = server
        .client
        .play(&source, &opts, &CancellationToken::default(), |_| {})
        .unwrap();
    assert!(reference.metrics.status_requests > ordinary.metrics.status_requests);
    assert_eq!(reference.frames, ordinary.frames);
}

#[test]
fn drain_and_stop_cleanup_deadlines_are_observed_not_assumed() {
    let server = Server::new(Mode::NeverComplete);
    let opts = PlaybackOptions {
        drain_slack: Duration::from_millis(60),
        ..options()
    };
    let error = server
        .client
        .play(&audio(1), &opts, &CancellationToken::default(), |_| {})
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Deadline("drain")));
    assert!(error.cleanup_failure.is_none());
    let server = Server::new(Mode::StopStuck);
    let token = CancellationToken::default();
    let error = server
        .client
        .play(&audio(1), &options(), &token, |event| {
            if matches!(event, Progress::Queued { .. }) {
                token.cancel();
            }
        })
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert!(matches!(
        error.cleanup_failure,
        Some(Failure::Deadline("cleanup") | Failure::ObservationFailed)
    ));
    assert_eq!(server.device.lock().unwrap().state, "Cleaning");
}

#[test]
fn cancellation_during_full_retry_is_cooperative_and_cleaned() {
    let server = Server::new(Mode::Full);
    let token = CancellationToken::default();
    let cancel = token.clone();
    let trigger = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        cancel.cancel();
    });
    let error = server
        .client
        .play(&audio(4096), &options(), &token, |_| {})
        .unwrap_err();
    trigger.join().unwrap();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert_eq!(server.device.lock().unwrap().stops, 1);
}
