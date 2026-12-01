//! `dogmate-api migrate`: applies pending migrations using Prisma's own
//! bookkeeping, so it is interchangeable with `prisma migrate deploy`:
//!
//! - history lives in `_prisma_migrations`, with the same SHA-256 checksums;
//! - the same advisory lock (72707369), so the two can never run at once;
//! - a failed migration blocks further deploys until it is resolved.
//!
//! One deliberate difference: each migration runs in a transaction. If it
//! fails, nothing is half-applied, so the row is marked rolled back and the
//! next deploy simply retries. (Prisma leaves a failed row that needs
//! `prisma migrate resolve`.) Migrations that can't run inside a transaction,
//! such as `CREATE INDEX CONCURRENTLY`, aren't supported.

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection, Row};

pub struct Migration {
    pub name: &'static str,
    pub sql: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

const PRISMA_LOCK_KEY: i64 = 72707369;

const CREATE_LEDGER: &str = r#"CREATE TABLE IF NOT EXISTS "_prisma_migrations" (
    "id"                  VARCHAR(36) PRIMARY KEY NOT NULL,
    "checksum"            VARCHAR(64) NOT NULL,
    "finished_at"         TIMESTAMPTZ,
    "migration_name"      VARCHAR(255) NOT NULL,
    "logs"                TEXT,
    "rolled_back_at"      TIMESTAMPTZ,
    "started_at"          TIMESTAMPTZ NOT NULL DEFAULT now(),
    "applied_steps_count" INTEGER NOT NULL DEFAULT 0
)"#;

fn checksum(sql: &str) -> String {
    hex::encode(Sha256::digest(sql.as_bytes()))
}

/// Random (v4) UUID, the format Prisma uses for ledger ids
fn uuid_v4() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex::encode(b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

struct Applied {
    name: String,
    checksum: String,
    finished: bool,
    rolled_back: bool,
}

pub async fn run(conn: &mut PgConnection) -> anyhow::Result<usize> {
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(PRISMA_LOCK_KEY)
        .execute(&mut *conn)
        .await
        .context("acquiring the migration lock")?;
    let result = apply_pending(conn).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(PRISMA_LOCK_KEY)
        .execute(&mut *conn)
        .await;
    result
}

async fn apply_pending(conn: &mut PgConnection) -> anyhow::Result<usize> {
    sqlx::raw_sql(CREATE_LEDGER).execute(&mut *conn).await?;

    let applied: Vec<Applied> = sqlx::query(
        r#"SELECT migration_name, checksum, finished_at IS NOT NULL AS finished,
                  rolled_back_at IS NOT NULL AS rolled_back
           FROM "_prisma_migrations" ORDER BY started_at"#,
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| Applied {
        name: r.get("migration_name"),
        checksum: r.get("checksum"),
        finished: r.get("finished"),
        rolled_back: r.get("rolled_back"),
    })
    .collect();

    // Same rule as Prisma (P3009): never build on top of a failed migration
    if let Some(failed) = applied.iter().find(|a| !a.finished && !a.rolled_back) {
        bail!(
            "migration `{}` previously failed and must be resolved first \
             (inspect _prisma_migrations, then `prisma migrate resolve`)",
            failed.name
        );
    }

    for a in applied.iter().filter(|a| a.finished && !a.rolled_back) {
        match MIGRATIONS.iter().find(|m| m.name == a.name) {
            None => {
                tracing::warn!(migration = %a.name, "applied in the database but missing from this build")
            }
            Some(m) if checksum(m.sql) != a.checksum => {
                tracing::warn!(migration = %a.name, "migration file was modified after it was applied")
            }
            Some(_) => {}
        }
    }

    let mut count = 0;
    for m in MIGRATIONS {
        if applied
            .iter()
            .any(|a| a.name == m.name && a.finished && !a.rolled_back)
        {
            continue;
        }
        let id = uuid_v4();
        sqlx::query(
            r#"INSERT INTO "_prisma_migrations" (id, checksum, migration_name, started_at, applied_steps_count)
               VALUES ($1, $2, $3, now(), 0)"#,
        )
        .bind(&id)
        .bind(checksum(m.sql))
        .bind(m.name)
        .execute(&mut *conn)
        .await?;

        let mut tx = conn.begin().await?;
        let outcome = sqlx::raw_sql(m.sql).execute(&mut *tx).await;
        match outcome {
            Ok(_) => {
                tx.commit().await?;
                sqlx::query(
                    r#"UPDATE "_prisma_migrations" SET finished_at = now(), applied_steps_count = 1 WHERE id = $1"#,
                )
                .bind(&id)
                .execute(&mut *conn)
                .await?;
                tracing::info!(migration = m.name, "Applied migration");
                count += 1;
            }
            Err(err) => {
                tx.rollback().await?;
                sqlx::query(r#"UPDATE "_prisma_migrations" SET logs = $1, rolled_back_at = now() WHERE id = $2"#)
                    .bind(err.to_string())
                    .bind(&id)
                    .execute(&mut *conn)
                    .await?;
                bail!("migration `{}` failed and was rolled back: {err}", m.name);
            }
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_embedded_in_order() {
        assert!(!MIGRATIONS.is_empty());
        let names: Vec<&str> = MIGRATIONS.iter().map(|m| m.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert!(names[0].ends_with("_init"));
    }

    #[test]
    fn uuid_format() {
        let id = uuid_v4();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
