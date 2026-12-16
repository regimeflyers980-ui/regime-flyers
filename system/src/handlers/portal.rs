use crate::auth::{AppError, AuthUser};
use crate::models::{InvoiceView, PaymentHistoryRow, PortalReading};
use askama::Template;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{Html, Redirect},
};
use sqlx::PgPool;

#[derive(Template)]
#[template(path = "portal_dashboard.html")]
pub struct PortalTemplate {
    pub tenant_name: String,
    pub readings: Vec<PortalReading>,
    pub payments: Vec<PaymentHistoryRow>,
}

pub async fn dashboard(
    user: AuthUser,
    State(pool): State<PgPool>,
) -> Result<Html<String>, AppError> {
    if user.role == "ADMIN" {
        return Err(Redirect::to("/admin").into());
    }

    let tenant_name: String = sqlx::query_scalar("SELECT full_name FROM tenants WHERE user_id = $1")
        .bind(user.id).fetch_one(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let readings: Vec<PortalReading> = sqlx::query_as(
        "SELECT 
            r.id as reading_id,
            m.meter_number, 
            r.reading_date, 
            r.previous_units::float8, 
            r.current_units::float8, 
            r.units_used::float8,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2)::float8 as total_cost,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2)::float8 as total_cost_kes,
            r.is_billed
         FROM meter_readings r
         JOIN water_meters m ON r.meter_id = m.id
         JOIN tenants t ON m.tenant_id = t.id
         WHERE t.user_id = $1
         ORDER BY r.reading_date DESC"
    )
    .bind(user.id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    // NEW: Tenant's own payment history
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
            NULL::text as notes,
            p.reference_code,
            p.paid_at,
            NULL::text as recorded_by_name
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
         WHERE t.user_id = $1
         ORDER BY p.paid_at DESC
         LIMIT 50"
    )
    .bind(user.id).fetch_all(&pool).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let tpl = PortalTemplate { tenant_name, readings, payments };
    Ok(Html(tpl.render().unwrap()))
}

#[derive(Template)]
#[template(path = "invoice.html")]
pub struct InvoiceTemplate {
    pub invoice: InvoiceView,
}

pub async fn view_invoice(
    user: AuthUser,
    State(pool): State<PgPool>,
    Path(reading_id): Path<i32>,
) -> Result<Html<String>, AppError> {
    let invoice: Option<InvoiceView> = sqlx::query_as(
        "SELECT 
            r.id as reading_id,
            t.full_name as tenant_name,
            t.phone,
            u.email,
            h.house_number,
            h.address,
            f.floor_no,
            m.meter_number,
            r.reading_date,
            r.previous_units::float8 as previous_units,
            r.current_units::float8 as current_units,
            r.units_used::float8 as units_used,
            round((SELECT value::numeric FROM settings WHERE key = 'water_rate'), 2)::float8 as water_rate_usd,
            round((SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'), 2)::float8 as exchange_rate_kes,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate'))::numeric, 2)::float8 as total_usd,
            round((r.units_used * (SELECT value::numeric FROM settings WHERE key = 'water_rate') * (SELECT value::numeric FROM settings WHERE key = 'exchange_rate_kes'))::numeric, 2)::float8 as total_kes,
            r.is_billed,
            t.user_id as owner_user_id
         FROM meter_readings r
         JOIN water_meters m ON r.meter_id = m.id
         JOIN tenants t ON m.tenant_id = t.id
         JOIN floors f ON t.floor_id = f.id
         JOIN houses h ON f.house_id = h.id
         LEFT JOIN users u ON t.user_id = u.id
         WHERE r.id = $1"
    )
    .bind(reading_id)
    .fetch_optional(&pool)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let invoice = invoice.ok_or(StatusCode::NOT_FOUND)?;

    if user.role != "ADMIN" && invoice.owner_user_id != Some(user.id) {
        return Err(StatusCode::FORBIDDEN.into());
    }

    let tpl = InvoiceTemplate { invoice };
    Ok(Html(tpl.render().unwrap()))
}
