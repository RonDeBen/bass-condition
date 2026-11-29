use crate::{AudioChunk, PreparedAudio};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use shared_models::{
    audio_status::{Begin, Memory, Queued, State, Status, Stop},
    audio_wire::{encode_begin, encode_header, BLOCK_BYTES, BLOCK_FRAMES},
};
use std::{
    error::Error as StdError,
    fmt,
    io::Read,
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

/// Explicit HTTP-only endpoints. Constructing a client makes no connection.
/// IP socket addresses avoid uninterruptible DNS and environment proxy discovery.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    pub control: SocketAddr,
    pub upload: SocketAddr,
    pub request_timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct PlaybackOptions {
    /// Elapsed-time status sampling after prefill, independent of block submission.
    pub status_interval: Duration,
    /// Reference diagnostic mode; still no status requests between initial prefill blocks.
    pub status_per_block: bool,
    pub full_retry_timeout: Duration,
    pub retry_wait: Duration,
    pub drain_slack: Duration,
    pub cleanup_timeout: Duration,
}
impl Default for PlaybackOptions {
    fn default() -> Self {
        Self {
            status_interval: Duration::from_secs(1),
            status_per_block: false,
            full_retry_timeout: Duration::from_secs(5),
            retry_wait: Duration::from_millis(10),
            drain_slack: Duration::from_secs(5),
            cleanup_timeout: Duration::from_secs(3),
        }
    }
}

/// Cloneable cooperative cancellation. Does not interrupt an in-flight request.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Operation {
    Begin,
    Upload,
    Status,
    Stop,
}

#[derive(Debug, Clone, Serialize)]
pub enum Failure {
    Invalid(&'static str),
    Rejected {
        operation: Operation,
        status: u16,
    },
    /// Request/response failure: acceptance of this mutation cannot be established.
    Uncertain {
        operation: Operation,
    },
    ObservationFailed,
    Protocol(&'static str),
    IdentityChanged,
    Device {
        state: State,
    },
    PowerPolicy,
    Deadline(&'static str),
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientError {
    pub failure: Failure,
    pub playback_id: Option<u32>,
    /// Last decoded observation before cleanup; preserves device failure diagnostics.
    pub status_at_failure: Option<Box<Status>>,
    /// None means cleanup succeeded, or no known identity exists to clean up.
    pub cleanup_failure: Option<Failure>,
    pub metrics: Box<Metrics>,
}
impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.failure)?;
        if let Some(error) = self
            .status_at_failure
            .as_ref()
            .and_then(|status| status.error.as_ref())
        {
            write!(f, "; device: {error}")?;
        }
        if let Some(e) = &self.cleanup_failure {
            write!(f, "; cleanup: {e:?}")?;
        }
        Ok(())
    }
}
impl StdError for ClientError {}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Metrics {
    pub control_requests: u64,
    pub upload_requests: u64,
    pub status_requests: u64,
    pub full_rejections: u64,
    pub accepted_blocks: u64,
    pub accepted_frames: u32,
    pub max_ack_gap_ms: u64,
    pub elapsed_ms: u64,
    pub max_status_request_ms: u64,
    pub last_status: Option<Box<Status>>,
    /// Minimum observed values for each heap field, not a continuous measurement.
    pub sampled_memory_minima: Option<Memory>,
}

impl Metrics {
    fn record_request(&mut self, operation: Operation) {
        match operation {
            Operation::Upload => self.upload_requests += 1,
            Operation::Status => {
                self.status_requests += 1;
                self.control_requests += 1;
            }
            _ => self.control_requests += 1,
        }
    }

    fn record_accepted_chunk(
        &mut self,
        chunk: AudioChunk<'_>,
        ack_gap: Duration,
        elapsed: Duration,
    ) {
        self.accepted_blocks += 1;
        self.accepted_frames = chunk.first_frame + (chunk.pcm.len() / 2) as u32;
        self.max_ack_gap_ms = self.max_ack_gap_ms.max(millis(ack_gap));
        self.elapsed_ms = millis(elapsed);
    }

