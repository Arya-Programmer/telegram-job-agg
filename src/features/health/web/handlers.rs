use axum::{Json, Router, extract::State, routing::get};
use std::sync::Arc;

use crate::features::health::app::CheckHealthUseCase;
use crate::features::health::domain::HealthReport;

async fn health_check(State(use_case): State<Arc<CheckHealthUseCase>>) -> Json<HealthReport> {
    Json(use_case.execute().await)
}

pub fn router(use_case: Arc<CheckHealthUseCase>) -> Router {
    Router::new()
        .route("/health", get(health_check))
        .with_state(use_case)
}
