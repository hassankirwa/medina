//! `sqlx::migrate!` embeds the migrations at compile time; without this, adding a migration
//! file does not trigger a rebuild and the binary keeps the old set.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
