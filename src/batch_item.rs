//! Batches in one transaction, where a refused item must not undo the others.

use laravel::db::{self, DatabaseError, ErrorKind};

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

/// Say why an item failed. A database error quotes the SQL, so that goes to the log instead.
pub fn failure_message(error: laravel::Error) -> String {
    refusal_message(error).unwrap_or_else(|failure| {
        laravel::report(failure);
        "The database refused it. Whoever runs Books can find the reason in the server log.".to_string()
    })
}

/// Say why a request was refused. A failure of the database comes back as the error that it is: returned from a
/// handler, it goes to the log and its text stays out of the response.
pub fn refusal_message(error: laravel::Error) -> laravel::Result<String> {
    let Some(database_error) = error.downcast_ref::<DatabaseError>() else {
        return Ok(error.to_string());
    };
    match database_error.as_server_error() {
        // Our triggers name no constraint and write their own explanation.
        Some(refusal) if refusal.kind == ErrorKind::CheckViolation && refusal.constraint.is_none() => {
            Ok(refusal.message.clone())
        }
        Some(refusal) if refusal.kind == ErrorKind::Deadlock => {
            Ok("Someone else was changing it at the same moment. Try again.".to_string())
        }
        Some(refusal) if refusal.code.as_deref() == Some("22003") => Ok("An amount is too large.".to_string()),
        _ => Err(error),
    }
}
