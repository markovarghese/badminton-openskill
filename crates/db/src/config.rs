use anyhow::{Context, Result, anyhow};
use mssql_tds::connection::client_context::ClientContext;
use mssql_tds::connection::tds_client::TdsClient;
use mssql_tds::connection_provider::tds_connection_provider::TdsConnectionProvider;
use mssql_tds::core::EncryptionSetting;
use std::fmt;
use std::time::{Duration, Instant};
use tracing::{info, warn};

#[derive(Clone)]
pub struct DbConfig {
    pub data_source: String,
    pub database: String,
    pub user: String,
    pub password: String,
    pub encrypt: EncryptionSetting,
    pub trust_server_certificate: bool,
    pub wake_retry_budget: Duration,
}

impl fmt::Debug for DbConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DbConfig")
            .field("data_source", &self.data_source)
            .field("database", &self.database)
            .field("user", &self.user)
            .field("password", &"[REDACTED]")
            .field("encrypt", &self.encrypt)
            .field("trust_server_certificate", &self.trust_server_certificate)
            .field("wake_retry_budget", &self.wake_retry_budget)
            .finish()
    }
}

impl DbConfig {
    /// Load DB configuration from `MSSQL_CONNECTION_STRING` or fallback `MSSQL_*` env vars.
    pub fn from_env() -> Result<Self> {
        if let Ok(conn_str) = std::env::var("MSSQL_CONNECTION_STRING")
            && !conn_str.trim().is_empty()
        {
            return Self::parse_connection_string(&conn_str);
        }

        let host = std::env::var("MSSQL_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
        let port = std::env::var("MSSQL_PORT").unwrap_or_else(|_| "1433".to_string());
        let database =
            std::env::var("MSSQL_DATABASE").unwrap_or_else(|_| "badminton_openskill".to_string());
        let user = std::env::var("MSSQL_USER").unwrap_or_else(|_| "sa".to_string());
        let password = std::env::var("MSSQL_PASSWORD")
            .context("neither MSSQL_CONNECTION_STRING nor MSSQL_PASSWORD is set")?;
        let encrypt =
            parse_encrypt(&std::env::var("MSSQL_ENCRYPT").unwrap_or_else(|_| "on".to_string()))?;
        let trust = std::env::var("MSSQL_TRUST_SERVER_CERTIFICATE")
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);

        Ok(Self {
            data_source: format!("tcp:{host},{port}"),
            database,
            user,
            password,
            encrypt,
            trust_server_certificate: trust,
            wake_retry_budget: Duration::from_secs(120),
        })
    }

    /// Parse semicolon-delimited connection strings supporting both our concise format
    /// (`tcp:host,port;database=...;user=...;password=...;encrypt=on;trust_server_certificate=true`)
    /// and standard ADO.NET / Azure SQL syntax (`Server=tcp:...,1433;Initial Catalog=...;User ID=...;Password=...;Encrypt=True;TrustServerCertificate=False;`).
    /// Quoted values (`"..."`, `'...'`, or `{...}`) preserve embedded semicolons.
    pub fn parse_connection_string(raw: &str) -> Result<Self> {
        let mut data_source: Option<String> = None;
        let mut database: Option<String> = None;
        let mut user: Option<String> = None;
        let mut password: Option<String> = None;
        let mut encrypt = EncryptionSetting::On;
        let mut trust_server_certificate = false;

        for part in split_connection_string_parts(raw) {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = unquote_conn_val(v.trim());
                match key.as_str() {
                    "server" | "data source" | "addr" | "address" => {
                        data_source = Some(normalize_data_source(&val));
                    }
                    "database" | "initial catalog" => {
                        database = Some(val);
                    }
                    "user" | "user id" | "uid" => {
                        user = Some(val);
                    }
                    "password" | "pwd" => {
                        password = Some(val);
                    }
                    "encrypt" => {
                        encrypt = parse_encrypt(&val)?;
                    }
                    "trust_server_certificate" | "trustservercertificate" => {
                        trust_server_certificate =
                            matches!(val.to_ascii_lowercase().as_str(), "true" | "1" | "yes");
                    }
                    _ => {}
                }
            } else if trimmed.starts_with("tcp:") && data_source.is_none() {
                data_source = Some(trimmed.to_string());
            }
        }

