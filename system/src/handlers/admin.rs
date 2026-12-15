use crate::auth::{hash_password, require_admin, AppError, AuthUser};
use crate::models::{
    ConfirmOcrForm, FloorForm, FloorOption, FullPropertyView, House, HouseForm, MeterForm,
    MeterOption, PaymentForm, PaymentHistoryRow, ReadingForm, SettingsForm, Tenant, TenantForm,
};
use askama::Template;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{Html, Redirect},
    Form,
};
use lettre::{
    message::header::ContentType, transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use sqlx::PgPool;
use tower_sessions::Session;
use uuid::Uuid;

#[derive(Template)]
#[template(path = "admin_dashboard.html")]
pub struct DashboardTemplate {
    pub houses: Vec<House>,
    pub floor_options: Vec<FloorOption>,
    pub tenants: Vec<Tenant>,
    pub meter_options: Vec<MeterOption>,
    pub master_table: Vec<FullPropertyView>,
    pub payment_history: Vec<PaymentHistoryRow>,
    pub water_rate: String,
    pub exchange_rate: String,
    pub flash_message: Option<String>,
    pub flash_type: Option<String>,
}

pub async fn dashboard(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
) -> Result<Html<String>, AppError> {
    require_admin(&user)?;

    let flash_message: Option<String> = session.remove("flash_message").await.unwrap_or_default();
    let flash_type: Option<String> = session.remove("flash_type").await.unwrap_or_default();

    let houses: Vec<House> = sqlx::query_as("SELECT id, house_number, address FROM houses ORDER BY house_number")
        .fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let floor_options: Vec<FloorOption> = sqlx::query_as(
        "SELECT f.id, h.house_number, f.floor_no FROM floors f JOIN houses h ON f.house_id = h.id ORDER BY h.house_number, f.floor_no"
    ).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let tenants: Vec<Tenant> = sqlx::query_as(
        "SELECT id, floor_id, full_name, phone FROM tenants ORDER BY full_name"
    ).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let meter_options: Vec<MeterOption> = sqlx::query_as(
        "SELECT 
            m.id, 
            m.meter_number, 
            t.full_name as tenant_name,
            r.current_units::float8 as last_units
         FROM water_meters m
         LEFT JOIN tenants t ON m.tenant_id = t.id
         LEFT JOIN LATERAL (
             SELECT current_units
             FROM meter_readings
             WHERE meter_id = m.id
             ORDER BY reading_date DESC LIMIT 1
         ) r ON true
         ORDER BY m.meter_number"
    ).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let master_table: Vec<FullPropertyView> = sqlx::query_as(
        "SELECT 
            t.id as tenant_id,
            t.user_id,
            h.house_number, 
            h.address, 
            f.floor_no, 
            f.capacity,
            t.full_name as tenant_name, 
            t.phone, 
            m.meter_number,
            r.id as reading_id,
            r.previous_units::float8 as previous_units,
            r.current_units::float8 as current_units,
            r.units_used::float8 as units_used,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2)::float8 as total_cost,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2)::float8 as total_cost_kes,
            r.is_billed
         FROM houses h
         LEFT JOIN floors f ON h.id = f.house_id
         LEFT JOIN tenants t ON f.id = t.floor_id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN LATERAL (
             SELECT id, previous_units, current_units, units_used, is_billed
             FROM meter_readings
             WHERE meter_id = m.id
             ORDER BY reading_date DESC LIMIT 1
         ) r ON true
         ORDER BY h.house_number, f.floor_no, t.full_name"
    ).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let payment_history: Vec<PaymentHistoryRow> = sqlx::query_as(
        "SELECT 
            p.id,
            p.reading_id,
            t.full_name as tenant_name,
            h.house_number,
            f.floor_no,
            m.meter_number,
            r.previous_units::float8 as previous_units,
            r.current_units::float8 as current_units,
            r.units_used::float8 as units_used,
            p.amount_usd::float8 as amount_usd,
            p.amount_kes::float8 as amount_kes,
            p.payment_method,
            p.reference_code,
            p.paid_at,
            u.full_name as recorded_by_name
         FROM payments p
         JOIN tenants t ON p.tenant_id = t.id
         JOIN floors f ON t.floor_id = f.id
         JOIN houses h ON f.house_id = h.id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN meter_readings r ON p.reading_id = r.id
         LEFT JOIN users u ON p.recorded_by = u.id
         ORDER BY p.paid_at DESC
         LIMIT 100"
    ).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let water_rate: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'water_rate'")
        .fetch_one(&pool).await.unwrap_or_else(|_| "1.50".to_string());
        
    let exchange_rate: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'exchange_rate_kes'")
        .fetch_one(&pool).await.unwrap_or_else(|_| "130.00".to_string());

    let tpl = DashboardTemplate { 
        houses, floor_options, tenants, meter_options, master_table, payment_history,
        water_rate, exchange_rate, flash_message, flash_type,
    };
    Ok(Html(tpl.render().unwrap()))
}

