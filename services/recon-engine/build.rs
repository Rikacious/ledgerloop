// `sqlx::migrate!()` embeds the migration files into the binary at compile time.
// Cargo doesn't know about that dependency, so without this line, adding a new
// migration file would not trigger a rebuild and the binary would silently ship
// the old set of migrations.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
