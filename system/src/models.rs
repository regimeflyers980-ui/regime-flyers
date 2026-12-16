use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[allow(dead_code)]
#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub password_hash: String,
    pub role: String,
    pub full_name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Deserialize)]
pub struct LoginForm {
    pub email: String,
    pub password: String,
}

#[derive(FromRow, Serialize)]
pub struct House {
    pub id: i32,
    pub house_number: String,
    pub address: Option<String>,
}

#[derive(Deserialize)]
pub struct HouseForm {
    pub house_number: String,
    pub address: String,
}

#[derive(Deserialize)]
pub struct FloorForm {
    pub house_id: i32,
    pub floor_no: i32,
    pub capacity: i32,
}

#[derive(FromRow, Serialize)]
pub struct Tenant {
    pub id: Uuid,
    pub floor_id: i32,
    pub full_name: String,
    pub phone: Option<String>,
}

#[derive(Deserialize)]
pub struct TenantForm {
    pub floor_id: i32,
    pub full_name: String,
    pub phone: String,
}

#[derive(FromRow, Serialize)]
pub struct FloorOption {
    pub id: i32,
    pub house_number: String,
    pub floor_no: i32,
}

#[derive(Deserialize)]
pub struct MeterForm {
    pub tenant_id: Uuid,
    pub meter_number: String,
}

#[derive(FromRow, Serialize)]
pub struct MeterOption {
    pub id: i32,
    pub meter_number: String,
    pub tenant_name: Option<String>,
    pub last_units: Option<f64>,
}

#[derive(Deserialize)]
pub struct ReadingForm {
    pub meter_id: i32,
    pub previous_units: f64,
    pub current_units: f64,
}

#[derive(FromRow, Serialize)]
pub struct FullPropertyView {
    pub tenant_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub house_number: String,
    pub address: Option<String>,
    pub floor_no: Option<i32>,
    pub capacity: Option<i32>,
    pub tenant_name: Option<String>,
    pub phone: Option<String>,
    pub meter_number: Option<String>,
    pub previous_units: Option<f64>,
    pub current_units: Option<f64>,
    pub units_used: Option<f64>,
    pub total_cost: Option<f64>,
    pub total_cost_kes: Option<f64>,
    pub reading_id: Option<i32>,
    pub is_billed: Option<bool>,
}

impl FullPropertyView {
    pub fn fmt_usd(&self) -> String {
        format!("{:.2}", self.total_cost.unwrap_or(0.0))
    }
    pub fn fmt_kes(&self) -> String {
        format!("{:.2}", self.total_cost_kes.unwrap_or(0.0))
    }
}

#[derive(FromRow, Serialize)]
pub struct PortalReading {
    pub reading_id: i32,
    pub meter_number: String,
    pub reading_date: DateTime<Utc>,
    pub previous_units: f64,
    pub current_units: f64,
    pub units_used: f64,
    pub total_cost: f64,
    pub total_cost_kes: f64,
    pub is_billed: bool,
}

impl PortalReading {
    pub fn fmt_usd(&self) -> String {
        format!("{:.2}", self.total_cost)
    }
    pub fn fmt_kes(&self) -> String {
        format!("{:.2}", self.total_cost_kes)
    }
}

#[derive(FromRow, Serialize)]
pub struct InvoiceView {
    pub reading_id: i32,
    pub tenant_name: String,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub house_number: String,
    pub address: Option<String>,
    pub floor_no: Option<i32>,
    pub meter_number: String,
    pub reading_date: DateTime<Utc>,
    pub previous_units: f64,
    pub current_units: f64,
    pub units_used: f64,
    pub water_rate_usd: f64,
    pub exchange_rate_kes: f64,
    pub total_usd: f64,
    pub total_kes: f64,
    pub is_billed: bool,
    pub owner_user_id: Option<Uuid>,
}

impl InvoiceView {
    pub fn fmt_usd(&self) -> String {
        format!("{:.2}", self.total_usd)
    }
    pub fn fmt_kes(&self) -> String {
        format!("{:.2}", self.total_kes)
    }
    pub fn fmt_rate_usd(&self) -> String {
        format!("{:.2}", self.water_rate_usd)
    }
    pub fn fmt_exchange(&self) -> String {
        format!("{:.2}", self.exchange_rate_kes)
    }
}

