use crate::config::DbConfig;
use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Utc};
use mssql_tds::connection::tds_client::{ResultSet, TdsClient};
use mssql_tds::datatypes::column_values::ColumnValues;
use mssql_tds::datatypes::sql_string::SqlString;
use mssql_tds::datatypes::sqltypes::SqlType;
use mssql_tds::message::parameters::rpc_parameters::{RpcParameter, StatusFlags};
use mssql_tds::message::transaction_management::TransactionIsolationLevel;

/// Short-lived wrapper around `mssql_tds::TdsClient`.
pub struct DbConn {
    client: TdsClient,
}

impl DbConn {
    pub async fn connect(cfg: &DbConfig) -> Result<Self> {
        let client = cfg.connect().await?;
        Ok(Self { client })
    }

    pub async fn query(
        &mut self,
        sql: impl Into<String>,
        params: Vec<RpcParameter>,
    ) -> Result<Vec<Vec<ColumnValues>>> {
        self.query_map_owned(sql, params, Ok).await
    }

    /// Stream rows through `mapper` one at a time so large tables (like `rating_history`)
    /// are decoded directly into compact structs without buffering raw `ColumnValues`.
    pub async fn query_map<T, F>(
        &mut self,
        sql: impl Into<String>,
        params: Vec<RpcParameter>,
        mut mapper: F,
    ) -> Result<Vec<T>>
    where
        F: FnMut(&[ColumnValues]) -> Result<T>,
    {
        self.query_map_owned(sql, params, |row| mapper(&row)).await
    }

    async fn query_map_owned<T, F>(
        &mut self,
        sql: impl Into<String>,
        params: Vec<RpcParameter>,
        mut mapper: F,
    ) -> Result<Vec<T>>
    where
        F: FnMut(Vec<ColumnValues>) -> Result<T>,
    {
        let sql_str = sql.into();
        if params.is_empty() {
            self.client
                .execute(sql_str, ())
                .await
                .context("TDS execute failed")?;
        } else {
            self.client
                .execute_sp_executesql(sql_str, params, ())
                .await
                .context("TDS execute_sp_executesql failed")?;
        }

        let mut out = Vec::new();
        if self.client.on_rows() {
            loop {
                match self.client.next_row().await {
                    Ok(Some(row)) => match mapper(row) {
                        Ok(item) => out.push(item),
                        Err(e) => {
                            let _ = self.client.close_query().await;
                            return Err(e);
                        }
                    },
                    Ok(None) => break,
                    Err(e) => {
                        let _ = self.client.close_query().await;
                        return Err(e).context("TDS next_row failed");
                    }
                }
            }
        }
        self.client
            .close_query()
            .await
            .context("TDS close_query failed")?;
        Ok(out)
    }

    pub async fn exec(&mut self, sql: impl Into<String>, params: Vec<RpcParameter>) -> Result<()> {
        let _ = self.query(sql, params).await?;
        Ok(())
    }

    pub async fn begin_tx(&mut self) -> Result<()> {
        self.client
            .begin_transaction(TransactionIsolationLevel::ReadCommitted, None)
            .await
            .context("TDS begin_transaction failed")?;
        Ok(())
    }

    pub async fn commit_tx(&mut self) -> Result<()> {
        self.client
            .commit_transaction(None, None)
            .await
            .context("TDS commit_transaction failed")?;
        Ok(())
    }

    pub async fn rollback_tx(&mut self) -> Result<()> {
        self.client
            .rollback_transaction(None, None)
            .await
            .context("TDS rollback_transaction failed")?;
        Ok(())
    }
}

// --- Parameter Builders ---

pub fn p_str(name: &str, val: impl Into<String>) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::NVarcharMax(Some(SqlString::from_utf8_string(val.into()))),
    )
}

pub fn p_opt_str(name: &str, val: Option<&str>) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::NVarcharMax(val.map(|s| SqlString::from_utf8_string(s.to_string()))),
    )
}

pub fn p_i64(name: &str, val: i64) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::BigInt(Some(val)),
    )
}

pub fn p_opt_i64(name: &str, val: Option<i64>) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::BigInt(val),
    )
}

pub fn p_i32(name: &str, val: i32) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::Int(Some(val)),
    )
}

pub fn p_opt_i32(name: &str, val: Option<i32>) -> RpcParameter {
    RpcParameter::new(Some(name.to_string()), StatusFlags::NONE, SqlType::Int(val))
}

pub fn p_bool(name: &str, val: bool) -> RpcParameter {
    RpcParameter::new(
        Some(name.to_string()),
        StatusFlags::NONE,
        SqlType::Bit(Some(val)),
    )
}

// --- Row Decoders ---

pub fn col_i64(row: &[ColumnValues], idx: usize) -> Result<i64> {
    match row.get(idx) {
        Some(ColumnValues::BigInt(v)) => Ok(*v),
        Some(ColumnValues::Int(v)) => Ok(*v as i64),
        Some(ColumnValues::SmallInt(v)) => Ok(*v as i64),
        Some(ColumnValues::TinyInt(v)) => Ok(*v as i64),
        other => Err(anyhow!("col[{idx}]: expected i64, got {other:?}")),
    }
}