    fn record_observation(&mut self, elapsed: Duration, status: Option<&Status>) {
        self.max_status_request_ms = self.max_status_request_ms.max(millis(elapsed));
        let Some(status) = status else {
            return;
        };
        self.last_status = Some(Box::new(status.clone()));
        let Some(memory) = &status.memory else {
            return;
        };
        let Some(minima) = &mut self.sampled_memory_minima else {
            self.sampled_memory_minima = Some(memory.clone());
            return;
        };
        for (minimum, sample) in [
            (&mut minima.internal, &memory.internal),
            (&mut minima.dma, &memory.dma),
        ] {
            minimum.free = minimum.free.min(sample.free);
            minimum.minimum = minimum.minimum.min(sample.minimum);
            minimum.largest = minimum.largest.min(sample.largest);
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PlaybackSummary {
    pub playback_id: u32,
    pub frames: u32,
    pub metrics: Metrics,
    pub final_status: Status,
}

/// Events do not retain PCM. Callbacks must be short/nonblocking; slow callbacks
/// can starve the receiver. A caller may run `play` in its own worker thread.
pub enum Progress<'a> {
    Began { playback_id: u32, frames: u32 },
    Queued { frames: u32, metrics: &'a Metrics },
    Status(&'a Status),
    Complete(&'a PlaybackSummary),
}

/// Private HTTP adapter; no public transport plugins or background networking.
struct Http {
    agent: ureq::Agent,
    config: ConnectionConfig,
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

#[derive(Deserialize)]
struct FullRejection {
    accepted: bool,
}
impl Reply {
    fn json<T: DeserializeOwned>(&self) -> Result<T, Failure> {
        serde_json::from_slice(&self.body).map_err(|_| Failure::Protocol("invalid JSON response"))
    }
}

enum Body<'a> {
    Bytes(&'a [u8]),
    Chunk { header: &'a [u8; 8], pcm: &'a [u8] },
}

impl Http {
    fn request(
        &self,
        operation: Operation,
        body: Option<Body<'_>>,
        cap: Duration,
        metrics: &mut Metrics,
    ) -> Result<Reply, Failure> {
        let (endpoint, path) = match operation {
            Operation::Begin => (self.config.control, "/audio/begin"),
            Operation::Upload => (self.config.upload, "/audio/chunk"),
            Operation::Status => (self.config.control, "/audio/status"),
            Operation::Stop => (self.config.control, "/audio/stop"),
        };
        metrics.record_request(operation);
        let url = format!("http://{endpoint}{path}");
        let request = self
            .agent
            .request(if body.is_some() { "POST" } else { "GET" }, &url)
            .timeout(self.config.request_timeout.min(cap))
            .set("Connection", "close")
            .set("Content-Type", "application/octet-stream");
        let result = match body {
            Some(Body::Bytes(body)) => request.send_bytes(body),
            Some(Body::Chunk { header, pcm }) => request
                .set("Content-Length", &(header.len() + pcm.len()).to_string())
                .send(std::io::Cursor::new(header.as_slice()).chain(std::io::Cursor::new(pcm))),
            None => request.call(),
        };
        let response = match result {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(_) => return Err(request_failure(operation)),
        };
        let status = response.status();
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(8193)
            .read_to_end(&mut bytes)
            .map_err(|_| request_failure(operation))?;
        if bytes.len() > 8192 {
            return Err(request_failure(operation));
        }
        Ok(Reply {
            status,
            body: bytes,
        })
    }
}

fn request_failure(operation: Operation) -> Failure {
    match operation {
        Operation::Status => Failure::ObservationFailed,
        _ => Failure::Uncertain { operation },
    }
}

pub struct Client {
    http: Http,
}

struct PlaybackAttempt {
    started: Instant,
    identity: Option<u32>,
    metrics: Metrics,
}

impl Client {
    pub fn new(config: ConnectionConfig) -> Result<Self, ClientError> {
        if config.request_timeout.is_zero() || config.request_timeout > Duration::from_secs(30) {
            return Err(simple_error(Failure::Invalid(
                "request timeout must be >0 and <=30s",
            )));
        }
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .try_proxy_from_env(false)
            .max_idle_connections(0)
            .max_idle_connections_per_host(0)
            .build();
        Ok(Self {
            http: Http { agent, config },
        })
    }

    pub fn status(&self) -> Result<Status, ClientError> {
        self.observe(Duration::MAX, &mut Metrics::default())
            .map_err(simple_error)
    }

    /// Requests identity-scoped stop and observes terminal cleanup. A 202 alone
    /// is not returned as success. Cleanup is deliberately not cancellable.
    pub fn stop(&self, playback_id: u32, timeout: Duration) -> Result<Status, ClientError> {
        if timeout.is_zero() || timeout > Duration::from_secs(30) {
            return Err(simple_error(Failure::Invalid(
                "cleanup timeout must be >0 and <=30s",
            )));
        }
        let mut metrics = Metrics::default();
        self.cleanup(playback_id, None, timeout, &mut metrics)
            .map_err(|failure| ClientError {
                failure,
                playback_id: Some(playback_id),
                status_at_failure: metrics.last_status.clone(),
                cleanup_failure: None,
                metrics: Box::new(metrics),
            })
    }

    /// Owns begin, ordered borrowed-chunk submission, 429-only retry, drain and
    /// identity-safe failure cleanup. No automatic whole-playback retries.
    pub fn play(
        &self,
        audio: &PreparedAudio,
        options: &PlaybackOptions,
        cancellation: &CancellationToken,
        mut progress: impl FnMut(Progress<'_>),
    ) -> Result<PlaybackSummary, ClientError> {
        validate_options(options).map_err(simple_error)?;
        check_cancel(cancellation).map_err(simple_error)?;
        let mut attempt = PlaybackAttempt {
            started: Instant::now(),
            identity: None,
            metrics: Metrics::default(),
        };
        let prior = self
            .check_ready(cancellation, &mut attempt.metrics)
            .map_err(|failure| prebegin_error(failure, attempt.metrics.clone(), attempt.started))?;
        let result = (|| {
            let begin = self.begin_playback(audio, &prior, &mut attempt)?;
            progress(Progress::Began {
                playback_id: begin.playback_id,
                frames: audio.frames(),
            });
            self.submit_chunks(
                audio,
                &begin,
                options,
                cancellation,
                &mut progress,
                &mut attempt,
            )?;
            let final_status = self.wait_for_completion(
                audio,
                begin.playback_id,
                options,
                cancellation,
                &mut progress,
                &mut attempt.metrics,
            )?;
            restored(&final_status, prior.wifi_ps)?;
            attempt.metrics.elapsed_ms = millis(attempt.started.elapsed());
            let summary = PlaybackSummary {
                playback_id: begin.playback_id,
                frames: audio.frames(),
                metrics: attempt.metrics.clone(),
                final_status,
            };
            progress(Progress::Complete(&summary));
            check_cancel(cancellation)?;
            Ok(summary)
        })();
        result.map_err(|failure| {
            let status_at_failure = attempt.metrics.last_status.clone();
            let cleanup_failure = attempt.identity.and_then(|id| {
                self.cleanup(
                    id,
                    prior.wifi_ps,
                    options.cleanup_timeout,
                    &mut attempt.metrics,
                )
                .err()
            });
            attempt.metrics.elapsed_ms = millis(attempt.started.elapsed());
            ClientError {
                failure,
                playback_id: attempt.identity,
                status_at_failure,
                cleanup_failure,
                metrics: Box::new(attempt.metrics),
            }
        })
    }

    fn check_ready(
        &self,
        cancellation: &CancellationToken,
        metrics: &mut Metrics,
    ) -> Result<Status, Failure> {
        let prior = self.observe(Duration::MAX, metrics)?;
        if !matches!(
            prior.state,
            State::Idle | State::Complete | State::Stopped | State::Error
        ) {
            return Err(Failure::Protocol("receiver not ready for begin"));
        }
        if prior.wifi_ps_read_error != 0 || prior.wifi_ps.is_none() {
            return Err(Failure::PowerPolicy);
        }
        check_cancel(cancellation)?;
        Ok(prior)
    }

    fn begin_playback(
        &self,
        audio: &PreparedAudio,
        prior: &Status,
        attempt: &mut PlaybackAttempt,
    ) -> Result<Begin, Failure> {
        let reply = self.http.request(
            Operation::Begin,
            Some(Body::Bytes(&encode_begin(audio.frames()).unwrap())),
            Duration::MAX,
            &mut attempt.metrics,
        )?;
        // Preserve an explicitly returned new identity even if the remaining
        // begin fields are malformed; never infer an ID from status.
        if reply.status == 200 {
            attempt.identity = serde_json::from_slice::<serde_json::Value>(&reply.body)
                .ok()
                .and_then(|v| v.get("playback_id").and_then(|id| id.as_u64()))
                .and_then(|id| u32::try_from(id).ok())
                .filter(|id| *id > prior.playback_id);
        }
        require_status(&reply, 200, Operation::Begin)?;
        let begin: Begin = reply.json().map_err(|_| Failure::Uncertain {
            operation: Operation::Begin,
        })?;
        let id = attempt.identity.ok_or(Failure::Uncertain {
            operation: Operation::Begin,
        })?;
        if begin.block_bytes != BLOCK_BYTES
            || !matches!(begin.slots, 2 | 4)
            || begin.prefill_frames != audio.frames().min(begin.slots * BLOCK_FRAMES)
            || begin.transport != "Http"
        {
            return Err(Failure::Protocol(
                "incompatible begin geometry or transport",
            ));
        }
        let initial = self.observe(Duration::MAX, &mut attempt.metrics)?;
        validate_status(&initial, id, audio.frames())?;
        if initial.state != State::Prefill
            || initial.received_frames != 0
            || initial.submitted_frames != 0
            || initial.queued_frames != 0
        {
            return Err(Failure::Protocol("begin did not create empty prefill"));
        }
        Ok(begin)
    }

    fn submit_chunks(
        &self,
        audio: &PreparedAudio,
        begin: &Begin,
        options: &PlaybackOptions,
        cancellation: &CancellationToken,
        progress: &mut impl FnMut(Progress<'_>),
        attempt: &mut PlaybackAttempt,
    ) -> Result<(), Failure> {
        let mut last_status = Instant::now();
        let mut last_ack = attempt.started;
        for chunk in audio.chunks() {
            self.upload_chunk_with_retry(
                begin.playback_id,
                chunk,
                options,
                cancellation,
                &mut attempt.metrics,
            )?;
            let ack_gap = last_ack.elapsed();
            last_ack = Instant::now();
            attempt
                .metrics
                .record_accepted_chunk(chunk, ack_gap, attempt.started.elapsed());
            progress(Progress::Queued {
                frames: attempt.metrics.accepted_frames,
                metrics: &attempt.metrics,
            });
            check_cancel(cancellation)?;
            if attempt.metrics.accepted_frames >= begin.prefill_frames
                && (options.status_per_block || last_status.elapsed() >= options.status_interval)
            {
                let status = self.observe(Duration::MAX, &mut attempt.metrics)?;
                validate_status(&status, begin.playback_id, audio.frames())?;
                progress(Progress::Status(&status));
                last_status = Instant::now();
            }
        }
        Ok(())
    }

    fn upload_chunk_with_retry(
        &self,
        id: u32,
        chunk: AudioChunk<'_>,
        options: &PlaybackOptions,
        cancellation: &CancellationToken,
        metrics: &mut Metrics,
    ) -> Result<(), Failure> {
        check_cancel(cancellation)?;
        let deadline = Instant::now() + options.full_retry_timeout;
        let header = encode_header(id, chunk.first_frame);
        loop {
            check_cancel(cancellation)?;
            let reply = self.http.request(
                Operation::Upload,
                Some(Body::Chunk {
                    header: &header,
                    pcm: chunk.pcm,
                }),
                remaining(deadline, "full retry")?,
                metrics,
            )?;
            if reply.status == 429 {
                let rejection: FullRejection = reply.json().map_err(|_| Failure::Uncertain {
                    operation: Operation::Upload,
                })?;
                if rejection.accepted {
                    return Err(Failure::Uncertain {
                        operation: Operation::Upload,
                    });
                }
                metrics.full_rejections += 1;
                wait(
                    options.retry_wait.min(remaining(deadline, "full retry")?),
                    cancellation,
                )?;
                continue;
            }
            require_status(&reply, 200, Operation::Upload)?;
            let queued: Queued = reply.json().map_err(|_| Failure::Uncertain {
                operation: Operation::Upload,
            })?;
            if !queued.queued {
                return Err(Failure::Uncertain {
                    operation: Operation::Upload,
                });
            }
            return Ok(());
        }
    }

    fn wait_for_completion(
        &self,
        audio: &PreparedAudio,
        id: u32,
        options: &PlaybackOptions,
        cancellation: &CancellationToken,
        progress: &mut impl FnMut(Progress<'_>),
        metrics: &mut Metrics,
    ) -> Result<Status, Failure> {
        let deadline = Instant::now() + audio.duration() + options.drain_slack;
        loop {
            check_cancel(cancellation)?;
            let status = self.observe(remaining(deadline, "drain")?, metrics)?;
            validate_status(&status, id, audio.frames())?;
            progress(Progress::Status(&status));
            if status.state == State::Complete {
                if status.received_frames != audio.frames()
                    || status.submitted_frames != audio.frames()
                    || status.queued_frames != 0
                {
                    return Err(Failure::Protocol("completion frame accounting mismatch"));
                }
                return Ok(status);
            }
            wait(
                Duration::from_millis(20).min(remaining(deadline, "drain")?),
                cancellation,
            )?;
        }
    }

    fn observe(&self, cap: Duration, metrics: &mut Metrics) -> Result<Status, Failure> {
        let started = Instant::now();
        let result = self.fetch_status(cap, metrics);
        metrics.record_observation(started.elapsed(), result.as_ref().ok());
        result
    }

    fn fetch_status(&self, cap: Duration, metrics: &mut Metrics) -> Result<Status, Failure> {
        let reply = self.http.request(Operation::Status, None, cap, metrics)?;
        require_status(&reply, 200, Operation::Status)?;
        reply.json()
    }

    fn cleanup(
        &self,
        id: u32,
        saved_ps: Option<u32>,
        timeout: Duration,
        metrics: &mut Metrics,
    ) -> Result<Status, Failure> {
        let deadline = Instant::now() + timeout;
        let reply = self.http.request(
            Operation::Stop,
            Some(Body::Bytes(&id.to_le_bytes())),
            remaining(deadline, "cleanup")?,
            metrics,
        )?;
        require_status(&reply, 202, Operation::Stop)?;
        if !reply.json::<Stop>()?.stop_requested {
            return Err(Failure::Protocol("stop not acknowledged"));
        }
        loop {
            let status = self.observe(remaining(deadline, "cleanup")?, metrics)?;
            if status.playback_id != id {
                return Err(Failure::IdentityChanged);
            }
            if status.state.terminal() {
                restored(&status, saved_ps)?;
                // Device errors (including cleanup failures) cannot establish silence.
                if status.i2s_errors != 0
                    || status.error.as_deref() == Some("PowerSave")
                    || status.error.as_deref() == Some("I2s")
                {
                    return Err(Failure::Device {
                        state: status.state,
                    });
                }
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(20).min(remaining(deadline, "cleanup")?));
        }
    }
}

fn simple_error(failure: Failure) -> ClientError {
    ClientError {
        failure,
        playback_id: None,
        status_at_failure: None,
        cleanup_failure: None,
        metrics: Box::default(),
    }
}
fn prebegin_error(failure: Failure, mut metrics: Metrics, started: Instant) -> ClientError {
    metrics.elapsed_ms = millis(started.elapsed());
    ClientError {
        failure,
        playback_id: None,
        status_at_failure: metrics.last_status.clone(),
        cleanup_failure: None,
        metrics: Box::new(metrics),
    }
}
fn require_status(reply: &Reply, expected: u16, operation: Operation) -> Result<(), Failure> {
    if reply.status == expected {
        return Ok(());
    }
    if (200..400).contains(&reply.status) {
        return Err(Failure::Uncertain { operation });
    }
    Err(Failure::Rejected {
        operation,
        status: reply.status,
    })
}
fn validate_status(status: &Status, id: u32, total: u32) -> Result<(), Failure> {
    if status.playback_id != id {
        return Err(Failure::IdentityChanged);
    }
    if status.total_frames != total
        || status.received_frames > total
        || status.submitted_frames > status.received_frames
        || status.transport != "Http"
    {
        return Err(Failure::Protocol("invalid status accounting or transport"));
    }
    if status.error.is_some()
        || status.underruns != 0
        || status.i2s_errors != 0
        || matches!(
            status.state,
            State::Error | State::Stopped | State::Cleaning | State::Idle
        )
    {
        return Err(Failure::Device {
            state: status.state,
        });
    }
    Ok(())
}
fn restored(status: &Status, saved: Option<u32>) -> Result<(), Failure> {
    if status.wifi_ps_read_error != 0
        || status.wifi_ps.is_none()
        || saved.is_some_and(|ps| status.wifi_ps != Some(ps))
    {
        return Err(Failure::PowerPolicy);
    }
    Ok(())
}
fn check_cancel(token: &CancellationToken) -> Result<(), Failure> {
    if token.is_cancelled() {
        Err(Failure::Cancelled)
    } else {
        Ok(())
    }
}
fn remaining(deadline: Instant, name: &'static str) -> Result<Duration, Failure> {
    let time = deadline.saturating_duration_since(Instant::now());
    if time.is_zero() {
        Err(Failure::Deadline(name))
    } else {
        Ok(time)
    }
}
fn wait(duration: Duration, token: &CancellationToken) -> Result<(), Failure> {
    let deadline = Instant::now() + duration;
    loop {
        check_cancel(token)?;
        let time = deadline.saturating_duration_since(Instant::now());
        if time.is_zero() {
            return Ok(());
        }
        thread::sleep(time.min(Duration::from_millis(10)));
    }
}
fn millis(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128) as u64
}
fn validate_options(o: &PlaybackOptions) -> Result<(), Failure> {
    for (d, max) in [
        (o.status_interval, 30),
        (o.full_retry_timeout, 30),
        (o.retry_wait, 1),
        (o.drain_slack, 30),
        (o.cleanup_timeout, 30),
    ] {
        if d.is_zero() || d > Duration::from_secs(max) {
            return Err(Failure::Invalid(
                "playback durations must be nonzero and bounded",
            ));
        }
    }
    Ok(())
}
