#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod deeplink;
mod headless;
mod settings;
mod state;
mod theme;
mod ui;
mod updater;

use std::path::PathBuf;
use std::process::ExitCode;

use rsm_core::fixed_block;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();

    // CLI mode 1: --self-check (zero OS window; verifies compiled fixed attribution block + QR hash)
    if args.iter().any(|a| a == "--self-check") {
        return match fixed_block::verify_fixed_block() {
            Ok(()) => {
                println!("SELF-CHECK OK");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("SELF-CHECK FAILED: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // CLI mode 2: --render-states <out_dir> (zero OS window; renders all 17 states to 1200x760 PNGs)
    if let Some(pos) = args.iter().position(|a| a == "--render-states") {
        if let Err(e) = fixed_block::verify_fixed_block() {
            eprintln!("SELF-CHECK FAILED: {e}");
            return ExitCode::FAILURE;
        }
        let out_dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("screenshots"));
        return match headless::render_all_states_to_dir(&out_dir) {
            Ok(paths) => {
                for p in paths {
                    println!("{}", p.display());
                }
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("RENDER ERROR: {e}");
                ExitCode::FAILURE
            }
        };
    }

    // Validate optional `--uri "rsm-manager://install/<stage_id>"` deep-link before launching GUI
    if let Err(e) = deeplink::parse_cli_deep_link(&args) {
        eprintln!("INVALID DEEP-LINK URI: {e}");
        return ExitCode::FAILURE;
    }

    // Normal interactive GUI mode (pass CLI args so .rsmstage paths or deep-links open cleanly)
    let cli_args = args;
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("RSM Stage Manager")
        .with_inner_size([1080.0, 700.0])
        .with_min_inner_size([860.0, 580.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ui::APP_ICON_PNG) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    match eframe::run_native(
        "RSM Stage Manager",
        native_options,
        Box::new(move |cc| {
            theme::install_fonts_and_style(&cc.egui_ctx);
            Ok(Box::new(ui::RsmManagerApp::new_live_with_args(&cli_args)))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("GUI error: {e}");
            ExitCode::FAILURE
        }
    }
}