#[derive(Serialize, Deserialize)]
pub struct OcrResult {
    pub raw_text: String,
    pub detected_number: Option<f64>,
    pub image_path: String,
    pub meter_id: i32,
}

#[derive(Deserialize)]
pub struct ConfirmOcrForm {
    pub meter_id: i32,
    pub current_units: f64,
    pub image_path: String,
    pub previous_units: f64,
}

#[allow(dead_code)]
#[derive(FromRow, Serialize)]
pub struct Setting {
    pub key: String,
    pub value: String,
}

#[derive(Deserialize)]
pub struct SettingsForm {
    pub water_rate: String,
    pub exchange_rate: String,
}

// UPDATED: reading_id is String so empty input does not fail deserialization
#[derive(Deserialize)]
pub struct PaymentForm {
    pub tenant_id: Uuid,
    pub reading_id: String,
    pub amount_usd: f64,
    pub amount_kes: f64,
    pub payment_method: String,
    pub reference_code: String,
    pub payment_type: Option<String>,
    pub notes: Option<String>,
}

#[derive(FromRow, Serialize)]
pub struct PaymentHistoryRow {
    pub id: i32,
    pub reading_id: Option<i32>,
    pub tenant_name: String,
    pub house_number: Option<String>,
    pub floor_no: Option<i32>,
    pub meter_number: Option<String>,
    pub previous_units: Option<f64>,
    pub current_units: Option<f64>,
    pub units_used: Option<f64>,
    pub amount_usd: f64,
    pub amount_kes: f64,
    pub payment_method: String,
    pub reference_code: Option<String>,
    pub paid_at: DateTime<Utc>,
    pub recorded_by_name: Option<String>,
    pub payment_type: String,
    pub notes: Option<String>,
}

impl PaymentHistoryRow {
    pub fn fmt_usd(&self) -> String {
        format!("{:.2}", self.amount_usd)
    }
    pub fn fmt_kes(&self) -> String {
        format!("{:.2}", self.amount_kes)
    }
}

#[derive(Deserialize, Serialize, Default, Clone)]
pub struct PaymentFilter {
    pub tenant_id: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
}

impl PaymentFilter {
    pub fn tenant_uuid(&self) -> Option<Uuid> {
        self.tenant_id
            .as_deref()
            .and_then(|s| s.trim().parse::<Uuid>().ok())
    }
    pub fn start_naive(&self) -> Option<NaiveDate> {
        self.start_date
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
    }
    pub fn end_naive(&self) -> Option<NaiveDate> {
        self.end_date
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
    }
}

#[derive(Deserialize)]
pub struct AmendPaymentForm {
    pub amount_usd: f64,
    pub amount_kes: f64,
    pub payment_method: String,
    pub payment_type: Option<String>,
    pub reference_code: String,
}

#[derive(FromRow, Serialize, Default)]
pub struct StatsSummary {
    pub total_paid_kes: f64,
    pub total_paid_usd: f64,
    pub water_paid_kes: f64,
    pub rent_paid_kes: f64,
    pub outstanding_kes: f64,
    pub outstanding_usd: f64,
    pub cleared_kes: f64,
    pub cleared_usd: f64,
    pub paid_count: i64,
    pub unbilled_count: i64,
}

impl StatsSummary {
    pub fn fmt_paid_kes(&self) -> String { format!("{:.2}", self.total_paid_kes) }
    pub fn fmt_paid_usd(&self) -> String { format!("{:.2}", self.total_paid_usd) }
    pub fn fmt_water_paid(&self) -> String { format!("{:.2}", self.water_paid_kes) }
    pub fn fmt_rent_paid(&self) -> String { format!("{:.2}", self.rent_paid_kes) }
    pub fn fmt_out_kes(&self) -> String { format!("{:.2}", self.outstanding_kes) }
    pub fn fmt_out_usd(&self) -> String { format!("{:.2}", self.outstanding_usd) }
    pub fn fmt_clear_kes(&self) -> String { format!("{:.2}", self.cleared_kes) }
    pub fn fmt_clear_usd(&self) -> String { format!("{:.2}", self.cleared_usd) }
}