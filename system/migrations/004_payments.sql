CREATE TABLE IF NOT EXISTS payments (
    id SERIAL PRIMARY KEY,
    reading_id INT REFERENCES meter_readings(id) ON DELETE SET NULL,
    tenant_id UUID REFERENCES tenants(id) ON DELETE CASCADE,
    amount_usd NUMERIC(10,2) NOT NULL,
    amount_kes NUMERIC(10,2) NOT NULL,
    payment_method VARCHAR(50) NOT NULL DEFAULT 'CASH',
    reference_code VARCHAR(100),
    paid_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    recorded_by UUID REFERENCES users(id)
);

CREATE INDEX IF NOT EXISTS idx_payments_tenant ON payments(tenant_id);
CREATE INDEX IF NOT EXISTS idx_payments_reading ON payments(reading_id);
