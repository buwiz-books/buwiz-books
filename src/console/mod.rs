mod benchmark;
mod push_keys;
mod two_factor;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule
        .call(crate::statement_reading::StatementReading::purge_expired)
        .hourly();
    schedule.call(crate::ai::usage::close_abandoned).hourly();
    schedule.call(crate::models::EmailOtpCode::purge_expired).daily();
    schedule.call(crate::ingestion::uploads::purge_refused_uploads).daily();
    schedule
        .call(crate::ingestion::uploads::purge_unconfirmed_statements)
        .daily();
    schedule
        .call(crate::assistant::threads::sweep_expired_threads_task)
        .hourly();
    schedule
        .call(crate::jobs::sweep_stale_apply_proposals_task)
        .every_minute();
    schedule
        .call(crate::jobs::recover_completed_extraction_bridges_task)
        .every_minute();
    schedule
        .call(crate::jobs::recover_stale_assistant_runs_task)
        .every_minute();
    schedule.call(crate::jobs::queue_waiting_deliveries_task).every_minute();
    schedule.call(crate::knock::ask_for_the_day).every_minute();
    schedule.call(crate::knock::send::send_messages).every_minute();
    // The scheduler counts in UTC, so this is 3 am in Manila.
    schedule
        .call(crate::actions::receipts::check_receipts)
        .daily_at("19:00");
}
