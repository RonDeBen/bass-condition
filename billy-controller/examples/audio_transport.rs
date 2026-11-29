use anyhow::{anyhow, Context, Result};
use embedded_svc::{
    http::Method,
    wifi::{ClientConfiguration, Configuration as WifiConfiguration},
};
use esp_idf_svc::{
    eventloop::EspSystemEventLoop,
    hal::{
        delay::{FreeRtos, TickType},
        gpio::{AnyIOPin, Pin},
        i2s::{
            config::{
                Config, DataBitWidth, SlotMode, StdClkConfig, StdConfig, StdGpioConfig,
                StdSlotConfig,
            },
            I2sDriver, I2sTx,
        },
        peripherals::Peripherals,
    },
    handle::RawHandle,
    http::server::{Configuration, EspHttpConnection, EspHttpServer, Request},
    io::Write as EspWrite,
    nvs::EspDefaultNvsPartition,
    sys,
    wifi::{BlockingWifi, EspWifi},
};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[path = "audio_transport/core.rs"]
mod core;
#[allow(dead_code)]
#[path = "../src/billy/hardware.rs"]
mod hardware;
#[path = "audio_transport/wire.rs"]
mod wire;

use core::{Core, Error, State, Transport, OUTPUT_FRAMES, SAMPLE_RATE};

const DMA_BUFFERS: u32 = 4;
const WRITE_TIMEOUT_MS: u32 = 50;
const INTERNAL_RESERVE: usize = 32 * 1024;
const DMA_RESERVE: usize = 8 * 1024;
const HTTP_PORT: u16 = 8080;
const UPLOAD_PORT: u16 = 8081;
const TCP_PORT: u16 = 8082;

struct Experiment {
    core: Core,
    saved_ps: Option<sys::wifi_ps_type_t>,
    writer_stack_min: u32,
    tcp_stack_min: u32,
    upload_stack_min: u32,
    main_stack_min: u32,
}

type Shared = Arc<Mutex<Experiment>>;
type HttpRequest<'a, 'b> = Request<&'a mut EspHttpConnection<'b>>;
type HttpResult = std::result::Result<(), esp_idf_svc::hal::io::EspIOError>;

fn heap(mask: u32) -> serde_json::Value {
    serde_json::json!({
        "free": unsafe { sys::heap_caps_get_free_size(mask) },
        "minimum": unsafe { sys::heap_caps_get_minimum_free_size(mask) },
        "largest": unsafe { sys::heap_caps_get_largest_free_block(mask) },
    })
}

fn memory() -> serde_json::Value {
    serde_json::json!({
        "internal_8bit": heap(sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_8BIT),
        "internal_dma": heap(sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_DMA),
    })
}

fn stack_min() -> u32 {
    // ESP-IDF's Xtensa FreeRTOS port reports bytes, unlike upstream words.
    unsafe { sys::uxTaskGetStackHighWaterMark(std::ptr::null_mut()) }
}

fn check_headroom() -> Result<()> {
    let internal =
        unsafe { sys::heap_caps_get_free_size(sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_8BIT) };
    let dma =
        unsafe { sys::heap_caps_get_free_size(sys::MALLOC_CAP_INTERNAL | sys::MALLOC_CAP_DMA) };
    if internal < INTERNAL_RESERVE || dma < DMA_RESERVE {
        return Err(anyhow!(
            "Insufficient measured headroom: internal={internal}, DMA={dma}; no playback"
        ));
    }
    Ok(())
}

fn begin(shared: &Shared, total: u32, transport: Transport) -> std::result::Result<u32, Error> {
    let mut e = shared.lock().unwrap();
    if e.saved_ps.is_some() {
        return Err(Error::Busy);
    }
    let mut ps = sys::wifi_ps_type_t_WIFI_PS_NONE;
    if unsafe { sys::esp_wifi_get_ps(&mut ps) } != 0 {
        log::error!("Could not read Wi-Fi power-save policy");
        return Err(Error::PowerSave);
    }
    let id = e.core.begin(total, transport)?;
    if unsafe { sys::esp_wifi_set_ps(sys::wifi_ps_type_t_WIFI_PS_NONE) } != 0 {
        log::error!("Could not disable Wi-Fi power save");
        e.core.fail(Error::PowerSave);
        return Err(Error::PowerSave);
    }
    e.saved_ps = Some(ps);
    log::info!("Playback {id}: {transport:?}, Wi-Fi PS {ps} -> NONE");
    Ok(id)
}

