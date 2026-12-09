// SPDX-License-Identifier: MIT
use crate::auth::{BulkActionLimiter, LoginLimiter, PickupLimiter};
use crate::config::Config;
use sqlx::SqlitePool;
use std::sync::Mutex;
use std::time::Instant;

pub struct AppState {
    pub db: SqlitePool,
    pub cfg: Config,
    /// Hash używany do wyrównania czasu odpowiedzi, gdy login nie istnieje.
    pub dummy_hash: String,
    pub login_limiter: LoginLimiter,
    pub pickup_limiter: PickupLimiter,
    /// Limit błędnych re-autoryzacji hasełem przy akcjach masowych.
    pub bulk_limiter: BulkActionLimiter,
    /// Klucze ML-DSA-65 (postkwantowe) do podpisywania i weryfikacji tokenów API.
    pub pq_keys: crate::auth::PqTokenKeys,
    /// Czas ostatniego ostrzeżenia o braku `CF-Connecting-IP` w trybie tunnel.
    pub client_ip_warning: Mutex<Option<Instant>>,
}