        Ok(Self {
            data_source: data_source
                .ok_or_else(|| anyhow!("missing server/data_source in connection string"))?,
            database: database.unwrap_or_else(|| "badminton_openskill".to_string()),
            user: user.ok_or_else(|| anyhow!("missing user in connection string"))?,
            password: password.ok_or_else(|| anyhow!("missing password in connection string"))?,
            encrypt,
            trust_server_certificate,
            wake_retry_budget: Duration::from_secs(120),
        })
    }

    pub fn with_database(&self, db_name: &str) -> Self {
        let mut cloned = self.clone();
        cloned.database = db_name.to_string();
        cloned
    }

    pub fn to_client_context(&self) -> ClientContext {
        let mut ctx = ClientContext::default();
        ctx.data_source = self.data_source.clone();
        ctx.database = self.database.clone();
        ctx.user_name = self.user.clone();
        ctx.password = self.password.clone();
        ctx.application_name = "badminton-openskill".to_string();
        ctx.connect_timeout = 30;
        ctx.login_timeout = Some(30);
        ctx.encryption_options.mode = self.encrypt;
        ctx.encryption_options.trust_server_certificate = self.trust_server_certificate;
        ctx
    }

    /// Open a short-lived `TdsClient` connection with exponential backoff retry for
    /// Azure SQL Serverless cold-resume errors (SQL error `40613`, transient login/network timeouts).
    pub async fn connect(&self) -> Result<TdsClient> {
        let deadline = Instant::now() + self.wake_retry_budget;
        let mut attempt = 0u32;
        let mut backoff = Duration::from_secs(2);

        loop {
            attempt += 1;
            let ctx = self.to_client_context();
            let provider = TdsConnectionProvider {};
            match provider.create_client(ctx, &self.data_source, None).await {
                Ok(client) => return Ok(client),
                Err(err) => {
                    let msg = format!("{err:?}");
                    let transient = is_transient_wake_error(&msg);
                    if !transient || Instant::now() >= deadline {
                        return Err(anyhow!(
                            "failed to connect to SQL Server ({}) after {attempt} attempt(s): {err}",
                            self.data_source
                        ));
                    }
                    warn!(
                        attempt,
                        backoff_secs = backoff.as_secs(),
                        error = %err,
                        "SQL Server unavailable / serverless resuming; retrying"
                    );
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    tokio::time::sleep(backoff.min(remaining)).await;
                    backoff = (backoff * 2).min(Duration::from_secs(15));
                }
            }
        }
    }

    /// Ensure the target database exists when running against local SQL Server (`sa`).
    /// On Azure SQL Database, the database is pre-created by Bicep, so transient serverless
    /// cold-resume errors (e.g. `40613`) retry directly against the target database instead of
    /// falling back to `master`.
    pub async fn ensure_database_exists(&self) -> Result<()> {
        if self.database.eq_ignore_ascii_case("master") {
            return Ok(());
        }
        match self.connect_once().await {
            Ok(_) => return Ok(()),
            Err(err) => {
                let msg = format!("{err:?}");
                if is_transient_wake_error(&msg) {
                    // Serverless DB is resuming or transiently unreachable: retry directly against target DB.
                    let _ = self.connect().await?;
                    return Ok(());
                }
                if !is_missing_database_error(&msg) {
                    return Err(err);
                }
            }
        }
        let master_cfg = self.with_database("master");
        let mut client = master_cfg.connect().await?;
        let escaped = self.database.replace(']', "]]");
        let literal = self.database.replace('\'', "''");
        let sql = format!("IF DB_ID(N'{literal}') IS NULL CREATE DATABASE [{escaped}];");
        client.execute(sql, ()).await?;
        client.close_query().await?;
        info!(database = %self.database, "ensured SQL Server database exists");
        Ok(())
    }

    async fn connect_once(&self) -> Result<TdsClient> {
        let mut ctx = self.to_client_context();
        // The driver otherwise sleeps 10s and retries any failed login, including "database does
        // not exist". Transient errors are retried by `connect()` instead.
        ctx.connect_retry_count = 0;
        let provider = TdsConnectionProvider {};
        provider
            .create_client(ctx, &self.data_source, None)
            .await
            .map_err(|e| anyhow!("{e}"))
    }
}

fn normalize_data_source(val: &str) -> String {
    if val.contains(':') {
        val.to_string()
    } else if val.contains(',') {
        format!("tcp:{val}")
    } else {
        format!("tcp:{val},1433")
    }
}

fn parse_encrypt(val: &str) -> Result<EncryptionSetting> {
    match val.trim().to_ascii_lowercase().as_str() {
        "strict" => Ok(EncryptionSetting::Strict),
        "on" | "true" | "yes" | "mandatory" | "required" => Ok(EncryptionSetting::On),
        "off" | "false" | "no" | "optional" | "preferoff" => Ok(EncryptionSetting::PreferOff),
        other => Err(anyhow!("invalid encrypt setting '{other}'")),
    }
}