fn finish(shared: &Shared, output_ok: bool) {
    let mut e = shared.lock().unwrap();
    let mut restored = true;
    if let Some(ps) = e.saved_ps {
        if unsafe { sys::esp_wifi_set_ps(ps) } == 0 {
            e.saved_ps = None;
            log::info!("Restored Wi-Fi PS={ps}");
        } else {
            // Retain saved policy and block another begin until restoration succeeds.
            log::error!("Wi-Fi power-save restoration failed");
            restored = false;
        }
    }
    e.core.cleaned(output_ok);
    if !restored {
        e.core.error = Some(Error::PowerSave);
        e.core.state = State::Error;
    }
    log::info!(
        "Playback {}: {:?}, error={:?}, memory={}",
        e.core.id,
        e.core.state,
        e.core.error,
        memory()
    );
}

fn response(mut request: HttpRequest<'_, '_>, status: u16, body: &str) -> HttpResult {
    let raw = request.connection().handle();
    let fd = unsafe { sys::httpd_req_to_sockfd(raw) };
    let handle = unsafe { (*raw).handle };
    {
        let mut reply = request.into_response(
            status,
            None,
            &[
                ("Content-Type", "application/json"),
                ("Connection", "close"),
            ],
        )?;
        reply.write_all(body.as_bytes())?;
    }
    // Full/invalid requests can leave unread bytes. Never reuse that HTTP session.
    let result = unsafe { sys::httpd_sess_trigger_close(handle, fd) };
    if result != 0 {
        log::warn!("Could not schedule HTTP socket close: {result}");
    }
    Ok(())
}

fn reject(request: HttpRequest<'_, '_>, error: Error) -> HttpResult {
    log::warn!("Audio HTTP rejected: {error:?}");
    response(
        request,
        error.http_status(),
        &format!(r#"{{"error":"{error:?}","accepted":false}}"#),
    )
}

fn body_len(request: &HttpRequest<'_, '_>) -> std::result::Result<usize, Error> {
    if request.header("Transfer-Encoding").is_some() {
        return Err(Error::Invalid);
    }
    request
        .header("Content-Length")
        .and_then(|s| s.parse().ok())
        .ok_or(Error::Invalid)
}

fn read_http(
    request: &mut HttpRequest<'_, '_>,
    target: &mut [u8],
) -> std::result::Result<(), Error> {
    let fd = unsafe { sys::httpd_req_to_sockfd(request.connection().handle()) };
    let timeout = sys::timeval {
        tv_sec: 0,
        tv_usec: 500_000,
    };
    let rc = unsafe {
        sys::lwip_setsockopt(
            fd,
            sys::SOL_SOCKET as i32,
            sys::SO_RCVTIMEO as i32,
            &timeout as *const _ as *const std::ffi::c_void,
            std::mem::size_of_val(&timeout) as sys::socklen_t,
        )
    };
    if rc != 0 {
        log::error!(
            "HTTP receive timeout setup failed: {}",
            std::io::Error::last_os_error()
        );
        return Err(Error::Timeout);
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    wire::read_exact(
        |buf| {
            if Instant::now() >= deadline {
                return Err(Error::Timeout);
            }
            request.read(buf).map_err(|err| {
                log::warn!("HTTP body read failed: {err}");
                Error::Truncated
            })
        },
        target,
    )
}

fn control_server(shared: Shared) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        http_port: HTTP_PORT,
        ctrl_port: 32768,
        stack_size: 8192,
        ..Default::default()
    })?;
    for (path, transport) in [
        ("/audio/begin", Transport::Http),
        ("/audio/begin-tcp", Transport::Tcp),
    ] {
        let shared = shared.clone();
        server.fn_handler(path, Method::Post, move |mut request| -> HttpResult {
            if body_len(&request) != Ok(wire::BEGIN_BYTES) {
                return reject(request, Error::Invalid);
            }
            let mut body = [0; wire::BEGIN_BYTES];
            if let Err(error) = read_http(&mut request, &mut body) {
                return reject(request, error);
            }
            let result = wire::begin(&body).and_then(|total| begin(&shared, total, transport));
            match result {
                Ok(id) => {
                    let e = shared.lock().unwrap();
                    let slots = e.core.slot_count();
                    let prefill = e.core.total.min(slots as u32 * core::BLOCK_FRAMES);
                    drop(e);
                    response(
                        request,
                        200,
                        &format!(
                            r#"{{"playback_id":{id},"block_bytes":8192,"slots":{slots},"prefill_frames":{prefill},"transport":"{transport:?}"}}"#
                        ),
                    )
                }
                Err(error) => reject(request, error),
            }
        })?;
    }
    let stop_shared = shared.clone();
    server.fn_handler(
        "/audio/stop",
        Method::Post,
        move |mut request| -> HttpResult {
            if body_len(&request) != Ok(4) {
                return reject(request, Error::Invalid);
            }
            let mut body = [0; 4];
            if let Err(error) = read_http(&mut request, &mut body) {
                return reject(request, error);
            }
            let result = stop_shared
                .lock()
                .unwrap()
                .core
                .stop(u32::from_le_bytes(body));
            match result {
                Ok(()) => response(request, 202, r#"{"stop_requested":true}"#),
                Err(error) => reject(request, error),
            }
        },
    )?;
    server.fn_handler("/audio/status", Method::Get, move |request| -> HttpResult {
        let e = shared.lock().unwrap();
        let c = &e.core;
        let mut ps = sys::wifi_ps_type_t_WIFI_PS_NONE;
        let ps_rc = unsafe { sys::esp_wifi_get_ps(&mut ps) };
        let body = serde_json::json!({
            "playback_id": c.id, "state": format!("{:?}", c.state),
            "transport": format!("{:?}", c.transport),
            "error": c.error.map(|error| format!("{error:?}")),
            "total_frames": c.total, "received_frames": c.received,
            "submitted_frames": c.submitted, "queued_frames": c.queued_frames,
            "occupancy": c.occupancy(), "slots": c.slot_count(),
            "min_reserve_frames": c.min_reserve_frames, "max_occupancy": c.max_occupancy,
            "full_rejections": c.full_rejections, "underruns": c.underruns,
            "i2s_errors": c.i2s_errors, "drain_ms": c.drain_ms as u64,
            "max_write_gap_us": c.max_write_gap_us as u64,
            "writer_stack_min_bytes": e.writer_stack_min,
            "tcp_stack_min_bytes": e.tcp_stack_min,
            "upload_stack_min_bytes": e.upload_stack_min,
            "main_stack_min_bytes": e.main_stack_min,
            "control_stack_min_bytes": stack_min(),
            "wifi_ps": if ps_rc == 0 { Some(ps) } else { None },
            "wifi_ps_read_error": ps_rc,
            "memory": memory(),
            "internal_reserve_target": INTERNAL_RESERVE,
            "dma_reserve_target": DMA_RESERVE,
            "rate": SAMPLE_RATE, "dma_buffers": DMA_BUFFERS, "dma_frames": OUTPUT_FRAMES,
        })
        .to_string();
        drop(e);
        response(request, 200, &body)
    })?;
    Ok(server)
}

