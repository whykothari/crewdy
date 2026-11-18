fn main() {
    // Crewdy reads the Supabase project at build time. A change must rebuild the app.
    println!("cargo:rerun-if-env-changed=CREWDY_SUPABASE_URL");
    println!("cargo:rerun-if-env-changed=CREWDY_SUPABASE_ANON_KEY");
    tauri_build::build();
}
