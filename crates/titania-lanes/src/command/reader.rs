use std::{
    io::Read,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use super::{LaneError, OutputStream, TERMINATION_GRACE};

type ReaderResult = Result<Vec<u8>, LaneError>;

pub(super) struct ReaderHandle {
    thread: thread::JoinHandle<()>,
    rx: Receiver<ReaderResult>,
    program: String,
    stream: OutputStream,
}

impl ReaderHandle {
    pub(super) fn recv_timeout(self, timeout: Duration) -> ReaderResult {
        recv_with_timeout(self.thread, &self.rx, self.program, self.stream, timeout)
    }
}

fn recv_with_timeout(
    thread: thread::JoinHandle<()>,
    rx: &Receiver<ReaderResult>,
    program: String,
    stream: OutputStream,
    timeout: Duration,
) -> ReaderResult {
    match rx.recv_timeout(timeout) {
        Ok(result) => {
            join_finished_reader(thread, program, stream)?;
            result
        }
        Err(RecvTimeoutError::Timeout) => {
            Err(LaneError::Timeout { program, timeout_ms: duration_millis(timeout) })
        }
        Err(RecvTimeoutError::Disconnected) => {
            join_finished_reader(thread, program.clone(), stream)?;
            Err(LaneError::ReaderThread { program, stream })
        }
    }
}

pub(super) fn take_pipe<T>(
    pipe: &mut Option<T>,
    program: String,
    stream: OutputStream,
) -> Result<T, LaneError> {
    pipe.take().ok_or(LaneError::PipeUnavailable { program, stream })
}

pub(super) fn spawn_reader<R>(
    pipe: R,
    limit: usize,
    program: String,
    stream: OutputStream,
) -> ReaderHandle
where
    R: Read + Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let reader_program = program.clone();
    let thread = thread::spawn(move || {
        let result = read_limited(pipe, limit, reader_program, stream);
        let _receiver_alive = tx.send(result).is_ok();
    });
    ReaderHandle { thread, rx, program, stream }
}

pub(super) fn drain_after_termination(
    reader: ReaderHandle,
    timeout_error: LaneError,
) -> Result<(), LaneError> {
    match reader.recv_timeout(TERMINATION_GRACE) {
        Ok(_) => Ok(()),
        Err(LaneError::Timeout { .. }) => Err(timeout_error),
        Err(e) => Err(e),
    }
}

pub(super) fn remaining_budget(started: Instant, budget: Duration) -> Duration {
    budget.checked_sub(started.elapsed()).map_or(Duration::ZERO, |remaining| remaining)
}

pub(super) fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).map_or(u64::MAX, |millis| millis)
}

fn read_limited<R: Read>(
    pipe: R,
    limit: usize,
    program: String,
    stream: OutputStream,
) -> Result<Vec<u8>, LaneError> {
    crate::pipe_capture::read_bounded_bytes(pipe, limit).map_err(|error| match error {
        crate::pipe_capture::PipeDrainError::Io(source) => LaneError::Io { program, source },
        crate::pipe_capture::PipeDrainError::LimitExceeded { limit } => {
            LaneError::OutputLimitExceeded { program, stream, limit }
        }
        crate::pipe_capture::PipeDrainError::InvalidUtf8 => {
            LaneError::OutputLimitExceeded { program, stream, limit }
        }
    })
}

fn join_finished_reader(
    thread: thread::JoinHandle<()>,
    program: String,
    stream: OutputStream,
) -> Result<(), LaneError> {
    match thread.join() {
        Ok(()) => Ok(()),
        Err(_panic) => Err(LaneError::ReaderThread { program, stream }),
    }
}