fn upload_server(shared: Shared) -> Result<EspHttpServer<'static>> {
    let mut server = EspHttpServer::new(&Configuration {
        http_port: UPLOAD_PORT,
        ctrl_port: 32769,
        stack_size: 6144,
        ..Default::default()
    })?;
    server.fn_handler(
        "/audio/chunk",
        Method::Post,
        move |mut request| -> HttpResult {
            let len = match body_len(&request) {
                Ok(len) if wire::message_len((len as u32).to_le_bytes()) == Ok(len) => len,
                _ => return reject(request, Error::Invalid),
            };
            let mut header = [0; wire::HEADER_BYTES];
            if let Err(error) = read_http(&mut request, &mut header) {
                return reject(request, error);
            }
            let (id, first) = wire::header(&header);
            let result = shared.lock().unwrap().core.reserve(
                id,
                first,
                len - wire::HEADER_BYTES,
                Transport::Http,
            );
            let mut reservation = match result {
                Ok(reservation) => reservation,
                Err(error) => return reject(request, error),
            };
            if let Err(error) = read_http(&mut request, &mut reservation.bytes[..reservation.len]) {
                let mut e = shared.lock().unwrap();
                e.core.release(reservation);
                e.core.fail_id(id, error);
                drop(e);
                return reject(request, error);
            }
            let result = {
                let mut e = shared.lock().unwrap();
                e.upload_stack_min = stack_min();
                e.core.commit(reservation)
            };
            match result {
                Ok(()) => response(request, 200, r#"{"queued":true}"#),
                Err(error) => reject(request, error),
            }
        },
    )?;
    Ok(server)
}

