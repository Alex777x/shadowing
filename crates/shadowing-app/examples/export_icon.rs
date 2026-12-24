#[path = "../src/icon.rs"]
mod icon;

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out_path = std::env::args().nth(1).map_or_else(
        || PathBuf::from("crates/shadowing-app/assets/icon_1024.png"),
        PathBuf::from,
    );
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let rgba = icon::render_app_icon_rgba(1024);
    let png = icon::encode_rgba_png(&rgba, 1024, 1024);
    std::fs::write(&out_path, png)?;
    println!("Wrote {}", out_path.display());
    Ok(())
}
