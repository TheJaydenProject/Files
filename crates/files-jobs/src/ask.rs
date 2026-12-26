//! Asking about a failed step (DESIGN Part II `ops.ask:<job>`): try it until it works,
//! ask what to do when it doesn't, and keep "for all remaining" answers for the job.

use std::collections::HashMap;
use std::thread;
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};

use crate::{Answer, JobCtx, Question};

/// How long Wait pauses between tries.
const WAIT_BETWEEN_TRIES: Duration = Duration::from_secs(1);

/// Which "for all remaining" answer a question takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Asked {
    Clash(ClashKind),
    Failed,
}

/// A clash's two sides: two files, two folders, or one of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ClashKind {
    Files,
    Folders,
    Mixed,
}

pub(crate) type ForAll = HashMap<Asked, Answer>;

/// Runs `op` until it works, asking what to do each time it fails, or taking a "for all
/// remaining" answer. Retry runs it again, and so, until admin mode arrives (Task 3.12),
/// does Retry as admin; Wait tries again by itself every second while the failure is one
/// that may pass; any other answer skips the item. `None` when skipped.
pub(crate) fn attempt<T>(
    for_all: &mut ForAll,
    ctx: &mut JobCtx,
    label: &str,
    mut op: impl FnMut(&mut JobCtx) -> Result<T, IpcError>,
) -> Result<Option<T>, IpcError> {
    let mut waiting = false;
    loop {
        let error = match op(ctx) {
            Ok(value) => return Ok(Some(value)),
            Err(e) if e.code == ErrorCode::Cancelled || ctx.is_cancelled() => return Err(e),
            Err(e) => e,
        };
        let may_pass = error.retryable;
        if waiting && may_pass {
            pause_a_moment(ctx)?;
            continue;
        }
        let answer = match for_all.get(&Asked::Failed) {
            Some(&answer) if answer != Answer::Wait || may_pass => answer,
            _ => {
                let given = ctx.ask(Question::Failed {
                    item: label.to_owned(),
                    error,
                })?;
                // Retry for all would try a lasting failure forever.
                if given.for_all && !matches!(given.answer, Answer::Retry | Answer::RetryAsAdmin) {
                    for_all.insert(Asked::Failed, given.answer);
                }
                given.answer
            }
        };
        match answer {
            Answer::Retry | Answer::RetryAsAdmin => {}
            Answer::Wait if may_pass => {
                waiting = true;
                pause_a_moment(ctx)?;
            }
            _ => return Ok(None),
        }
    }
}

/// Waits before Wait tries again, still answering pause and cancel.
fn pause_a_moment(ctx: &mut JobCtx) -> Result<(), IpcError> {
    let until = Instant::now() + WAIT_BETWEEN_TRIES;
    while Instant::now() < until {
        ctx.checkpoint()?;
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}
