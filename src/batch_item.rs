//! Batches in one transaction, where a refused item must not undo the others.

use laravel::db::{self, AfterCommitError, DatabaseError, ErrorKind};

/// Run one item of a batch in a savepoint. When the item fails, only its own writes are undone.
/// An outer error means that the whole batch has to stop.
pub fn run<T, E>(item: impl Future<Output = Result<T, E>>) -> impl Future<Output = laravel::Result<Result<T, E>>> {
    // The callers are deep in a request already. On the heap, the item leaves them the stack that they need.
    let item = Box::pin(item);
    async move {
        let mut savepoint = db::begin().await?;
        let outcome = savepoint.scope(async |_| Ok(item.await)).await?;
        match outcome {
            Ok(_) => savepoint.commit().await?,
            Err(_) => savepoint.rollback().await?,
        }
        Ok(outcome)
    }
}

pub const SAVED_AT_THE_SAME_TIME: &str = "Someone else was saving at the same time. Try again.";

/// Whether the database gave up this work because someone else was changing the same rows. It keeps nothing of the
/// work, so the same request can be sent again.
pub fn met_another_save(error: &DatabaseError) -> bool {
    error
        .as_server_error()
        .is_some_and(|refusal| matches!(refusal.kind, ErrorKind::Deadlock | ErrorKind::SerializationFailure))
}

/// Say why an item failed. A database error quotes the SQL, so that goes to the log instead.
pub fn failure_message(error: laravel::Error) -> String {
    refusal_message(error).unwrap_or_else(|failure| {
        let retry = failure.downcast_ref().is_some_and(met_another_save);
        laravel::report(failure);
        if retry {
            return SAVED_AT_THE_SAME_TIME.to_string();
        }
        "The database refused it. Whoever runs Books can find the reason in the server log.".to_string()
    })
}

/// Say why a request was refused. A failure of the database, or of the work after a commit, comes back as the error
/// that it is: returned from a handler, it goes to the log and its text stays out of the response.
pub fn refusal_message(error: laravel::Error) -> laravel::Result<String> {
    if error.is::<AfterCommitError>() {
        return Err(error);
    }
    let Some(database_error) = error.downcast_ref::<DatabaseError>() else {
        return Ok(error.to_string());
    };
    match database_error.as_server_error() {
        // Our triggers name no constraint and write their own explanation.
        Some(refusal) if refusal.kind == ErrorKind::CheckViolation && refusal.constraint.is_none() => {
            Ok(refusal.message.clone())
        }
        Some(refusal) if refusal.code.as_deref() == Some("22003") => Ok("An amount is too large.".to_string()),
        _ => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[laravel::test(app = crate::testing::create)]
    async fn a_failure_after_the_commit_is_not_a_refusal() {
        let error = db::transaction(async |_| db::after_commit(async || Err(laravel::Error::msg("no listener"))).await)
            .await
            .expect_err("the listener failed");
        let failure = refusal_message(error).expect_err("the change is saved");
        assert!(failure.is::<AfterCommitError>());
    }
}