fn read_tcp(stream: &mut TcpStream, target: &mut [u8]) -> std::result::Result<(), Error> {
    let deadline = Instant::now() + Duration::from_secs(2);
    wire::read_exact(
        |buf| {
            if Instant::now() >= deadline {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "message deadline",
                ));
            }
            stream.read(buf)
        },
        target,
    )
}

fn tcp_session(mut stream: TcpStream, shared: &Shared) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    stream.set_nodelay(true)?;
    let mut handshake = [0; 4];
    read_tcp(&mut stream, &mut handshake).map_err(|e| anyhow!("{e:?}"))?;
    let id = u32::from_le_bytes(handshake);
    {
        let e = shared.lock().unwrap();
        if e.core.id != id || e.core.transport != Transport::Tcp || !e.core.active() {
            stream.write_all(&409u32.to_le_bytes())?;
            return Err(anyhow!("Stale TCP handshake"));
        }
    }
    stream.write_all(&200u32.to_le_bytes())?;
    let result = (|| -> std::result::Result<(), Error> {
        loop {
            shared.lock().unwrap().tcp_stack_min = stack_min();
            let mut prefix = [0; 4];
            read_tcp(&mut stream, &mut prefix)?;
            let len = wire::message_len(prefix)?;
            let mut header = [0; wire::HEADER_BYTES];
            read_tcp(&mut stream, &mut header)?;
            let (block_id, first) = wire::header(&header);
            if block_id != id {
                return Err(Error::Stale);
            }
            let reservation = shared.lock().unwrap().core.reserve(
                id,
                first,
                len - wire::HEADER_BYTES,
                Transport::Tcp,
            );
            let mut reservation = match reservation {
                Ok(reservation) => reservation,
                Err(Error::Full) => {
                    // Discard the bounded, unaccepted message to preserve stream framing.
                    let mut scratch = [0; 256];
                    let mut remaining = len - wire::HEADER_BYTES;
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while remaining != 0 {
                        if Instant::now() >= deadline {
                            return Err(Error::Timeout);
                        }
                        let n = remaining.min(scratch.len());
                        read_tcp(&mut stream, &mut scratch[..n])?;
                        remaining -= n;
                    }
                    stream
                        .write_all(&429u32.to_le_bytes())
                        .map_err(|_| Error::Truncated)?;
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Err(error) = read_tcp(&mut stream, &mut reservation.bytes[..reservation.len]) {
                shared.lock().unwrap().core.release(reservation);
                return Err(error);
            }
            shared.lock().unwrap().core.commit(reservation)?;
            stream
                .write_all(&200u32.to_le_bytes())
                .map_err(|_| Error::Truncated)?;
            let e = shared.lock().unwrap();
            if e.core.received == e.core.total {
                return Ok(());
            }
        }
    })();
    if let Err(error) = result {
        log::warn!("TCP playback {id}: {error:?}");
        shared.lock().unwrap().core.fail_id(id, error);
        // A failed error acknowledgment is logged; it is never treated as accepted.
        if let Err(err) = stream.write_all(&(error.http_status() as u32).to_le_bytes()) {
            log::warn!("TCP error response failed: {err}");
        }
        return Err(anyhow!("{error:?}"));
    }
    Ok(())
}

fn write_i2s(i2s: &mut I2sDriver<'_, I2sTx>, bytes: &[u8]) -> Result<()> {
    let deadline = Instant::now() + Duration::from_millis(WRITE_TIMEOUT_MS.into());
    let mut offset = 0;
    while offset < bytes.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(anyhow!("I2S write deadline"));
        }
        let ticks = TickType::new_millis(remaining.as_millis().max(1) as u64).ticks();
        let n = i2s.write(&bytes[offset..], ticks)?;
        if n == 0 {
            return Err(anyhow!("I2S made no progress"));
        }
        offset += n;
    }
    Ok(())
}

fn zero_tail(i2s: &mut I2sDriver<'_, I2sTx>) -> Result<()> {
    let silence = [0; OUTPUT_FRAMES * 4];
    // More than a complete DMA ring of zeros forces prior PCM through the FIFO.
    for _ in 0..=DMA_BUFFERS {
        write_i2s(i2s, &silence)?;
    }
    Ok(())
}

fn startup_step<T>(name: &str, operation: impl FnOnce() -> Result<T>) -> Result<T> {
    log::info!(
        "Startup before {name}: main_stack_min_bytes={}, memory={}",
        stack_min(),
        memory()
    );
    match operation() {
        Ok(value) => {
            log::info!(
                "Startup after {name}: main_stack_min_bytes={}, memory={}",
                stack_min(),
                memory()
            );
            Ok(value)
        }
        Err(error) => {
            log::error!("Startup failed in {name}: {error:#}");
            Err(error.context(format!("Startup step {name}")))
        }
    }
}

