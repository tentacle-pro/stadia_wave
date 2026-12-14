//! Runs the Rust application directly on the machine's native backend.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    let mut logger =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    if let Some(dirs) = directories::ProjectDirs::from("dev", "stadiawave", "companion") {
        let directory = dirs.data_dir().join("logs");
        if std::fs::create_dir_all(&directory).is_ok()
            && let Ok(file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(directory.join(format!("{}.log", uuid::Uuid::new_v4())))
        {
            logger.target(env_logger::Target::Pipe(Box::new(file)));
        }
    }
    logger.init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<wave_companion::App>()),
        platform::AppOptions {
            title: std::env::var("WAVE_COMPANION_PROFILE")
                .map(|profile| format!("Stadia Wave Companion · {profile}"))
                .unwrap_or_else(|_| "Stadia Wave Companion".to_owned()),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.stadiawave.companion".to_owned(),
            #[cfg(target_os = "macos")]
            icon: app_icon(),
            size: (1020, 520),
            ..Default::default()
        },
    )
}

#[cfg(target_os = "macos")]
fn app_icon() -> Option<std::path::PathBuf> {
    let bundled = std::env::current_exe().ok().and_then(|executable| {
        executable
            .parent()?
            .parent()
            .map(|contents| contents.join("Resources/StadiaWave.icns"))
    });
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/StadiaWave.icns");
    // Set AppKit's running icon explicitly so the Dock can display it even
    // when Launch Services has cached the icon of an earlier development build.
    bundled
        .into_iter()
        .chain([source])
        .find(|path| path.is_file())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
compile_error!(
    "Run this binary on macOS, Windows or Linux; use the TSX entry with nsh run for iOS and Android."
);