pub fn col_opt_i64(row: &[ColumnValues], idx: usize) -> Result<Option<i64>> {
    match row.get(idx) {
        Some(ColumnValues::Null) | None => Ok(None),
        _ => Ok(Some(col_i64(row, idx)?)),
    }
}

pub fn col_i32(row: &[ColumnValues], idx: usize) -> Result<i32> {
    match row.get(idx) {
        Some(ColumnValues::Int(v)) => Ok(*v),
        Some(ColumnValues::SmallInt(v)) => Ok(*v as i32),
        Some(ColumnValues::TinyInt(v)) => Ok(*v as i32),
        Some(ColumnValues::BigInt(v)) => {
            i32::try_from(*v).map_err(|_| anyhow!("col[{idx}]: BigInt {v} overflows i32"))
        }
        other => Err(anyhow!("col[{idx}]: expected i32, got {other:?}")),
    }
}

pub fn col_opt_i32(row: &[ColumnValues], idx: usize) -> Result<Option<i32>> {
    match row.get(idx) {
        Some(ColumnValues::Null) | None => Ok(None),
        _ => Ok(Some(col_i32(row, idx)?)),
    }
}

pub fn col_f64(row: &[ColumnValues], idx: usize) -> Result<f64> {
    match row.get(idx) {
        Some(ColumnValues::Float(v)) => Ok(*v),
        Some(ColumnValues::Real(v)) => Ok(*v as f64),
        Some(ColumnValues::Int(v)) => Ok(*v as f64),
        Some(ColumnValues::BigInt(v)) => Ok(*v as f64),
        other => Err(anyhow!("col[{idx}]: expected f64, got {other:?}")),
    }
}

pub fn col_bool(row: &[ColumnValues], idx: usize) -> Result<bool> {
    match row.get(idx) {
        Some(ColumnValues::Bit(b)) => Ok(*b),
        Some(ColumnValues::TinyInt(v)) => Ok(*v != 0),
        Some(ColumnValues::Int(v)) => Ok(*v != 0),
        other => Err(anyhow!("col[{idx}]: expected bool, got {other:?}")),
    }
}

pub fn col_str(row: &[ColumnValues], idx: usize) -> Result<String> {
    match row.get(idx) {
        Some(ColumnValues::String(s)) => Ok(s.to_utf8_string()),
        other => Err(anyhow!("col[{idx}]: expected string, got {other:?}")),
    }
}

pub fn col_opt_str(row: &[ColumnValues], idx: usize) -> Result<Option<String>> {
    match row.get(idx) {
        Some(ColumnValues::Null) | None => Ok(None),
        Some(ColumnValues::String(s)) => Ok(Some(s.to_utf8_string())),
        other => Err(anyhow!(
            "col[{idx}]: expected optional string, got {other:?}"
        )),
    }
}

pub fn col_date(row: &[ColumnValues], idx: usize) -> Result<NaiveDate> {
    match row.get(idx) {
        Some(ColumnValues::Date(d)) => {
            let epoch = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
            Ok(epoch + Duration::days(d.get_days() as i64))
        }
        Some(ColumnValues::String(s)) => {
            let txt = s.to_utf8_string();
            NaiveDate::parse_from_str(txt.trim(), "%Y-%m-%d")
                .with_context(|| format!("invalid date string '{txt}'"))
        }
        other => Err(anyhow!("col[{idx}]: expected Date, got {other:?}")),
    }
}

pub fn col_opt_date(row: &[ColumnValues], idx: usize) -> Result<Option<NaiveDate>> {
    match row.get(idx) {
        Some(ColumnValues::Null) | None => Ok(None),
        _ => Ok(Some(col_date(row, idx)?)),
    }
}

/// Decodes a `CONVERT(NVARCHAR(32), col, 126)` or `ColumnValues::DateTime2` into `DateTime<Utc>`.
pub fn col_opt_datetime(row: &[ColumnValues], idx: usize) -> Result<Option<DateTime<Utc>>> {
    match row.get(idx) {
        Some(ColumnValues::Null) | None => Ok(None),
        Some(ColumnValues::String(s)) => {
            let txt = s.to_utf8_string();
            let trimmed = txt.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
                return Ok(Some(dt.with_timezone(&Utc)));
            }
            let ndt = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f")
                .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S"))
                .with_context(|| format!("invalid datetime string '{trimmed}'"))?;
            Ok(Some(DateTime::from_naive_utc_and_offset(ndt, Utc)))
        }
        Some(ColumnValues::DateTime2(dt2)) => {
            let epoch = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
            let date = epoch + Duration::days(dt2.days as i64);
            let nanos = dt2.time.time_nanoseconds;
            let secs = (nanos / 1_000_000_000) as u32;
            let sub_nanos = (nanos % 1_000_000_000) as u32;
            let ndt = date
                .and_hms_nano_opt(secs / 3600, (secs % 3600) / 60, secs % 60, sub_nanos)
                .ok_or_else(|| anyhow!("invalid DateTime2 time component"))?;
            Ok(Some(DateTime::from_naive_utc_and_offset(ndt, Utc)))
        }
        other => Err(anyhow!("col[{idx}]: expected DateTime, got {other:?}")),
    }
}

/// Escape single quotes for safe T-SQL `N'...'` literals in batched bulk inserts.
pub fn sql_nvarchar_literal(s: &str) -> String {
    format!("N'{}'", s.replace('\'', "''"))
}
