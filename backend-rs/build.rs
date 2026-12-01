//! Embeds the SQL migrations into the binary so `dogmate-api migrate` needs
//! no files at runtime.
//!
//! Source, in order of preference:
//!   1. `$MIGRATIONS_DIR` (absolute, or relative to this crate)
//!   2. `./migrations` — where they belong once the Node backend is retired
//!   3. `../backend/prisma/migrations` — Prisma's directory (current home)

use std::{env, fs, path::PathBuf};

fn main() {
    let crate_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=MIGRATIONS_DIR");

    let dir = env::var("MIGRATIONS_DIR")
        .map(|d| crate_dir.join(d))
        .ok()
        .or_else(|| Some(crate_dir.join("migrations")).filter(|p| p.is_dir()))
        .unwrap_or_else(|| crate_dir.join("../backend/prisma/migrations"));
    let dir = dir
        .canonicalize()
        .unwrap_or_else(|e| panic!("migrations directory {} not found: {e}", dir.display()));
    println!("cargo:rerun-if-changed={}", dir.display());

    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().join("migration.sql").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    // Prisma applies migrations in lexical directory order (timestamp prefix)
    names.sort();

    let mut out = String::from("pub const MIGRATIONS: &[Migration] = &[\n");
    for name in &names {
        let file = dir.join(name).join("migration.sql");
        println!("cargo:rerun-if-changed={}", file.display());
        out.push_str(&format!(
            "    Migration {{ name: {name:?}, sql: include_str!({:?}) }},\n",
            file.display().to_string()
        ));
    }
    out.push_str("];\n");

    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("migrations.rs");
    fs::write(dest, out).unwrap();
}