pub async fn update_settings(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<SettingsForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("UPDATE settings SET value = $1 WHERE key = 'water_rate'")
        .bind(&form.water_rate).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    sqlx::query("UPDATE settings SET value = $1 WHERE key = 'exchange_rate_kes'")
        .bind(&form.exchange_rate).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn add_house(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<HouseForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO houses (house_number, address) VALUES ($1, $2)")
        .bind(&form.house_number).bind(&form.address).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn add_floor(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<FloorForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO floors (house_id, floor_no, capacity) VALUES ($1, $2, $3)")
        .bind(form.house_id).bind(form.floor_no).bind(form.capacity).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn add_tenant(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<TenantForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO tenants (floor_id, full_name, phone) VALUES ($1, $2, $3)")
        .bind(form.floor_id).bind(&form.full_name).bind(&form.phone).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn add_meter(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<MeterForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO water_meters (meter_number, tenant_id) VALUES ($1, $2)")
        .bind(&form.meter_number).bind(form.tenant_id).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn add_reading(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<ReadingForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO meter_readings (meter_id, previous_units, current_units, source, created_by) VALUES ($1, $2, $3, 'MANUAL', $4)")
    .bind(form.meter_id).bind(form.previous_units).bind(form.current_units).bind(user.id)
    .execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn confirm_ocr_reading(
    user: AuthUser, State(pool): State<PgPool>, Form(form): Form<ConfirmOcrForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("INSERT INTO meter_readings (meter_id, previous_units, current_units, source, image_path, created_by) VALUES ($1, $2, $3, 'OCR_SCAN', $4, $5)")
    .bind(form.meter_id).bind(form.previous_units).bind(form.current_units).bind(&form.image_path).bind(user.id)
    .execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn toggle_billed(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
    Path(reading_id): Path<i32>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let new_status: Option<bool> = sqlx::query_scalar(
        "UPDATE meter_readings SET is_billed = NOT is_billed WHERE id = $1 RETURNING is_billed"
    )
    .bind(reading_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    match new_status {
        Some(true) => {
            let _ = sqlx::query(
                "INSERT INTO payments (reading_id, tenant_id, amount_usd, amount_kes, payment_method, reference_code, recorded_by)
                 SELECT 
                    r.id,
                    t.id,
                    round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2),
                    round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2),
                    'CONFIRMED',
                    'RF-' || r.id,
                    $2
                 FROM meter_readings r
                 JOIN water_meters m ON r.meter_id = m.id
                 JOIN tenants t ON m.tenant_id = t.id
                 WHERE r.id = $1
                   AND NOT EXISTS (SELECT 1 FROM payments WHERE reading_id = $1)"
            )
            .bind(reading_id)
            .bind(user.id)
            .execute(&pool)
            .await;

            let _ = session.insert("flash_message", "✅ Reading marked as Billed/Paid and logged to history.".to_string()).await;
            let _ = session.insert("flash_type", "success".to_string()).await;
        }
        Some(false) => {
            let _ = session.insert("flash_message", "ℹ️ Reading marked as Unbilled/Pending.".to_string()).await;
            let _ = session.insert("flash_type", "info".to_string()).await;
        }
        None => {
            let _ = session.insert("flash_message", "⚠️ Reading not found.".to_string()).await;
            let _ = session.insert("flash_type", "error".to_string()).await;
        }
    }

    Ok(Redirect::to("/admin"))
}

// UPDATED: Safely parses optional reading_id from String
pub async fn record_payment(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
    Form(form): Form<PaymentForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let parsed_reading_id: Option<i32> = if form.reading_id.trim().is_empty() {
        None
    } else {
        form.reading_id.trim().parse::<i32>().ok()
    };

    let usd = (form.amount_usd * 100.0).round() / 100.0;
    let kes = (form.amount_kes * 100.0).round() / 100.0;

    sqlx::query(
        "INSERT INTO payments (reading_id, tenant_id, amount_usd, amount_kes, payment_method, reference_code, recorded_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)"
    )
    .bind(parsed_reading_id)
    .bind(form.tenant_id)
    .bind(usd)
    .bind(kes)
    .bind(&form.payment_method)
    .bind(&form.reference_code)
    .bind(user.id)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if let Some(rid) = parsed_reading_id {
        let _ = sqlx::query("UPDATE meter_readings SET is_billed = TRUE WHERE id = $1")
            .bind(rid)
            .execute(&pool)
            .await;
    }

    let _ = session.insert("flash_message", "💰 Payment recorded successfully.".to_string()).await;
    let _ = session.insert("flash_type", "success".to_string()).await;

    Ok(Redirect::to("/admin"))
}

pub async fn delete_tenant(
    user: AuthUser, State(pool): State<PgPool>, Path(tenant_id): Path<Uuid>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    sqlx::query("DELETE FROM tenants WHERE id = $1")
        .bind(tenant_id).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn create_tenant_account(
    user: AuthUser, State(pool): State<PgPool>, Path(tenant_id): Path<Uuid>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;
    let tenant: (String, Option<String>) = sqlx::query_as("SELECT full_name, phone FROM tenants WHERE id = $1")
        .bind(tenant_id).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let email = format!("{}@tenant.regime", tenant.0.to_lowercase().replace(" ", ""));
    let password_hash = hash_password("Tenant123!");

    let user_id: Uuid = sqlx::query_scalar("INSERT INTO users (email, password_hash, role, full_name) VALUES ($1, $2, 'TENANT', $3) RETURNING id")
    .bind(&email).bind(&password_hash).bind(&tenant.0).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    sqlx::query("UPDATE tenants SET user_id = $1 WHERE id = $2")
        .bind(user_id).bind(tenant_id).execute(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Redirect::to("/admin"))
}

pub async fn notify_tenant(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
    Path(tenant_id): Path<Uuid>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let data: Option<(String, Option<String>, Option<String>, Option<String>, Option<f64>, Option<f64>, Option<f64>, Option<f64>, Option<f64>)> = sqlx::query_as(
        "SELECT 
            t.full_name, 
            t.phone, 
            u.email,
            m.meter_number,
            r.previous_units::float8, 
            r.current_units::float8, 
            r.units_used::float8,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2)::float8,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2)::float8
         FROM tenants t
         LEFT JOIN users u ON t.user_id = u.id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN LATERAL (
             SELECT previous_units, current_units, units_used
             FROM meter_readings
             WHERE meter_id = m.id
             ORDER BY reading_date DESC LIMIT 1
         ) r ON true
         WHERE t.id = $1"
    )
    .bind(tenant_id).fetch_optional(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if let Some((name, _phone, email_opt, meter, prev, curr, used, usd, kes)) = data {
        if let (Some(email_to), Some(m), Some(p), Some(c), Some(u), Some(usd_val), Some(kes_val)) = (email_opt, meter, prev, curr, used, usd, kes) {
            
            let email_body = format!(
                "<h2>Regime Flyers - Water Bill</h2>
                 <p>Hello <strong>{}</strong>,</p>
                 <p>Here is your latest water consumption summary for meter <strong>{}</strong>.</p>
                 <ul>
                    <li>Previous Reading: {}</li>
                    <li>Current Reading: {}</li>
                    <li><strong>Units Used: {}</strong></li>
                 </ul>
                 <h3>Total Amount Due: KSh {:.2} (${:.2})</h3>
                 <p>Thank you for your continued tenancy.</p>",
                name, m, p, c, u, kes_val, usd_val
            );

            let smtp_user = std::env::var("SMTP_USER").unwrap_or_default();
            let smtp_pass = std::env::var("SMTP_PASS").unwrap_or_default();
            let smtp_host = std::env::var("SMTP_HOST").unwrap_or_else(|_| "smtp-relay.brevo.com".into());
            let smtp_port: u16 = std::env::var("SMTP_PORT").unwrap_or_else(|_| "587".into()).parse().unwrap_or(587);
            let from_email = std::env::var("SMTP_FROM").unwrap_or_else(|_| "dulldragon4peace@gmail.com".into());
            let from_name = std::env::var("SMTP_FROM_NAME").unwrap_or_else(|_| "Regime Flyers".into());
            
            let creds = Credentials::new(smtp_user, smtp_pass);

            let mailer = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp_host)
                .unwrap()
                .port(smtp_port)
                .credentials(creds)
                .build();

            let email = Message::builder()
                .from(format!("{} <{}>", from_name, from_email).parse().unwrap())
                .to(email_to.parse().unwrap())
                .subject("Your Water Bill from Regime Flyers")
                .header(ContentType::TEXT_HTML)
                .body(email_body)
                .unwrap();

            match mailer.send(email).await {
                Ok(_) => {
                    let _ = sqlx::query(
                        "UPDATE meter_readings SET is_billed = TRUE 
                         WHERE id = (
                             SELECT r.id FROM meter_readings r
                             JOIN water_meters m ON r.meter_id = m.id
                             WHERE m.tenant_id = $1
                             ORDER BY r.reading_date DESC LIMIT 1
                         )"
                    ).bind(tenant_id).execute(&pool).await;

                    let msg = format!("📧 Email successfully sent to {} (KSh {:.2})", name, kes_val);
                    tracing::info!("{}", msg);
                    let _ = session.insert("flash_message", msg).await;
                    let _ = session.insert("flash_type", "success".to_string()).await;
                }
                Err(e) => {
                    let msg = format!("❌ Failed to send email to {}: {}", name, e);
                    tracing::error!("{}", msg);
                    let _ = session.insert("flash_message", msg).await;
                    let _ = session.insert("flash_type", "error".to_string()).await;
                }
            }

        } else {
            let msg = format!("⚠️ Cannot notify {}: No email account or reading data available.", name);
            tracing::warn!("{}", msg);
            let _ = session.insert("flash_message", msg).await;
            let _ = session.insert("flash_type", "error".to_string()).await;
        }
    } else {
        let _ = session.insert("flash_message", "⚠️ Tenant not found.".to_string()).await;
        let _ = session.insert("flash_type", "error".to_string()).await;
    }
    Ok(Redirect::to("/admin"))
}
