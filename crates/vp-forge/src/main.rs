//! `vp-forge`: generates 100% original Vector Protocol assets locally:
//! - 104-unit roster (`roster.json`), build graph (`rules.json`), AI doctrine (`doctrine.json`),
//!   and build-bar keymap (`keymap.json`)
//! - 104 procedural hard-surface PBR 3D `.glb` unit models + team/emissive maps + 10 terrain props
//! - 6-biome procedural PBR terrain diffuse/normal maps, 6-face starfield skybox, FX particles,
//!   strategic icons, and `packaging/AppIcon.png`
//! - 39 procedural 48 kHz stereo PCM16 WAV sound effects

mod audio;
mod models;
mod roster;
mod textures;

use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/generated"));

    let t0 = Instant::now();
    let units = roster::write_all(&out).unwrap_or_else(|e| {
        eprintln!("vp-forge roster error: {e}");
        std::process::exit(1);
    });
    models::generate_all(&out, &units).unwrap_or_else(|e| {
        eprintln!("vp-forge models error: {e}");
        std::process::exit(1);
    });
    textures::generate_all(&out).unwrap_or_else(|e| {
        eprintln!("vp-forge textures error: {e}");
        std::process::exit(1);
    });
    let sfx_count = audio::generate_all(&out).unwrap_or_else(|e| {
        eprintln!("vp-forge audio error: {e}");
        std::process::exit(1);
    });
    println!(
        "vp-forge: generated {} original units, {} PBR GLB models + 10 props, 6-biome textures, strategic icons, AppIcon.png, and {} stereo SFX WAVs in {:.2}s -> {}",
        units.len(),
        units.len(),
        sfx_count,
        t0.elapsed().as_secs_f64(),
        out.display()
    );
}
