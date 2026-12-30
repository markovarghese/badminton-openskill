use crate::client::{DbConn, col_i32, col_str, p_i32, p_str};
use crate::config::DbConfig;
use anyhow::{Context, Result, anyhow};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use tracing::info;

pub struct Migration {
    pub version: i32,
    pub name: &'static str,
    pub sql: &'static str,
}

pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "0001_initial_schema",
        sql: include_str!("../../../migrations/0001_initial_schema.sql"),
    },
    Migration {
        version: 2,
        name: "0002_openskill_config_hash",
        sql: include_str!("../../../migrations/0002_openskill_config_hash.sql"),
    },
];

/// Ensure target database exists (when possible) and apply all embedded T-SQL migrations
/// transactionally and idempotently, tracking versions in `dbo._schema_migrations`.
pub async fn run_migrations(cfg: &DbConfig) -> Result<usize> {
    cfg.ensure_database_exists().await?;
    let mut conn = DbConn::connect(cfg).await?;

    conn.exec(
        "IF OBJECT_ID(N'dbo._schema_migrations', N'U') IS NULL \
         CREATE TABLE dbo._schema_migrations ( \
             version INT NOT NULL CONSTRAINT PK__schema_migrations PRIMARY KEY, \
             name NVARCHAR(200) NOT NULL, \
             checksum_sha256 NVARCHAR(64) NOT NULL, \
             applied_at DATETIME2(3) NOT NULL CONSTRAINT DF__schema_migrations_applied_at DEFAULT SYSUTCDATETIME() \
         );",
        vec![],
    )
    .await
    .context("failed to ensure dbo._schema_migrations table")?;

    let rows = conn
        .query(
            "SELECT version, checksum_sha256 FROM dbo._schema_migrations ORDER BY version ASC;",
            vec![],
        )
        .await?;

    let mut applied = HashMap::new();
    for row in rows {
        let v = col_i32(&row, 0)?;
        let c = col_str(&row, 1)?;
        applied.insert(v, c);
    }

    let mut newly_applied = 0usize;
    for m in MIGRATIONS {
        let checksum = sha256_hex(m.sql);
        if let Some(existing_checksum) = applied.get(&m.version) {
            if existing_checksum != &checksum {
                return Err(anyhow!(
                    "migration {} ({}) checksum mismatch: db={}, embedded={}",
                    m.version,
                    m.name,
                    existing_checksum,
                    checksum
                ));
            }
            continue;
        }

        info!(
            version = m.version,
            name = m.name,
            "applying T-SQL migration"
        );
        conn.begin_tx().await?;
        let apply_res: Result<()> = async {
            conn.exec(m.sql, vec![]).await?;
            conn.exec(
                "INSERT INTO dbo._schema_migrations (version, name, checksum_sha256) \
                 VALUES (@version, @name, @checksum);",
                vec![
                    p_i32("@version", m.version),
                    p_str("@name", m.name),
                    p_str("@checksum", checksum),
                ],
            )
            .await?;
            Ok(())
        }
        .await;

        match apply_res {
            Ok(()) => {
                conn.commit_tx().await?;
                newly_applied += 1;
            }
            Err(err) => {
                let _ = conn.rollback_tx().await;
                return Err(err).with_context(|| {
                    format!("failed applying migration {} ({})", m.version, m.name)
                });
            }
        }
    }

    info!(
        newly_applied,
        total = MIGRATIONS.len(),
        "database migrations up to date"
    );
    Ok(newly_applied)
}

fn sha256_hex(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    hex::encode(hasher.finalize())
}
