use crate::auth::{hash_password, require_admin, AppError, AuthUser};
use crate::models::{
    AmendPaymentForm, ConfirmOcrForm, FloorForm, FloorOption, FullPropertyView, House, HouseForm, MeterForm,
    MeterOption, PaymentFilter, PaymentForm, PaymentHistoryRow, ReadingForm, StatsSummary, SettingsForm, Tenant,
    TenantForm,
};
use askama::Template;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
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
    pub filter_tenant_id: String,
    pub filter_start_date: String,
    pub filter_end_date: String,
    pub stats: StatsSummary,
}

pub async fn dashboard(
    user: AuthUser,
    session: Session,
    Query(filter): Query<PaymentFilter>,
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

    let filter_uuid = filter.tenant_uuid();
    let filter_start = filter.start_naive();
    let filter_end = filter.end_naive();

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
            p.payment_type,
            p.notes,
            p.reference_code,
            p.paid_at,
            u.full_name as recorded_by_name
         FROM payments p
         JOIN tenants t ON p.tenant_id = t.id
         JOIN floors f ON t.floor_id = f.id
         JOIN houses h ON f.house_id = h.id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN LATERAL (
             SELECT r2.id, r2.previous_units, r2.current_units, r2.units_used
             FROM meter_readings r2
             JOIN water_meters m2 ON r2.meter_id = m2.id
             WHERE (p.reading_id IS NOT NULL AND r2.id = p.reading_id)
                OR (p.reading_id IS NULL AND m2.tenant_id = p.tenant_id)
             ORDER BY CASE WHEN p.reading_id IS NOT NULL THEN 0 ELSE 1 END, r2.reading_date DESC
             LIMIT 1
         ) r ON true
         LEFT JOIN users u ON p.recorded_by = u.id
         WHERE ($1::uuid IS NULL OR p.tenant_id = $1)
           AND ($2::date IS NULL OR p.paid_at::date >= $2)
           AND ($3::date IS NULL OR p.paid_at::date <= $3)
         ORDER BY p.paid_at DESC
         LIMIT 100"
    )
    .bind(filter_uuid)
    .bind(filter_start)
    .bind(filter_end)
    .fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let water_rate: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'water_rate'")
        .fetch_one(&pool).await.unwrap_or_else(|_| "1.50".to_string());
        
    let exchange_rate: String = sqlx::query_scalar("SELECT value FROM settings WHERE key = 'exchange_rate_kes'")
        .fetch_one(&pool).await.unwrap_or_else(|_| "130.00".to_string());

    let stats: StatsSummary = sqlx::query_as(
        "SELECT
            COALESCE((SELECT SUM(amount_kes) FROM payments), 0)::float8 as total_paid_kes,
            COALESCE((SELECT SUM(amount_usd) FROM payments), 0)::float8 as total_paid_usd,
            COALESCE((SELECT SUM(amount_kes) FROM payments WHERE payment_type = 'WATER'), 0)::float8 as water_paid_kes,
            COALESCE((SELECT SUM(amount_kes) FROM payments WHERE payment_type = 'HOUSE_RENT'), 0)::float8 as rent_paid_kes,
            COALESCE((
                SELECT SUM(round((lr.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2))
                FROM (
                    SELECT DISTINCT ON (m.id) r.units_used, r.is_billed
                    FROM water_meters m
                    JOIN meter_readings r ON r.meter_id = m.id
                    ORDER BY m.id, r.reading_date DESC
                ) lr WHERE lr.is_billed = FALSE
            ), 0)::float8 as outstanding_kes,
            COALESCE((
                SELECT SUM(round((lr.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2))
                FROM (
                    SELECT DISTINCT ON (m.id) r.units_used, r.is_billed
                    FROM water_meters m
                    JOIN meter_readings r ON r.meter_id = m.id
                    ORDER BY m.id, r.reading_date DESC
                ) lr WHERE lr.is_billed = FALSE
            ), 0)::float8 as outstanding_usd,
            COALESCE((
                SELECT SUM(round((lr.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2))
                FROM (
                    SELECT DISTINCT ON (m.id) r.units_used, r.is_billed
                    FROM water_meters m
                    JOIN meter_readings r ON r.meter_id = m.id
                    ORDER BY m.id, r.reading_date DESC
                ) lr WHERE lr.is_billed = TRUE
            ), 0)::float8 as cleared_kes,
            COALESCE((
                SELECT SUM(round((lr.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2))
                FROM (
                    SELECT DISTINCT ON (m.id) r.units_used, r.is_billed
                    FROM water_meters m
                    JOIN meter_readings r ON r.meter_id = m.id
                    ORDER BY m.id, r.reading_date DESC
                ) lr WHERE lr.is_billed = TRUE
            ), 0)::float8 as cleared_usd,
            (SELECT COUNT(*) FROM payments)::bigint as paid_count,
            COALESCE((
                SELECT COUNT(*)
                FROM (
                    SELECT DISTINCT ON (m.id) r.is_billed
                    FROM water_meters m
                    JOIN meter_readings r ON r.meter_id = m.id
                    ORDER BY m.id, r.reading_date DESC
                ) lr WHERE lr.is_billed = FALSE
            ), 0)::bigint as unbilled_count"
    ).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let tpl = DashboardTemplate { 
        houses,
        floor_options,
        tenants,
        meter_options,
        master_table,
        payment_history,
        water_rate,
        exchange_rate,
        flash_message,
        flash_type,
        stats,
        filter_tenant_id: filter.tenant_id.clone().unwrap_or_default(),
        filter_start_date: filter.start_date.clone().unwrap_or_default(),
        filter_end_date: filter.end_date.clone().unwrap_or_default(),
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

    let ptype = form.payment_type.clone().unwrap_or_else(|| "WATER".to_string());
    let mut parsed_reading_id: Option<i32> = if form.reading_id.trim().is_empty() {
        None
    } else {
        form.reading_id.trim().parse::<i32>().ok()
    };

    if ptype == "WATER" && parsed_reading_id.is_none() {
        parsed_reading_id = sqlx::query_scalar(
            "SELECT r.id
             FROM meter_readings r
             JOIN water_meters m ON r.meter_id = m.id
             WHERE m.tenant_id = $1
             ORDER BY r.reading_date DESC
             LIMIT 1"
        )
        .bind(form.tenant_id)
        .fetch_optional(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    // Auto-resolve to the tenant's latest reading if left blank
    if parsed_reading_id.is_none() {
        parsed_reading_id = sqlx::query_scalar(
            "SELECT r.id
             FROM meter_readings r
             JOIN water_meters m ON r.meter_id = m.id
             WHERE m.tenant_id = $1
             ORDER BY r.reading_date DESC
             LIMIT 1"
        )
        .bind(form.tenant_id)
        .fetch_optional(&pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    let usd = (form.amount_usd * 100.0).round() / 100.0;
    let kes = (form.amount_kes * 100.0).round() / 100.0;

    sqlx::query(
        "INSERT INTO payments (reading_id, tenant_id, amount_usd, amount_kes, payment_method, reference_code, recorded_by, payment_type, notes)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"
    )
    .bind(parsed_reading_id)
    .bind(form.tenant_id)
    .bind(usd)
    .bind(kes)
    .bind(&form.payment_method)
    .bind(&form.reference_code)
    .bind(user.id)
    .bind(&ptype)
    .bind(&form.notes)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if ptype == "WATER" {
        if let Some(rid) = parsed_reading_id {
            let _ = sqlx::query("UPDATE meter_readings SET is_billed = TRUE WHERE id = $1")
                .bind(rid)
                .execute(&pool)
                .await;
        }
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

pub async fn notify_all_unbilled(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let unbilled: Vec<(Uuid, String, String, String, i32, f64, f64, f64, f64, f64)> = sqlx::query_as(
        "SELECT 
            t.id,
            t.full_name,
            u.email,
            m.meter_number,
            r.id as reading_id,
            r.previous_units::float8,
            r.current_units::float8,
            r.units_used::float8,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2)::float8,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2)::float8
         FROM tenants t
         JOIN users u ON t.user_id = u.id
         JOIN water_meters m ON m.tenant_id = t.id
         JOIN LATERAL (
             SELECT id, previous_units, current_units, units_used, is_billed
             FROM meter_readings
             WHERE meter_id = m.id
             ORDER BY reading_date DESC LIMIT 1
         ) r ON true
         WHERE r.is_billed = FALSE"
    )
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if unbilled.is_empty() {
        let _ = session.insert("flash_message", "ℹ️ No unbilled tenants found.".to_string()).await;
        let _ = session.insert("flash_type", "info".to_string()).await;
        return Ok(Redirect::to("/admin"));
    }

    let smtp_user = std::env::var("SMTP_USER").unwrap_or_default();
    let smtp_pass = std::env::var("SMTP_PASS").unwrap_or_default();
    let smtp_host = std::env::var("SMTP_HOST").unwrap_or_else(|_| "smtp-relay.brevo.com".into());
    let smtp_port: u16 = std::env::var("SMTP_PORT").unwrap_or_else(|_| "587".into()).parse().unwrap_or(587);
    let from_email = std::env::var("SMTP_FROM").unwrap_or_else(|_| smtp_user.clone());
    let from_name = std::env::var("SMTP_FROM_NAME").unwrap_or_else(|_| "Regime Flyers".into());

    let creds = Credentials::new(smtp_user, smtp_pass);
    let mailer = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp_host)
        .unwrap()
        .port(smtp_port)
        .credentials(creds)
        .build();

    let mut sent = 0usize;
    let mut failed = 0usize;

    for (_tid, name, email_to, meter, reading_id, prev, curr, used, usd_val, kes_val) in unbilled {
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
            name, meter, prev, curr, used, kes_val, usd_val
        );

        let email = match Message::builder()
            .from(format!("{} <{}>", from_name, from_email).parse().unwrap())
            .to(email_to.parse().unwrap())
            .subject("Your Water Bill from Regime Flyers")
            .header(ContentType::TEXT_HTML)
            .body(email_body)
        {
            Ok(e) => e,
            Err(e) => {
                tracing::error!("Email build error for {}: {:?}", name, e);
                failed += 1;
                continue;
            }
        };

        match mailer.send(email).await {
            Ok(_) => {
                let _ = sqlx::query("UPDATE meter_readings SET is_billed = TRUE WHERE id = $1")
                    .bind(reading_id)
                    .execute(&pool)
                    .await;
                sent += 1;
                tracing::info!("📧 Bulk notified {} (KSh {:.2})", name, kes_val);
            }
            Err(e) => {
                tracing::error!("Failed bulk email to {}: {:?}", name, e);
                failed += 1;
            }
        }
    }

    let msg = format!("📢 Bulk notify complete: {} sent, {} failed.", sent, failed);
    let _ = session.insert("flash_message", msg).await;
    let _ = session.insert(
        "flash_type",
        if failed == 0 { "success".to_string() } else { "info".to_string() },
    )
    .await;

    Ok(Redirect::to("/admin"))
}

#[derive(Template)]
#[template(path = "payments_report.html")]
pub struct PaymentsReportTemplate {
    pub payments: Vec<PaymentHistoryRow>,
    pub filter_label: String,
    pub date_label: String,
    pub generated_at: String,
    pub total_kes: String,
    pub total_usd: String,
}

pub async fn print_payments_report(
    user: AuthUser,
    Query(filter): Query<PaymentFilter>,
    State(pool): State<PgPool>,
) -> Result<Html<String>, AppError> {
    require_admin(&user)?;

    let filter_uuid = filter.tenant_uuid();
    let filter_start = filter.start_naive();
    let filter_end = filter.end_naive();

    let payments: Vec<PaymentHistoryRow> = sqlx::query_as(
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
            p.payment_type,
            p.notes,
            p.reference_code,
            p.paid_at,
            u.full_name as recorded_by_name
         FROM payments p
         JOIN tenants t ON p.tenant_id = t.id
         JOIN floors f ON t.floor_id = f.id
         JOIN houses h ON f.house_id = h.id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN LATERAL (
             SELECT r2.id, r2.previous_units, r2.current_units, r2.units_used
             FROM meter_readings r2
             JOIN water_meters m2 ON r2.meter_id = m2.id
             WHERE (p.reading_id IS NOT NULL AND r2.id = p.reading_id)
                OR (p.reading_id IS NULL AND m2.tenant_id = p.tenant_id)
             ORDER BY CASE WHEN p.reading_id IS NOT NULL THEN 0 ELSE 1 END, r2.reading_date DESC
             LIMIT 1
         ) r ON true
         LEFT JOIN users u ON p.recorded_by = u.id
         WHERE ($1::uuid IS NULL OR p.tenant_id = $1)
           AND ($2::date IS NULL OR p.paid_at::date >= $2)
           AND ($3::date IS NULL OR p.paid_at::date <= $3)
         ORDER BY p.paid_at DESC"
    )
    .bind(filter_uuid)
    .bind(filter_start)
    .bind(filter_end)
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let filter_label: String = if let Some(uid) = filter_uuid {
        let name: Option<String> = sqlx::query_scalar("SELECT full_name FROM tenants WHERE id = $1")
            .bind(uid)
            .fetch_optional(&pool)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        name.unwrap_or_else(|| "All Tenants".to_string())
    } else {
        "All Tenants".to_string()
    };

    let date_label = match (filter_start, filter_end) {
        (Some(s), Some(e)) => format!("{} to {}", s, e),
        (Some(s), None) => format!("From {}", s),
        (None, Some(e)) => format!("Up to {}", e),
        (None, None) => "All Dates".to_string(),
    };

    let sum_kes: f64 = payments.iter().map(|p| p.amount_kes).sum();
    let sum_usd: f64 = payments.iter().map(|p| p.amount_usd).sum();

    let tpl = PaymentsReportTemplate {
        payments,
        filter_label,
        date_label,
        generated_at: chrono::Utc::now().format("%Y-%m-%d %H:%M UTC").to_string(),
        total_kes: format!("{:.2}", sum_kes),
        total_usd: format!("{:.2}", sum_usd),
    };
    Ok(Html(tpl.render().unwrap()))
}

pub async fn export_payments_csv(
    user: AuthUser,
    Query(filter): Query<PaymentFilter>,
    State(pool): State<PgPool>,
) -> Result<(HeaderMap, String), AppError> {
    require_admin(&user)?;

    let filter_uuid = filter.tenant_uuid();
    let filter_start = filter.start_naive();
    let filter_end = filter.end_naive();

    let payments: Vec<PaymentHistoryRow> = sqlx::query_as(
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
            p.payment_type,
            p.notes,
            p.reference_code,
            p.paid_at,
            u.full_name as recorded_by_name
         FROM payments p
         JOIN tenants t ON p.tenant_id = t.id
         JOIN floors f ON t.floor_id = f.id
         JOIN houses h ON f.house_id = h.id
         LEFT JOIN water_meters m ON t.id = m.tenant_id
         LEFT JOIN LATERAL (
             SELECT r2.id, r2.previous_units, r2.current_units, r2.units_used
             FROM meter_readings r2
             JOIN water_meters m2 ON r2.meter_id = m2.id
             WHERE (p.reading_id IS NOT NULL AND r2.id = p.reading_id)
                OR (p.reading_id IS NULL AND m2.tenant_id = p.tenant_id)
             ORDER BY CASE WHEN p.reading_id IS NOT NULL THEN 0 ELSE 1 END, r2.reading_date DESC
             LIMIT 1
         ) r ON true
         LEFT JOIN users u ON p.recorded_by = u.id
         WHERE ($1::uuid IS NULL OR p.tenant_id = $1)
           AND ($2::date IS NULL OR p.paid_at::date >= $2)
           AND ($3::date IS NULL OR p.paid_at::date <= $3)
         ORDER BY p.paid_at DESC"
    )
    .bind(filter_uuid)
    .bind(filter_start)
    .bind(filter_end)
    .fetch_all(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let esc = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
    let mut csv = String::from("Date Paid,Tenant,House,Floor,Meter,Previous,Current,Used,Amount KES,Amount USD,Method,Reference,Recorded By\n");

    for p in payments {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{},{},{:.2},{:.2},{},{},{}\n",
            esc(&p.paid_at.format("%Y-%m-%d %H:%M").to_string()),
            esc(&p.tenant_name),
            esc(p.house_number.as_deref().unwrap_or("")),
            p.floor_no.map(|f| f.to_string()).unwrap_or_default(),
            esc(p.meter_number.as_deref().unwrap_or("")),
            p.previous_units.map(|u| u.to_string()).unwrap_or_default(),
            p.current_units.map(|u| u.to_string()).unwrap_or_default(),
            p.units_used.map(|u| u.to_string()).unwrap_or_default(),
            p.amount_kes,
            p.amount_usd,
            esc(&p.payment_method),
            esc(p.reference_code.as_deref().unwrap_or("")),
            esc(p.recorded_by_name.as_deref().unwrap_or("System")),
        ));
    }

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "text/csv; charset=utf-8".parse().unwrap());
    headers.insert(
        header::CONTENT_DISPOSITION,
        "attachment; filename=\"regime_flyers_payments.csv\"".parse().unwrap(),
    );

    Ok((headers, csv))
}

pub async fn delete_payment(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
    Path(payment_id): Path<i32>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let deleted: Option<Option<i32>> = sqlx::query_scalar(
        "DELETE FROM payments WHERE id = $1 RETURNING reading_id"
    )
    .bind(payment_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    if let Some(Some(rid)) = deleted {
        let _ = sqlx::query("UPDATE meter_readings SET is_billed = FALSE WHERE id = $1")
            .bind(rid)
            .execute(&pool)
            .await;
    }

    let _ = session.insert("flash_message", "🗑️ Payment deleted.".to_string()).await;
    let _ = session.insert("flash_type", "info".to_string()).await;

    Ok(Redirect::to("/admin"))
}

pub async fn amend_payment(
    user: AuthUser,
    session: Session,
    State(pool): State<PgPool>,
    Path(payment_id): Path<i32>,
    Form(form): Form<AmendPaymentForm>,
) -> Result<Redirect, AppError> {
    require_admin(&user)?;

    let ptype = form.payment_type.unwrap_or_else(|| "WATER".to_string());
    let usd = (form.amount_usd * 100.0).round() / 100.0;
    let kes = (form.amount_kes * 100.0).round() / 100.0;

    sqlx::query(
        "UPDATE payments SET
            amount_usd = $1,
            amount_kes = $2,
            payment_method = $3,
            payment_type = $4,
            reference_code = $5
         WHERE id = $6"
    )
    .bind(usd)
    .bind(kes)
    .bind(&form.payment_method)
    .bind(&ptype)
    .bind(&form.reference_code)
    .bind(payment_id)
    .execute(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let _ = session.insert("flash_message", "✏️ Payment updated successfully.".to_string()).await;
    let _ = session.insert("flash_type", "success".to_string()).await;

    Ok(Redirect::to("/admin"))
}