fn main() {
    sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    log::info!(
        "Startup diagnostics: IDF reset_reason={} (brownout={}, panic={}, software={})",
        unsafe { sys::esp_reset_reason() },
        sys::esp_reset_reason_t_ESP_RST_BROWNOUT,
        sys::esp_reset_reason_t_ESP_RST_PANIC,
        sys::esp_reset_reason_t_ESP_RST_SW,
    );
    if let Err(error) = run() {
        log::error!("Audio spike stopped after startup failure: {error:#}");
        log::error!("No automatic retry; awaiting explicit reset after diagnosis");
        loop {
            FreeRtos::delay_ms(1000);
        }
    }
}

fn run() -> Result<()> {
    // Keep the experiment linked in credential-free checks; still fail before hardware setup.
    let ssid = std::hint::black_box(option_env!("WIFI_SSID"))
        .ok_or_else(|| anyhow!("Build with private WIFI_SSID"))?;
    let password = std::hint::black_box(option_env!("WIFI_PASSWORD"))
        .ok_or_else(|| anyhow!("Build with private WIFI_PASSWORD"))?;
    let slots = match option_env!("AUDIO_SLOTS").unwrap_or("2") {
        "2" => 2,
        "4" => 4,
        _ => return Err(anyhow!("AUDIO_SLOTS must be 2 or 4")),
    };
    log::info!("AUDIO-ONLY SPIKE: motor power must be disconnected; no motor initialization");
    let peripherals = Peripherals::take()?;
    let mut pins = hardware::AudioPins::take(peripherals.pins);
    log::info!(
        "Canonical audio GPIOs BCK={}, LRCK={}, DIN={}",
        pins.audio_bck.pin(),
        pins.audio_lrck.pin(),
        pins.audio_din.pin()
    );
    let sysloop = startup_step("event loop", || Ok(EspSystemEventLoop::take()?))?;
    let nvs = startup_step("NVS", || Ok(EspDefaultNvsPartition::take()?))?;
    let mut wifi = startup_step("Wi-Fi driver creation", || {
        Ok(BlockingWifi::wrap(
            EspWifi::new(peripherals.modem, sysloop.clone(), Some(nvs))?,
            sysloop,
        )?)
    })?;
    let configuration = WifiConfiguration::Client(ClientConfiguration {
        ssid: ssid.try_into().map_err(|_| anyhow!("SSID too long"))?,
        password: password
            .try_into()
            .map_err(|_| anyhow!("Wi-Fi password too long"))?,
        ..Default::default()
    });
    startup_step("Wi-Fi configuration", || {
        Ok(wifi.set_configuration(&configuration)?)
    })?;
    startup_step("Wi-Fi start / PHY initialization", || Ok(wifi.start()?))?;
    startup_step("Wi-Fi connect", || Ok(wifi.connect()?))?;
    startup_step("network interface up", || Ok(wifi.wait_netif_up()?))?;
    log::info!("Network-only baseline memory={}", memory());
    check_headroom()?;
    let shared = Arc::new(Mutex::new(Experiment {
        core: Core::new(slots).context("Could not allocate fixed PCM pool")?,
        saved_ps: None,
        writer_stack_min: 0,
        tcp_stack_min: 0,
        upload_stack_min: 0,
        main_stack_min: stack_min(),
    }));
    log::info!("Pool allocated: slots={slots}, memory={}", memory());
    let control = control_server(shared.clone())?;
    let upload = upload_server(shared.clone())?;
    log::info!("Both HTTP servers allocated, memory={}", memory());
    let listener = TcpListener::bind(("0.0.0.0", TCP_PORT))?;
    log::info!("TCP listener allocated, memory={}", memory());
    let tcp_shared = shared.clone();
    let _tcp = std::thread::Builder::new()
        .name("audio-tcp".into())
        .stack_size(6144)
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => {
                        if let Err(error) = tcp_session(stream, &tcp_shared) {
                            log::warn!("TCP session ended: {error}");
                        }
                    }
                    Err(error) => {
                        log::error!("TCP accept failed: {error}");
                        FreeRtos::delay_ms(100);
                    }
                }
                tcp_shared.lock().unwrap().tcp_stack_min = stack_min();
            }
        })?;
    log::info!("TCP task allocated, memory={}", memory());
    let writer_shared = shared.clone();
    let mut i2s0 = peripherals.i2s0;
    let _writer = std::thread::Builder::new()
        .name("audio-writer".into())
        .stack_size(8192)
        .spawn(move || {
            let config = StdConfig::new(
                Config::default()
                    .dma_buffer_count(DMA_BUFFERS)
                    .frames_per_buffer(OUTPUT_FRAMES as u32)
                    .auto_clear(true),
                StdClkConfig::from_sample_rate_hz(SAMPLE_RATE),
                StdSlotConfig::philips_slot_default(DataBitWidth::Bits16, SlotMode::Stereo),
                StdGpioConfig::default(),
            );
            loop {
                {
                    let mut e = writer_shared.lock().unwrap();
                    e.writer_stack_min = stack_min();
                    e.core.ingress_expired(Instant::now());
                    if e.core.state != State::Playing && e.core.state != State::Cleaning {
                        drop(e);
                        FreeRtos::delay_ms(10);
                        continue;
                    }
                }
                let playback = (|| -> Result<()> {
                    let mut i2s = I2sDriver::new_std_tx(
                        &mut i2s0,
                        &config,
                        &mut pins.audio_bck,
                        &mut pins.audio_din,
                        AnyIOPin::none(),
                        &mut pins.audio_lrck,
                    )?;
                    log::info!("I2S allocated, memory={}", memory());
                    check_headroom()?;
                    i2s.tx_enable()?;
                    let mut output = [0; OUTPUT_FRAMES * 4];
                    let mut last_write = Instant::now();
                    loop {
                        let n = {
                            let mut e = writer_shared.lock().unwrap();
                            e.writer_stack_min = stack_min();
                            e.core.copy_output(&mut output)
                        };
                        if n == 0 {
                            break;
                        }
                        // Conservative scheduling guard, not a hardware DMA underrun counter.
                        if last_write.elapsed() > Duration::from_millis(32) {
                            writer_shared.lock().unwrap().core.fail(Error::Starved);
                            break;
                        }
                        write_i2s(&mut i2s, &output[..n * 4])?;
                        let gap = last_write.elapsed().as_micros();
                        last_write = Instant::now();
                        let mut e = writer_shared.lock().unwrap();
                        e.core.max_write_gap_us = e.core.max_write_gap_us.max(gap);
                        e.core.acknowledge_write(n);
                        if gap > 32_000 {
                            e.core.fail(Error::Starved);
                            break;
                        }
                    }
                    let draining = writer_shared.lock().unwrap().core.state == State::Draining;
                    if draining {
                        let start = Instant::now();
                        zero_tail(&mut i2s)?;
                        writer_shared.lock().unwrap().core.drain_ms = start.elapsed().as_millis();
                    }
                    i2s.tx_disable()?;
                    // Drop destroys all DMA storage; never re-enable a stale PCM ring.
                    drop(i2s);
                    Ok(())
                })();
                if let Err(error) = &playback {
                    log::error!("Audio writer failed: {error}");
                    writer_shared.lock().unwrap().core.fail(Error::I2s);
                }
                let needs_silence = writer_shared.lock().unwrap().core.state == State::Cleaning;
                let cleanup = if needs_silence {
                    (|| -> Result<()> {
                        let mut silence = I2sDriver::new_std_tx(
                            &mut i2s0,
                            &config,
                            &mut pins.audio_bck,
                            &mut pins.audio_din,
                            AnyIOPin::none(),
                            &mut pins.audio_lrck,
                        )?;
                        silence.tx_enable()?;
                        zero_tail(&mut silence)?;
                        silence.tx_disable()?;
                        Ok(())
                    })()
                } else {
                    Ok(())
                };
                if let Err(error) = &cleanup {
                    log::error!("Fresh-ring silence cleanup failed: {error}");
                }
                finish(&writer_shared, playback.is_ok() && cleanup.is_ok());
            }
        })?;
    log::info!(
        "Ready: IP={}, control={HTTP_PORT}, upload={UPLOAD_PORT}, TCP={TCP_PORT}, slots={slots}, memory={}",
        wifi.wifi().sta_netif().get_ip_info()?.ip, memory()
    );
    check_headroom()?;
    loop {
        // Keep network and HTTP services alive for both transports.
        let _ = (&wifi, &control, &upload);
        shared.lock().unwrap().main_stack_min = stack_min();
        FreeRtos::delay_ms(1000);
    }
}
