// An exhaustive match on `BackroomError` needs a `_` arm outside the crate: a later release may
// add an error.
use backroom::BackroomError;

fn status(error: &BackroomError) -> u16 {
    match error {
        BackroomError::Unauthenticated => 0,
        BackroomError::Forbidden(..) => 0,
        BackroomError::ForbiddenFields { .. } => 0,
        BackroomError::BadRequest(..) => 0,
        BackroomError::NotFound => 0,
        BackroomError::Validation { .. } => 0,
        BackroomError::ValidationPaths(..) => 0,
        BackroomError::Conflict(..) => 0,
        BackroomError::UniqueConflict { .. } => 0,
        BackroomError::RecordChanged => 0,
        BackroomError::Busy => 0,
        BackroomError::Unavailable(..) => 0,
        BackroomError::Gone(..) => 0,
        BackroomError::Unsupported(..) => 0,
        BackroomError::AfterCommit(..) => 0,
        BackroomError::TooManyRuns => 0,
        BackroomError::RateLimited => 0,
        BackroomError::QuotaExceeded => 0,
        BackroomError::TooSlow(..) => 0,
        BackroomError::AlreadyRan { .. } => 0,
        BackroomError::OutcomeUnknown => 0,
        BackroomError::Cancelled => 0,
        BackroomError::RunLost => 0,
        BackroomError::RelationRace => 0,
        BackroomError::IdentityChanged => 0,
        BackroomError::Config(..) => 0,
        BackroomError::Internal(..) => 0,
    }
}

fn main() {
    let _ = status(&BackroomError::NotFound);
}
