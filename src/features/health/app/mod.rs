use crate::features::health::domain::HealthReport;

#[derive(Clone)]
pub struct CheckHealthUseCase {
    app_version: String,
}

impl CheckHealthUseCase {
    pub fn new(app_version: String) -> Self {
        Self { app_version }
    }

    pub async fn execute(&self) -> HealthReport {
        HealthReport::new("OK", &self.app_version)
    }
}
