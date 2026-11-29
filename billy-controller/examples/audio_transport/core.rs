use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u32 = 16_000;
pub const BLOCK_BYTES: usize = 8192;
pub const BLOCK_FRAMES: u32 = (BLOCK_BYTES / 2) as u32;
pub const OUTPUT_FRAMES: usize = 256;
pub const INGRESS_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Prefill,
    Playing,
    Draining,
    Cleaning,
    Complete,
    Stopped,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Stale,
    Order,
    Full,
    Busy,
    Truncated,
    Starved,
    Timeout,
    I2s,
    PowerSave,
}

impl Error {
    pub fn http_status(self) -> u16 {
        match self {
            Self::Full => 429,
            Self::Stale | Self::Order | Self::Busy => 409,
            Self::I2s | Self::PowerSave => 500,
            _ => 400,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Http,
    Tcp,
}

#[derive(Debug)]
struct Slot {
    bytes: Option<Vec<u8>>,
    used: usize,
    position: usize,
}

pub struct Reservation {
    slot: usize,
    id: u32,
    first: u32,
    pub bytes: Vec<u8>,
    pub len: usize,
}

pub struct Core {
    slots: Vec<Slot>,
    head: usize,
    tail: usize,
    queued: usize,
    reserved: bool,
    pub id: u32,
    pub state: State,
    pub transport: Transport,
    pub total: u32,
    pub received: u32,
    pub submitted: u32,
    pub queued_frames: u32,
    pub min_reserve_frames: u32,
    pub max_occupancy: usize,
    pub full_rejections: u32,
    pub underruns: u32,
    pub i2s_errors: u32,
    pub error: Option<Error>,
    pub drain_ms: u128,
    pub max_write_gap_us: u128,
    last_ingress: Instant,
    terminal: State,
}

impl Core {
    pub fn new(count: usize) -> Result<Self, std::collections::TryReserveError> {
        assert!(count == 2 || count == 4);
        let mut slots = Vec::new();
        slots.try_reserve_exact(count)?;
        for _ in 0..count {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(BLOCK_BYTES)?;
            bytes.resize(BLOCK_BYTES, 0);
            slots.push(Slot {
                bytes: Some(bytes),
                used: 0,
                position: 0,
            });
        }
        Ok(Self {
            slots,
            head: 0,
            tail: 0,
            queued: 0,
            reserved: false,
            id: 0,
            state: State::Idle,
            transport: Transport::Http,
            total: 0,
            received: 0,
            submitted: 0,
            queued_frames: 0,
            min_reserve_frames: 0,
            max_occupancy: 0,
            full_rejections: 0,
            underruns: 0,
            i2s_errors: 0,
            error: None,
            drain_ms: 0,
            max_write_gap_us: 0,
            last_ingress: Instant::now(),
            terminal: State::Stopped,
        })
    }

    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    pub fn occupancy(&self) -> usize {
        self.queued + usize::from(self.reserved)
    }

    pub fn active(&self) -> bool {
        matches!(
            self.state,
            State::Prefill | State::Playing | State::Draining | State::Cleaning
        )
    }

    pub fn begin(&mut self, total: u32, transport: Transport) -> Result<u32, Error> {
        if total == 0 {
            return Err(Error::Invalid);
        }
        if self.active() || self.reserved {
            return Err(Error::Busy);
        }
        self.id = self.id.checked_add(1).ok_or(Error::Invalid)?;
        self.head = 0;
        self.tail = 0;
        self.queued = 0;
        self.total = total;
        self.received = 0;
        self.submitted = 0;
        self.queued_frames = 0;
        self.min_reserve_frames = total.min(self.slots.len() as u32 * BLOCK_FRAMES);
        self.max_occupancy = 0;
        self.full_rejections = 0;
        self.underruns = 0;
        self.i2s_errors = 0;
        self.error = None;
        self.drain_ms = 0;
        self.max_write_gap_us = 0;
        self.transport = transport;
        self.last_ingress = Instant::now();
        self.state = State::Prefill;
        Ok(self.id)
    }

    pub fn reserve(
        &mut self,
        id: u32,
        first: u32,
        len: usize,
        transport: Transport,
    ) -> Result<Reservation, Error> {
        if id != self.id || transport != self.transport {
            return Err(Error::Stale);
        }
        if !matches!(self.state, State::Prefill | State::Playing) {
            return Err(Error::Busy);
        }
        if first != self.received {
            return Err(Error::Order);
        }
        if len == 0 || len > BLOCK_BYTES || len % 2 != 0 {
            return Err(Error::Invalid);
        }
        let end = first.checked_add((len / 2) as u32).ok_or(Error::Invalid)?;
        if end > self.total || (len != BLOCK_BYTES && end != self.total) {
            return Err(Error::Invalid);
        }
        if self.reserved || self.queued == self.slots.len() {
            self.full_rejections += 1;
            return Err(Error::Full);
        }
        let bytes = self.slots[self.tail].bytes.take().ok_or(Error::Busy)?;
        self.reserved = true;
        Ok(Reservation {
            slot: self.tail,
            id,
            first,
            bytes,
            len,
        })
    }

    pub fn release(&mut self, reservation: Reservation) {
        self.slots[reservation.slot].bytes = Some(reservation.bytes);
        self.reserved = false;
    }

    pub fn commit(&mut self, reservation: Reservation) -> Result<(), Error> {
        let valid = reservation.id == self.id
            && reservation.first == self.received
            && matches!(self.state, State::Prefill | State::Playing);
        let slot = reservation.slot;
        let len = reservation.len;
        self.release(reservation);
        if !valid {
            return Err(Error::Stale);
        }
        self.slots[slot].used = len;
        self.slots[slot].position = 0;
        self.tail = (self.tail + 1) % self.slots.len();
        self.queued += 1;
        self.received += (len / 2) as u32;
        self.queued_frames += (len / 2) as u32;
        self.max_occupancy = self.max_occupancy.max(self.occupancy());
        self.last_ingress = Instant::now();
        let prefill = self.total.min(self.slots.len() as u32 * BLOCK_FRAMES);
        if self.state == State::Prefill && self.queued_frames >= prefill {
            self.state = State::Playing;
        }
        Ok(())
    }

    pub fn copy_output(&mut self, output: &mut [u8; OUTPUT_FRAMES * 4]) -> usize {
        if self.state != State::Playing {
            return 0;
        }
        if self.queued == 0 {
            if self.received == self.total {
                self.state = State::Draining;
            } else {
                self.fail(Error::Starved);
            }
            return 0;
        }
        let slot = &mut self.slots[self.head];
        let frames = ((slot.used - slot.position) / 2).min(OUTPUT_FRAMES);
        let bytes = slot.bytes.as_ref().expect("queued slot owns its storage");
        for (source, stereo) in bytes[slot.position..slot.position + frames * 2]
            .chunks_exact(2)
            .zip(output.chunks_exact_mut(4))
        {
            stereo[..2].copy_from_slice(source);
            stereo[2..].copy_from_slice(source);
        }
        slot.position += frames * 2;
        self.queued_frames -= frames as u32;
        // This is application reserve after copying, not a played-frame clock.
        if self.received < self.total {
            self.min_reserve_frames = self.min_reserve_frames.min(self.queued_frames);
        }
        if slot.position == slot.used {
            slot.used = 0;
            slot.position = 0;
            self.head = (self.head + 1) % self.slots.len();
            self.queued -= 1;
        }
        frames
    }

    pub fn acknowledge_write(&mut self, frames: usize) {
        self.submitted += frames as u32;
    }

    pub fn fail(&mut self, error: Error) {
        if !self.active() || self.state == State::Cleaning {
            return;
        }
        if error == Error::Starved {
            self.underruns += 1;
        }
        if error == Error::I2s {
            self.i2s_errors += 1;
        }
        self.error = Some(error);
        self.terminal = State::Error;
        self.state = State::Cleaning;
    }

    pub fn fail_id(&mut self, id: u32, error: Error) {
        if id == self.id {
            self.fail(error);
        }
    }

    pub fn stop(&mut self, id: u32) -> Result<(), Error> {
        if id != self.id {
            return Err(Error::Stale);
        }
        if self.active() && self.state != State::Cleaning {
            self.terminal = State::Stopped;
            self.state = State::Cleaning;
        }
        Ok(())
    }

    pub fn ingress_expired(&mut self, now: Instant) {
        if matches!(self.state, State::Prefill | State::Playing)
            && self.received < self.total
            && now.duration_since(self.last_ingress) >= INGRESS_TIMEOUT
        {
            self.fail(Error::Timeout);
        }
    }

    pub fn cleaned(&mut self, output_ok: bool) {
        for slot in &mut self.slots {
            slot.used = 0;
            slot.position = 0;
        }
        self.queued = 0;
        self.queued_frames = 0;
        if !output_ok {
            if self.error != Some(Error::I2s) {
                self.i2s_errors += 1;
            }
            self.error = Some(Error::I2s);
            self.state = State::Error;
        } else if self.state == State::Draining && self.submitted == self.total {
            self.state = State::Complete;
        } else {
            self.state = self.terminal;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upload(core: &mut Core, len: usize) {
        let mut r = core
            .reserve(core.id, core.received, len, core.transport)
            .unwrap();
        for sample in r.bytes[..len].chunks_exact_mut(2) {
            sample.copy_from_slice(&(-1234i16).to_le_bytes());
        }
        core.commit(r).unwrap();
    }

    #[test]
    fn long_clip_reuses_two_and_four_slots_and_drains_only_after_eof() {
        for count in [2, 4] {
            let mut core = Core::new(count).unwrap();
            core.begin(BLOCK_FRAMES * 9 + 3, Transport::Http).unwrap();
            let mut output = [0; OUTPUT_FRAMES * 4];
            for _ in 0..count {
                upload(&mut core, BLOCK_BYTES);
            }
            assert_eq!(core.state, State::Playing);
            while core.state == State::Playing {
                let n = core.copy_output(&mut output);
                for frame in output[..n * 4].chunks_exact(4) {
                    assert_eq!(frame, [46, 251, 46, 251]);
                }
                core.acknowledge_write(n);
                if core.occupancy() < count && core.received < core.total {
                    let len = ((core.total - core.received) * 2).min(BLOCK_BYTES as u32);
                    upload(&mut core, len as usize);
                }
            }
            assert_eq!(core.state, State::Draining);
            assert_eq!(core.submitted, core.total);
            assert_eq!(core.begin(1, Transport::Tcp), Err(Error::Busy));
            core.cleaned(true);
            assert_eq!(core.state, State::Complete);
            assert_eq!(core.max_occupancy, count);
            assert!(core.begin(1, Transport::Tcp).is_ok());
        }
    }

    #[test]
    fn short_file_starts_without_full_prefill_and_preserves_signed_samples() {
        let mut core = Core::new(4).unwrap();
        core.begin(1, Transport::Http).unwrap();
        upload(&mut core, 2);
        let mut out = [0; OUTPUT_FRAMES * 4];
        assert_eq!(core.copy_output(&mut out), 1);
        assert_eq!(&out[..4], &[46, 251, 46, 251]);
    }

    #[test]
    fn rejects_stale_gaps_duplicates_lengths_overflow_and_wrong_adapter() {
        let mut c = Core::new(2).unwrap();
        c.begin(BLOCK_FRAMES * 3, Transport::Http).unwrap();
        for (id, first, len, transport, error) in [
            (c.id + 1, 0, 2, Transport::Http, Error::Stale),
            (c.id, 1, BLOCK_BYTES, Transport::Http, Error::Order),
            (c.id, 0, 3, Transport::Http, Error::Invalid),
            (c.id, 0, 0, Transport::Http, Error::Invalid),
            (c.id, 0, BLOCK_BYTES + 2, Transport::Http, Error::Invalid),
            (c.id, 0, 2, Transport::Http, Error::Invalid),
            (c.id, 0, BLOCK_BYTES, Transport::Tcp, Error::Stale),
        ] {
            assert_eq!(c.reserve(id, first, len, transport).err(), Some(error));
        }
        upload(&mut c, BLOCK_BYTES);
        assert_eq!(
            c.reserve(c.id, 0, BLOCK_BYTES, Transport::Http).err(),
            Some(Error::Order)
        );
        c.received = u32::MAX - 1;
        c.total = u32::MAX;
        assert_eq!(
            c.reserve(c.id, c.received, BLOCK_BYTES, Transport::Http)
                .err(),
            Some(Error::Invalid)
        );
    }

    #[test]
    fn queue_full_is_definitely_unaccepted() {
        let mut c = Core::new(2).unwrap();
        c.begin(BLOCK_FRAMES * 3, Transport::Http).unwrap();
        upload(&mut c, BLOCK_BYTES);
        upload(&mut c, BLOCK_BYTES);
        assert_eq!(
            c.reserve(c.id, c.received, BLOCK_BYTES, Transport::Http)
                .err(),
            Some(Error::Full)
        );
        assert_eq!(c.received, BLOCK_FRAMES * 2);
        assert_eq!(c.full_rejections, 1);
    }

    #[test]
    fn incomplete_reservations_never_publish_and_stop_cannot_reuse_them() {
        let mut c = Core::new(2).unwrap();
        c.begin(1, Transport::Tcp).unwrap();
        let r = c.reserve(c.id, 0, 2, Transport::Tcp).unwrap();
        c.stop(c.id).unwrap();
        c.cleaned(true);
        assert_eq!(c.begin(1, Transport::Http), Err(Error::Busy));
        assert_eq!(c.commit(r), Err(Error::Stale));
        assert_eq!(c.occupancy(), 0);
        assert_eq!(c.received, 0);
        assert!(c.begin(1, Transport::Http).is_ok());
    }

    #[test]
    fn starvation_timeout_and_io_failure_require_explicit_new_begin() {
        let mut c = Core::new(2).unwrap();
        c.begin(BLOCK_FRAMES * 3, Transport::Http).unwrap();
        upload(&mut c, BLOCK_BYTES);
        upload(&mut c, BLOCK_BYTES);
        let mut out = [0; OUTPUT_FRAMES * 4];
        for _ in 0..32 {
            let n = c.copy_output(&mut out);
            c.acknowledge_write(n);
        }
        assert_eq!(c.copy_output(&mut out), 0);
        assert_eq!(c.error, Some(Error::Starved));
        assert_eq!(c.underruns, 1);
        c.cleaned(true);
        assert_eq!(c.state, State::Error);
        assert_eq!(c.copy_output(&mut out), 0);
        c.begin(1, Transport::Tcp).unwrap();
        c.ingress_expired(Instant::now() + INGRESS_TIMEOUT);
        assert_eq!(c.error, Some(Error::Timeout));
        c.cleaned(false);
        assert_eq!(c.error, Some(Error::I2s));
        assert_ne!(c.state, State::Complete);
        c.begin(1, Transport::Tcp).unwrap();
        c.fail(Error::I2s);
        c.cleaned(false);
        assert_eq!(c.i2s_errors, 1);
    }

    #[test]
    fn stale_disconnect_does_not_cancel_new_playback() {
        let mut c = Core::new(2).unwrap();
        let old = c.begin(1, Transport::Tcp).unwrap();
        c.stop(old).unwrap();
        c.cleaned(true);
        c.begin(1, Transport::Http).unwrap();
        c.fail_id(old, Error::Truncated);
        assert_eq!(c.state, State::Prefill);
    }
}