fn split_connection_string_parts(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars().peekable();
    let mut quote: Option<char> = None;
    let mut in_braces = false;
    let mut at_value_start = false;

    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        if in_braces {
            cur.push(ch);
            if ch == '}' {
                if chars.peek() == Some(&'}') {
                    // ODBC escaped `}}` inside `{...}`
                    cur.push(chars.next().unwrap());
                } else {
                    in_braces = false;
                }
            }
            continue;
        }

        if at_value_start {
            if ch.is_whitespace() {
                cur.push(ch);
                continue;
            }
            at_value_start = false;
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    cur.push(ch);
                    continue;
                }
                '{' => {
                    in_braces = true;
                    cur.push(ch);
                    continue;
                }
                _ => {}
            }
        }

        match ch {
            ';' => {
                parts.push(std::mem::take(&mut cur));
                at_value_start = false;
            }
            '=' => {
                cur.push(ch);
                at_value_start = true;
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

fn unquote_conn_val(val: &str) -> String {
    if val.len() >= 2 {
        if (val.starts_with('"') && val.ends_with('"'))
            || (val.starts_with('\'') && val.ends_with('\''))
        {
            return val[1..val.len() - 1].to_string();
        }
        if val.starts_with('{') && val.ends_with('}') {
            return val[1..val.len() - 1].replace("}}", "}");
        }
    }
    val.to_string()
}

fn is_missing_database_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("4060") || lower.contains("cannot open database")
}

fn is_transient_wake_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("40613")
        || lower.contains("40627")
        || lower.contains("40540")
        || lower.contains("49918")
        || lower.contains("49919")
        || lower.contains("49920")
        || lower.contains("not currently available")
        || lower.contains("resuming")
        || lower.contains("operation in progress")
        || lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("connection refused")
        || lower.contains("connection reset")
        || lower.contains("connection closed")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("40197")
        || lower.contains("40501")
        || lower.contains("10928")
        || lower.contains("10929")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_and_ado_net_connection_strings() {
        let c1 = DbConfig::parse_connection_string(
            "tcp:127.0.0.1,1433;database=badminton_openskill;user=sa;password=Secret!1;encrypt=on;trust_server_certificate=true",
        )
        .unwrap();
        assert_eq!(c1.data_source, "tcp:127.0.0.1,1433");
        assert_eq!(c1.database, "badminton_openskill");
        assert_eq!(c1.user, "sa");
        assert!(c1.trust_server_certificate);

        let c2 = DbConfig::parse_connection_string(
            "Server=tcp:myserver.database.windows.net,1433;Initial Catalog=badminton;User ID=sqladmin;Password=Pass123!;Encrypt=True;TrustServerCertificate=False;",
        )
        .unwrap();
        assert_eq!(c2.data_source, "tcp:myserver.database.windows.net,1433");
        assert_eq!(c2.database, "badminton");
        assert_eq!(c2.user, "sqladmin");
        assert!(!c2.trust_server_certificate);
    }

    #[test]
    fn detects_azure_serverless_wake_errors() {
        assert!(is_transient_wake_error(
            "SQL error 40613: Database is not currently available"
        ));
        assert!(is_transient_wake_error(
            "SQL error 40627: Operation in progress"
        ));
        assert!(is_transient_wake_error("TCP login timed out"));
        assert!(is_transient_wake_error(
            "unexpected eof during TLS handshake"
        ));
        assert!(!is_transient_wake_error("Login failed for user 'sa'"));
        assert!(is_missing_database_error(
            "SQL error 4060: Cannot open database \"badminton_openskill\" requested by the login"
        ));
    }

    #[test]
    fn preserves_semicolons_in_quoted_passwords() {
        let c = DbConfig::parse_connection_string(
            "Server=tcp:db.example.com,1433;Initial Catalog=app;User ID=admin;Password=\"Ab;cd;12!\";Encrypt=Strict;",
        )
        .unwrap();
        assert_eq!(c.password, "Ab;cd;12!");
        assert_eq!(c.encrypt, EncryptionSetting::Strict);

        // ODBC brace-escaped password with `}}` and `;`
        let c_odbc = DbConfig::parse_connection_string(
            "Server=tcp:db.example.com,1433;Initial Catalog=app;User ID=admin;Password={ab}};cd};Encrypt=On;",
        )
        .unwrap();
        assert_eq!(c_odbc.password, "ab};cd");

        // Debug output must redact password
        let dbg = format!("{c:?}");
        assert!(dbg.contains("[REDACTED]"));
        assert!(!dbg.contains("Ab;cd;12!"));

        // Firewall error 40615 must NOT be treated as transient serverless wake-up
        assert!(!is_transient_wake_error(
            "SQL error 40615: Cannot open server requested by the login. Client with IP address is not allowed"
        ));
    }
}
