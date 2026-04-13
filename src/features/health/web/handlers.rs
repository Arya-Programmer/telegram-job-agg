use axum::{Json, Router, extract::State, routing::get};
use log::{error, info};
use std::sync::Arc;
use tokio::net::TcpListener;

use crate::features::health::app::CheckHealthUseCase;
use crate::features::health::domain::HealthReport;

async fn health_check(State(use_case): State<Arc<CheckHealthUseCase>>) -> Json<HealthReport> {
    let report = use_case.execute().await;
    Json(report)
}

pub async fn start_health_server(port: u16, use_case: Arc<CheckHealthUseCase>) {
    let app = Router::new()
        .route("/health", get(health_check))
        .with_state(use_case);

    let addr = format!("0.0.0.0:{}", port);

    match TcpListener::bind(&addr).await {
        Ok(listener) => {
            info!("🏥 Health check server listening on {}", addr);
            if let Err(e) = axum::serve(listener, app).await {
                error!("Health server crashed: {}", e);
            }
        }
        Err(e) => error!("Failed to bind health check port {}: {}", port, e),
    }
}
