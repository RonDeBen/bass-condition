use crate::memory_utils::MemoryInfo;
use crate::request_body::{read_bounded, Body};
use crate::BillyBass;

use anyhow::Result;
use embedded_svc::http::Method;
use esp_idf_svc::http::server::{Configuration, EspHttpServer};
use esp_idf_svc::io::Write;
use shared_models::{compact::CompactMovementChunk, BillyBassCommand, MouthMovement};
use std::sync::{Arc, Mutex};

pub struct ApiServer<'e> {
    _server: EspHttpServer<'e>,
}

impl ApiServer<'_> {
    pub fn new(fish: Arc<Mutex<BillyBass>>, port: u16) -> Result<Self> {
        let mut server = EspHttpServer::new(&Configuration {
            http_port: port,
            ..Default::default()
        })?;

        // Regular HTTP handler for root
        server.fn_handler(
            "/",
            Method::Get,
            |request| -> Result<(), esp_idf_svc::hal::io::EspIOError> {
                let html = r#"<!DOCTYPE html>
    <html>
        <head><title>Billy Bass Controller</title></head>
        <body>
            <h1>Billy Bass API Server</h1>
            <h2>Endpoints:</h2>
            <ul>
                <li>POST /command - Send movement commands (JSON)</li>
                <li>GET /memory - Check memory status</li>
                <li>POST /test-payload - Test payload size limits</li>
            </ul>
        </body>
    </html>"#;

                let mut response = request.into_ok_response()?;
                response.write_all(html.as_bytes())?;
                Ok(())
            },
        )?;

        // Memory status endpoint
        server.fn_handler(
            "/memory",
            Method::Get,
            |request| -> Result<(), esp_idf_svc::hal::io::EspIOError> {
                let mem = MemoryInfo::current();
                let json = format!(
                    r#"{{"free_bytes":{},"largest_block":{},"used_percentage":{:.1}}}"#,
                    mem.free_bytes, mem.largest_block, mem.used_percentage
                );

                let mut response = request.into_ok_response()?;
                response.write_all(json.as_bytes())?;
                Ok(())
            },
        )?;

        // Payload size test endpoint
        server.fn_handler(
            "/test-payload",
            Method::Post,
            move |mut request| -> Result<(), esp_idf_svc::hal::io::EspIOError> {
                let mem_before = MemoryInfo::current();

                // Try to read the entire payload
                let mut total_read = 0;
                let mut buf = [0u8; 2048]; // 2KB chunks

                loop {
                    match request.read(&mut buf) {
                        Ok(0) => break, // EOF
                        Ok(n) => total_read += n,
                        Err(e) => {
                            log::error!("Error reading payload: {:?}", e);
                            let mut response = request.into_status_response(500)?;
                            response.write_all(b"Error reading payload")?;
                            return Ok(());
                        }
                    }
                }

                let mem_after = MemoryInfo::current();

                log::info!("Payload test: received {} bytes", total_read);
                log::info!("Memory before: {} bytes free", mem_before.free_bytes);
                log::info!("Memory after: {} bytes free", mem_after.free_bytes);

                let response_json = format!(
                    r#"{{"bytes_received":{},"mem_before":{},"mem_after":{},"mem_used":{}}}"#,
                    total_read,
                    mem_before.free_bytes,
                    mem_after.free_bytes,
                    mem_before.used_since(&mem_after)
                );

                let mut response = request.into_ok_response()?;
                response.write_all(response_json.as_bytes())?;
                Ok(())
            },
        )?;

        // Command endpoint
        let fish_clone = fish.clone();
        server.fn_handler(
            "/command",
            Method::Post,
            move |mut request| -> Result<(), esp_idf_svc::hal::io::EspIOError> {
                let fish = fish_clone.clone();

                // Read request body
                let mut buf = [0u8; 1024]; // Adjust size as needed
                let read_size = match read_bounded(|buf| request.read(buf), &mut buf)? {
                    Body::Complete(size) => size,
                    Body::TooLarge => {
                        log::warn!("Command body exceeds {} bytes", buf.len());
                        let mut response = request.into_status_response(413)?;
                        response.write_all(b"Command body too large")?;
                        return Ok(());
                    }
                };
                let data = &buf[0..read_size];

                log::info!("Received command data: {} bytes", data.len());

                // Parse command
                match serde_json::from_slice::<BillyBassCommand>(data) {
                    Ok(command) => {
                        log::info!(
                            "Processing command with {} mouth movements",
                            command.mouth_movements.len()
                        );

                        // Execute the command - this will block until complete
                        process_command(fish.clone(), &command);

                        let mut response = request.into_ok_response()?;
                        response.write_all(b"Command processed successfully")?;
                        Ok(())
                    }
                    Err(e) => {
                        log::warn!("Failed to parse command: {}", e);
                        let mut response = request.into_status_response(400)?;
                        response.write_all(format!("Error: {}", e).as_bytes())?;
                        Ok(())
                    }
                }
            },
        )?;

        // Compact binary command endpoint
        let fish_clone2 = fish.clone();
        server.fn_handler(
            "/command-compact",
            Method::Post,
            move |mut request| -> Result<(), esp_idf_svc::hal::io::EspIOError> {
                let fish = fish_clone2.clone();
                let mem_before = MemoryInfo::current();

                let mut buf = [0u8; CompactMovementChunk::BYTE_LEN];
                let read_size = match read_bounded(|buf| request.read(buf), &mut buf)? {
                    Body::Complete(size) => size,
                    Body::TooLarge => {
                        log::warn!("Compact chunk exceeds {} bytes", buf.len());
                        let mut response = request.into_status_response(400)?;
                        response.write_all(b"Invalid compact chunk length")?;
                        return Ok(());
                    }
                };

                log::info!("Received compact command: {} bytes", read_size);

                if read_size < CompactMovementChunk::BYTE_LEN {
                    log::warn!("Incomplete compact chunk: {} bytes", read_size);
                    let mut response = request.into_status_response(400)?;
                    response.write_all(b"Incomplete chunk")?;
                    return Ok(());
                }

                // Parse compact format
                match CompactMovementChunk::from_bytes(&buf) {
                    Some(chunk) => {
                        log::info!(
                            "Processing compact chunk {}/{} with {} movements",
                            chunk.chunk_id,
                            chunk.total_chunks,
                            chunk.valid_count
                        );

                        // Convert to standard movements and execute
                        let movements: Vec<MouthMovement> = chunk.movements
                            [0..chunk.valid_count as usize]
                            .iter()
                            .map(|&cm| MouthMovement::from(cm))
                            .collect();

                        process_movements(fish.clone(), &movements);

                        let mem_after = MemoryInfo::current();
                        log::info!(
                            "Memory used: {} bytes (before: {}, after: {})",
                            mem_before.used_since(&mem_after),
                            mem_before.free_bytes,
                            mem_after.free_bytes
                        );

                        let mut response = request.into_ok_response()?;
                        response.write_all(b"Compact command processed")?;
                        Ok(())
                    }
                    None => {
                        log::warn!("Failed to parse compact chunk");
                        let mut response = request.into_status_response(400)?;
                        response.write_all(b"Invalid compact format")?;
                        Ok(())
                    }
                }
            },
        )?;

        log::info!("API server started on port {}", port);

        Ok(ApiServer { _server: server })
    }
}

fn process_command(fish: Arc<Mutex<BillyBass>>, command: &BillyBassCommand) {
    log::info!(
        "Executing command with {} mouth movements",
        command.mouth_movements.len()
    );
    process_movements(fish, &command.mouth_movements);
}

fn process_movements(fish: Arc<Mutex<BillyBass>>, movements: &[MouthMovement]) {
    // Acquire mutex once for the entire command processing
    if let Ok(mut fish) = fish.lock() {
        // Process each movement in sequence
        for movement in movements {
            log::info!(
                "Movement at {}ms: {} at speed {} for {}ms",
                movement.start_time_ms,
                if movement.is_opening {
                    "Opening"
                } else {
                    "Closing"
                },
                movement.speed,
                movement.duration_ms
            );

            if movement.is_opening {
                fish.mouth_open(movement.speed);
            } else {
                fish.mouth_close(movement.speed);
            }

            esp_idf_svc::hal::delay::FreeRtos::delay_ms(movement.duration_ms);
            fish.mouth_stop();
        }

        log::info!("Command execution completed");
    } else {
        log::error!("Failed to acquire lock on fish - another operation in progress");
    }
}
