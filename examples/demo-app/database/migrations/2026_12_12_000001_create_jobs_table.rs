// The database queue's tables, for the database-worker profile (`QUEUE_CONNECTION=database`; see
// the deployment guide). The demo itself runs queued actions on `sync` and never writes them.
laravel::queue::tables!();
