use clap::{Arg, ArgAction, Command};
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};

const EGO_APP_PATH: &str = "/Applications/ego lite.app";
const COOL_LAUNCHER_PATH: &str = "/Applications/ego lite (Cool).app";
const BUNDLE_ID: &str = "com.citrolabs.ego.lite";

const DISPOSABLE_TARGETS: &[(&str, &str)] = &[
    ("OptGuideOnDeviceModel", "On-device Chrome optimization CPU LLM (~2.7 GB)"),
    ("OptGuidePredictionModels", "On-device optimization prediction models"),
    ("OptGuideOnDeviceClassifierModel", "On-device optimization classifier model"),
    ("OptimizationHints", "Optimization hints cache"),
    ("OptimizationGuideModelsManifest", "Optimization guide model manifest"),
    ("OnDeviceHeadSuggestModel", "Offline head-suggest ML model"),
    ("screen_ai", "On-device ScreenAI model"),
    ("WasmTtsEngine", "Offline TTS WASM bundle"),
    ("BrowserMetrics", "Telemetry metrics snapshots"),
    ("BrowserMetrics-spare.pma", "Telemetry spare memory file"),
    ("DeferredBrowserMetrics", "Deferred telemetry buffers"),
    ("Crashpad/completed", "Old Crashpad minidump files"),
    ("CrashpadMetrics.pma", "Crashpad metrics buffer"),
    ("CrashpadMetrics-active.pma", "Crashpad active metrics buffer"),
    ("component_crx_cache", "Cached compressed component CRX installers"),
    ("GraphiteDawnCache", "Unused Skia Graphite Dawn cache"),
    ("ShaderCache", "ANGLE shader cache"),
    ("Profile 1/DawnGraphiteCache", "Unused Profile Dawn Graphite cache"),
    ("Profile 1/DawnWebGPUCache", "Unused Profile Dawn WebGPU cache"),
];

const ENABLED_FEATURES: &str =
    "BatterySaverModeAlignWakeUps,QuickIntensiveWakeUpThrottlingAfterLoading,WasmTtsEngineAutoInstallDisabled";
const DISABLED_FEATURES: &str = "OptimizationGuideOnDeviceModel,OptimizationGuideModelDownloading,OptimizationGuideModelExecution,OptimizationHintsFetching,OptimizationTargetPrediction,OnDeviceModelFetchPerformanceClassEveryStartup,MediaRouter,DialMediaRouteProvider,CastMediaRouteProvider,ScreenAIMainContentExtractionEnabled,ScreenAIOCREnabled,AXTreeFixing,MainNodeAnnotations,PdfSearchifySave,OmniboxOnDeviceHeadProviderNonIncognito,OmniboxOnDeviceHeadProviderIncognito,OmniboxOnDeviceTailModel,Fledge,BiddingAndAuctionServices,AttributionReporting";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BloatEntry {
    relative_path: String,
    reason: String,
    bytes: u64,
    mb: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProcessStat {
    pid: u32,
    cpu_percent: f64,
    rss_mb: f64,
    cpu_time: String,
    role: String,
    #[serde(skip_serializing)]
    has_tuned_flags: bool,
}

#[derive(Debug, Clone)]
struct LaunchConfig {
    gpu: String,
    js_heap_mb: String,
    raster_threads: String,
    throttled_hz: String,
    reduced_motion: bool,
    restore_last_session: bool,
    keep_if_tuned: bool,
}

fn cli() -> Command {
    Command::new("ego-boost")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Thermal, fan-noise & power optimizer for /Applications/ego lite.app")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("audit")
                .about("Inspect ego lite CPU, wakeups, RAM, power settings, and bloat"),
        )
        .subcommand(
            Command::new("clean")
                .about("Remove disposable ML models, metrics, and Dawn caches (keeps Profile 1 user data)")
                .arg(
                    Arg::new("apply")
                        .long("apply")
                        .action(ArgAction::SetTrue)
                        .help("Actually delete disposable bloat (defaults to dry-run)"),
                ),
        )
        .subcommand(
            Command::new("tune")
                .about("Persist Energy Saver (AC + battery), wakeup throttling, and telemetry/preload off")
                .arg(
                    Arg::new("apply")
                        .long("apply")
                        .action(ArgAction::SetTrue)
                        .help("Write tuned settings to Local State, Profile 1/Preferences, and defaults"),
                ),
        )
        .subcommand(
            Command::new("launch")
                .about("Quit cleanly, apply clean+tune, and relaunch ego lite with low-fan flags")
                .arg(
                    Arg::new("gpu")
                        .long("gpu")
                        .default_value("gl")
                        .value_parser(["gl", "metal", "swiftshader", "off"])
                        .help("GPU backend ('gl' keeps GPU rasterization on Intel Iris Pro; 'off' disables GPU)"),
                )
                .arg(
                    Arg::new("js-heap-mb")
                        .long("js-heap-mb")
                        .default_value("1024")
                        .help("V8 max-old-space-size per renderer in MB"),
                )
                .arg(
                    Arg::new("raster-threads")
                        .long("raster-threads")
                        .default_value("2")
                        .help("Number of compositor raster threads per renderer"),
                )
                .arg(
                    Arg::new("throttled-hz")
                        .long("throttled-hz")
                        .default_value("15")
                        .help("Frame rate cap (Hz) when renderers are throttled (does not cap foreground 60 fps)"),
                )
                .arg(
                    Arg::new("force-reduced-motion")
                        .long("force-reduced-motion")
                        .action(ArgAction::SetTrue)
                        .help("Force prefers-reduced-motion: reduce (strict old Cool mode; sites drop animations and feel less like Brave)"),
                )
                .arg(
                    Arg::new("restore")
                        .long("restore")
                        .action(ArgAction::SetTrue)
                        .help("Pass --restore-last-session when relaunching"),
                )
                .arg(
                    Arg::new("keep-if-tuned")
                        .long("keep-if-tuned")
                        .action(ArgAction::SetTrue)
                        .help("Focus running ego lite without restarting if cooled flags are already active"),
                ),
        )
        .subcommand(
            Command::new("install-launcher")
                .about("Create /Applications/ego lite (Cool).app Dock/Spotlight launcher (preserves original signature)"),
        )
        .subcommand(
            Command::new("nodejs")
                .about("Run ego lite's ego-browser nodejs using the Rust-accelerated local SDK")
                .arg(Arg::new("eval").short('e').long("eval").value_name("SCRIPT"))
                .arg(Arg::new("sdk-path").long("sdk-path").value_name("PATH")),
        )
}

fn main() -> anyhow::Result<()> {
    let matches = cli().get_matches();
    match matches.subcommand() {
        Some(("audit", _)) => cmd_audit(),
        Some(("clean", sub)) => cmd_clean(sub.get_flag("apply")),
        Some(("tune", sub)) => cmd_tune(sub.get_flag("apply")),
        Some(("launch", sub)) => {
            let cfg = LaunchConfig {
                gpu: sub.get_one::<String>("gpu").unwrap().clone(),
                js_heap_mb: sub.get_one::<String>("js-heap-mb").unwrap().clone(),
                raster_threads: sub.get_one::<String>("raster-threads").unwrap().clone(),
                throttled_hz: sub.get_one::<String>("throttled-hz").unwrap().clone(),
                reduced_motion: sub.get_flag("force-reduced-motion"),
                restore_last_session: sub.get_flag("restore"),
                keep_if_tuned: sub.get_flag("keep-if-tuned"),
            };
            cmd_launch(&cfg)
        }
        Some(("install-launcher", _)) => cmd_install_launcher(),
        Some(("nodejs", sub)) => {
            let eval = sub.get_one::<String>("eval").cloned();
            let sdk = sub.get_one::<String>("sdk-path").map(PathBuf::from);
            cmd_nodejs(eval, sdk)
        }
        _ => unreachable!(),
    }
}

fn ego_support_dir() -> anyhow::Result<PathBuf> {
    let data = dirs::data_dir().ok_or_else(|| anyhow::anyhow!("Cannot locate Application Support"))?;
    Ok(data.join("Citro Labs").join("ego lite"))
}

fn cmd_audit() -> anyhow::Result<()> {
    let support = ego_support_dir()?;
    let app_exists = Path::new(EGO_APP_PATH).exists();
    let app_version = read_plist_version();
    let processes = inspect_ego_processes();
    let total_cpu: f64 = processes.iter().map(|p| p.cpu_percent).sum();
    let total_rss_mb: f64 = processes.iter().map(|p| p.rss_mb).sum();
    let bloat = collect_bloat(&support);
    let total_bloat_mb: f64 = bloat.iter().map(|b| b.mb).sum();
    let profile1_mb = dir_size(&support.join("Profile 1")) as f64 / (1024.0 * 1024.0);

    let local_state = read_json_file(&support.join("Local State"));
    let prefs = read_json_file(&support.join("Profile 1/Preferences"));

    let sdk_path = find_accelerated_sdk().ok();
    let addon_path = sdk_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.join("ego_native.node"))
        .filter(|p| p.is_file());
    let wasm_path = sdk_path
        .as_ref()
        .and_then(|p| p.parent())
        .map(|d| d.join("ego_accel.wasm"))
        .filter(|p| p.is_file());

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "appPath": EGO_APP_PATH,
            "appInstalled": app_exists,
            "appVersion": app_version,
            "coolLauncherInstalled": Path::new(COOL_LAUNCHER_PATH).exists(),
            "runningProcesses": processes.len(),
            "totalCpuPercent": (total_cpu * 10.0).round() / 10.0,
            "totalRssMb": total_rss_mb.round(),
            "processes": processes,
            "thermalConfig": {
                "batterySaverState": local_state.pointer("/performance_tuning/battery_saver_mode/state"),
                "memorySaverState": local_state.pointer("/performance_tuning/high_efficiency_mode/state"),
                "memorySaverAggressiveness": local_state.pointer("/performance_tuning/high_efficiency_mode/aggressiveness"),
                "breadcrumbsEnabled": local_state.pointer("/breadcrumbs/enabled"),
                "networkPredictionOptions": prefs.pointer("/net/network_prediction_options"),
                "enhancedSafeBrowsing": prefs.pointer("/safebrowsing/enhanced"),
                "backgroundModeEnabled": prefs.pointer("/background_mode/enabled"),
            },
            "profile1Mb": (profile1_mb * 10.0).round() / 10.0,
            "disposableBloatMb": (total_bloat_mb * 10.0).round() / 10.0,
            "disposableEntries": bloat,
            "acceleratedSdk": sdk_path,
            "nativeRustAddon": addon_path,
            "rustWasmAccelerator": wasm_path,
        }))?
    );
    Ok(())
}

fn cmd_clean(apply: bool) -> anyhow::Result<()> {
    let support = ego_support_dir()?;
    let result = clean_support_dir(&support, apply)?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

fn clean_support_dir(support: &Path, apply: bool) -> anyhow::Result<Value> {
    let bloat = collect_bloat(support);
    let mut reclaimed_bytes = 0u64;
    let mut actions = Vec::new();

    for entry in &bloat {
        let target = support.join(&entry.relative_path);
        if apply {
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            } else if target.is_file() {
                fs::remove_file(&target)?;
            }
            reclaimed_bytes += entry.bytes;
        }
        actions.push(json!({
            "path": target,
            "mb": entry.mb,
            "reason": entry.reason,
            "deleted": apply,
        }));
    }

    Ok(json!({
        "mode": if apply { "applied" } else { "dry-run (pass --apply to delete)" },
        "reclaimableMb": ((bloat.iter().map(|b| b.bytes).sum::<u64>() as f64) / (1024.0 * 1024.0) * 10.0).round() / 10.0,
        "reclaimedMb": ((reclaimed_bytes as f64) / (1024.0 * 1024.0) * 10.0).round() / 10.0,
        "protectedUserData": support.join("Profile 1"),
        "entries": actions,
    }))
}

fn cmd_tune(apply: bool) -> anyhow::Result<()> {
    let support = ego_support_dir()?;
    let running = !inspect_ego_processes().is_empty();
    let report = apply_persistent_tuning(&support, apply, true)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mode": if apply { "applied" } else { "dry-run (pass --apply to write)" },
            "warning": if apply && running {
                Some("ego lite is currently running and may overwrite Local State/Preferences on exit; use `ego-boost launch` so tuning is applied while stopped.")
            } else {
                None
            },
            "changes": report,
        }))?
    );
    Ok(())
}

fn apply_persistent_tuning(
    support: &Path,
    apply: bool,
    write_mac_defaults: bool,
) -> anyhow::Result<Value> {
    let local_state_path = support.join("Local State");
    let prefs_path = support.join("Profile 1/Preferences");

    let mut local_state_updated = false;
    if local_state_path.is_file() {
        let mut root: Value = serde_json::from_str(&fs::read_to_string(&local_state_path)?)?;
        tune_local_state_json(&mut root);
        if apply {
            fs::write(&local_state_path, serde_json::to_string(&root)?)?;
        }
        local_state_updated = true;
    }

    let mut prefs_updated = false;
    if prefs_path.is_file() {
        let mut root: Value = serde_json::from_str(&fs::read_to_string(&prefs_path)?)?;
        tune_preferences_json(&mut root);
        if apply {
            fs::write(&prefs_path, serde_json::to_string(&root)?)?;
        }
        prefs_updated = true;
    }

    let mut defaults_applied = Vec::new();
    if write_mac_defaults {
        let int_policies = [
            ("BatterySaverModeAvailability", "2"),
            ("NetworkPredictionOptions", "2"),
            ("SafeBrowsingProtectionLevel", "1"),
            ("GenAILocalFoundationalModelSettings", "1"),
            ("MemorySaverModeSavings", "2"),
            ("AIModeSettings", "1"),
            ("HistorySearchSettings", "2"),
        ];
        let bool_policies = [
            ("MetricsReportingEnabled", "false"),
            ("DomainReliabilityAllowed", "false"),
            ("IntensiveWakeUpThrottlingEnabled", "true"),
            ("HighEfficiencyModeEnabled", "true"),
            ("BuiltInAIAPIsEnabled", "false"),
            ("PromotionsEnabled", "false"),
            ("FeedbackSurveysEnabled", "false"),
            ("UserFeedbackAllowed", "false"),
            ("BrowserNetworkTimeQueriesEnabled", "false"),
        ];
        for (key, val) in int_policies {
            if apply {
                let _ = ProcessCommand::new("defaults")
                    .args(["write", BUNDLE_ID, key, "-int", val])
                    .status();
            }
            defaults_applied.push(json!({ "key": key, "type": "int", "value": val }));
        }
        for (key, val) in bool_policies {
            if apply {
                let _ = ProcessCommand::new("defaults")
                    .args(["write", BUNDLE_ID, key, "-bool", val])
                    .status();
            }
            defaults_applied.push(json!({ "key": key, "type": "bool", "value": val }));
        }
    }

    Ok(json!({
        "localStatePath": local_state_path,
        "localStateUpdated": local_state_updated,
        "preferencesPath": prefs_path,
        "preferencesUpdated": prefs_updated,
        "settings": {
            "batterySaverMode": "always_on (state=2, active on AC and battery)",
            "memorySaverMode": "aggressive (state=2, aggressiveness=2)",
            "breadcrumbsEnabled": false,
            "networkPredictionOptions": "disabled (2)",
            "enhancedSafeBrowsing": false,
            "backgroundModeEnabled": false,
        },
        "macDefaultsPolicies": defaults_applied,
    }))
}

fn ensure_object_mut<'a>(root: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    let obj = root.as_object_mut().unwrap();
    if !obj.get(key).map(|v| v.is_object()).unwrap_or(false) {
        obj.insert(key.to_string(), Value::Object(Map::new()));
    }
    obj.get_mut(key).unwrap().as_object_mut().unwrap()
}

fn tune_local_state_json(root: &mut Value) {
    let perf = ensure_object_mut(root, "performance_tuning");
    perf.insert("battery_saver_mode".into(), json!({ "state": 2 }));
    perf.insert(
        "high_efficiency_mode".into(),
        json!({ "aggressiveness": 2, "state": 2 }),
    );

    let breadcrumbs = ensure_object_mut(root, "breadcrumbs");
    breadcrumbs.insert("enabled".into(), Value::Bool(false));

    let bg = ensure_object_mut(root, "background_mode");
    bg.insert("enabled".into(), Value::Bool(false));
}

fn tune_preferences_json(root: &mut Value) {
    let net = ensure_object_mut(root, "net");
    net.insert("network_prediction_options".into(), json!(2));

    let sb = ensure_object_mut(root, "safebrowsing");
    sb.insert("enhanced".into(), Value::Bool(false));
    sb.insert("scout_reporting_enabled".into(), Value::Bool(false));

    let bg = ensure_object_mut(root, "background_mode");
    bg.insert("enabled".into(), Value::Bool(false));
}

fn build_launch_args(cfg: &LaunchConfig) -> Vec<String> {
    let mut flags = Vec::new();
    match cfg.gpu.as_str() {
        "off" => {
            flags.push("--disable-gpu".into());
        }
        "swiftshader" => {
            flags.push("--use-gl=angle".into());
            flags.push("--use-angle=swiftshader".into());
            flags.push("--enable-unsafe-swiftshader".into());
        }
        "metal" => {
            flags.push("--use-gl=angle".into());
            flags.push("--use-angle=metal".into());
        }
        _ => {
            // Keep GPU rasterization and zero-copy active on Intel Iris Pro (gl/ANGLE),
            // while disabling slow MSAA and Graphite GPU workarounds that heat Haswell CPUs.
            // Smooth scrolling and normal site animations stay ON: measured foreground rAF
            // is 60 fps across profiles, and forcing reduced motion is what made the old
            // strict profile feel unlike Brave.
            flags.push("--use-gl=angle".into());
            flags.push("--use-angle=gl".into());
            flags.push("--gpu-rasterization-msaa-sample-count=0".into());
            flags.push("--disable-skia-graphite".into());
        }
    }

    flags.push(format!("--num-raster-threads={}", cfg.raster_threads));
    flags.push(format!(
        "--render-throttled-frame-interval-hz={}",
        cfg.throttled_hz
    ));
    flags.push("--disable-stack-profiler".into());
    flags.push("--process-per-site".into());
    if cfg.reduced_motion {
        flags.push("--force-prefers-reduced-motion".into());
    }
    flags.push(format!("--enable-features={ENABLED_FEATURES}"));
    flags.push(format!("--disable-features={DISABLED_FEATURES}"));
    // Keep V8 TurboFan enabled; empirically --battery-saver-mode/--efficiency-mode in V8
    // increased CPU from 21.8% to 32-38% on active tabs by deferring JIT compilation.
    flags.push(format!(
        "--js-flags=--max-old-space-size={}",
        cfg.js_heap_mb
    ));
    if cfg.restore_last_session {
        flags.push("--restore-last-session".into());
    }
    flags
}

fn stop_ego_gracefully() -> bool {
    let procs = inspect_ego_processes();
    if procs.is_empty() {
        return false;
    }

    // Send SIGTERM directly to the main browser process(es) so SQLite DBs and sessions flush
    // without triggering a macOS AppleEvents/Automation permission prompt.
    let _ = ProcessCommand::new("pkill")
        .args(["-TERM", "-x", "ego lite"])
        .status();

    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if inspect_ego_processes().is_empty() {
            return true;
        }
    }

    let _ = ProcessCommand::new("pkill")
        .args(["-KILL", "-x", "ego lite"])
        .status();
    std::thread::sleep(std::time::Duration::from_millis(400));
    true
}

fn has_current_tuned_flags(args: &str) -> bool {
    args.contains("--render-throttled-frame-interval-hz=") && args.contains("--num-raster-threads=2")
}

fn has_active_tuned_browser(procs: &[ProcessStat]) -> bool {
    procs
        .iter()
        .any(|p| p.role == "browser" && p.has_tuned_flags)
}

fn cmd_launch(cfg: &LaunchConfig) -> anyhow::Result<()> {
    if !Path::new(EGO_APP_PATH).exists() {
        anyhow::bail!("{EGO_APP_PATH} is not installed");
    }

    let running = inspect_ego_processes();
    if cfg.keep_if_tuned && has_active_tuned_browser(&running) {
        let status = ProcessCommand::new("open")
            .args(["-a", EGO_APP_PATH])
            .status()?;
        if !status.success() {
            anyhow::bail!("Failed to focus {EGO_APP_PATH}");
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "launched": EGO_APP_PATH,
                "focusedRunningInstance": true,
                "restartedRunningInstance": false,
            }))?
        );
        return Ok(());
    }

    let was_running = stop_ego_gracefully();
    let support = ego_support_dir()?;
    let cleaned = clean_support_dir(&support, true)?;
    let tuned = apply_persistent_tuning(&support, true, true)?;

    let flags = build_launch_args(cfg);
    let mut open_args = vec!["-a".to_string(), EGO_APP_PATH.to_string(), "--args".to_string()];
    open_args.extend(flags.clone());

    let status = ProcessCommand::new("open").args(&open_args).status()?;
    if !status.success() {
        anyhow::bail!("Failed to launch {EGO_APP_PATH}");
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "launched": EGO_APP_PATH,
            "restartedRunningInstance": was_running,
            "gpu": cfg.gpu,
            "rasterThreads": cfg.raster_threads,
            "throttledHz": cfg.throttled_hz,
            "jsHeapLimitMb": cfg.js_heap_mb,
            "flags": flags,
            "reclaimedMb": cleaned.get("reclaimedMb"),
            "tuned": tuned.get("settings"),
        }))?
    );
    Ok(())
}

fn cmd_install_launcher() -> anyhow::Result<()> {
    if !Path::new(EGO_APP_PATH).exists() {
        anyhow::bail!("{EGO_APP_PATH} is not installed");
    }

    let contents = Path::new(COOL_LAUNCHER_PATH).join("Contents");
    let macos_dir = contents.join("MacOS");
    let res_dir = contents.join("Resources");
    fs::create_dir_all(&macos_dir)?;
    fs::create_dir_all(&res_dir)?;

    let icon_src = Path::new(EGO_APP_PATH).join("Contents/Resources/app.icns");
    if icon_src.is_file() {
        fs::copy(&icon_src, res_dir.join("app.icns"))?;
    }

    let info_plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDisplayName</key>
  <string>ego lite (Cool)</string>
  <key>CFBundleExecutable</key>
  <string>ego-lite-cool</string>
  <key>CFBundleIconFile</key>
  <string>app.icns</string>
  <key>CFBundleIdentifier</key>
  <string>com.citrolabs.ego.lite.cool-launcher</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>ego lite (Cool)</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>1.0.0</string>
  <key>LSMinimumSystemVersion</key>
  <string>12.0</string>
</dict>
</plist>
"#;
    fs::write(contents.join("Info.plist"), info_plist)?;

    let default_cfg = LaunchConfig {
        gpu: "gl".into(),
        js_heap_mb: "1024".into(),
        raster_threads: "2".into(),
        throttled_hz: "15".into(),
        reduced_motion: false,
        restore_last_session: true,
        keep_if_tuned: true,
    };
    let flags_joined = build_launch_args(&default_cfg)
        .into_iter()
        .map(|f| format!("'{}'", f.replace('\'', "'\\''")))
        .collect::<Vec<_>>()
        .join(" ");

    let script = format!(
        r#"#!/usr/bin/env bash
set -euo pipefail

if [ -x "$HOME/.local/bin/ego-boost" ]; then
  exec "$HOME/.local/bin/ego-boost" launch --keep-if-tuned --restore >/dev/null
fi

exec open -a "/Applications/ego lite.app" --args {flags_joined}
"#
    );
    let exec_path = macos_dir.join("ego-lite-cool");
    fs::write(&exec_path, script)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&exec_path)?.permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&exec_path, perms)?;
    }

    let _ = ProcessCommand::new("codesign")
        .args(["--force", "--deep", "--sign", "-", COOL_LAUNCHER_PATH])
        .status();

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "installedLauncher": COOL_LAUNCHER_PATH,
            "preservesOriginalAppSignature": EGO_APP_PATH,
        }))?
    );
    Ok(())
}

fn cmd_nodejs(eval: Option<String>, explicit_sdk: Option<PathBuf>) -> anyhow::Result<()> {
    let cli_bin = find_ego_browser_cli()?;
    let sdk = match explicit_sdk {
        Some(p) => p,
        None => find_accelerated_sdk()?,
    };

    let mut cmd = ProcessCommand::new(cli_bin);
    cmd.arg("nodejs").arg("--sdk-path").arg(&sdk);
    if let Some(code) = eval {
        cmd.arg("-e").arg(code);
        cmd.stdin(Stdio::inherit());
    } else {
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf)?;
        cmd.stdin(Stdio::piped());
        cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
        let mut child = cmd.spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            stdin.write_all(buf.as_bytes())?;
        }
        let status = child.wait()?;
        std::process::exit(status.code().unwrap_or(1));
    }

    let status = cmd.status()?;
    std::process::exit(status.code().unwrap_or(1));
}

fn find_ego_browser_cli() -> anyhow::Result<PathBuf> {
    if let Some(home) = dirs::home_dir() {
        let local = home.join(".local/bin/ego-browser");
        if local.exists() {
            return Ok(local);
        }
    }
    let bundled = Path::new(EGO_APP_PATH)
        .join("Contents/Frameworks/ego Framework.framework/Versions/Current/Helpers/ego-browser");
    if bundled.exists() {
        return Ok(bundled);
    }
    anyhow::bail!("Could not find ego-browser CLI from /Applications/ego lite.app")
}

fn find_accelerated_sdk() -> anyhow::Result<PathBuf> {
    if let Ok(cwd) = std::env::current_dir() {
        for cand in [
            cwd.join("package/ego-browser/dist/out/index.js"),
            cwd.join("../package/ego-browser/dist/out/index.js"),
        ] {
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe;
        for _ in 0..6 {
            if !cur.pop() {
                break;
            }
            let cand = cur.join("package/ego-browser/dist/out/index.js");
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    anyhow::bail!("Could not find package/ego-browser/dist/out/index.js")
}

fn read_json_file(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

fn collect_bloat(support_dir: &Path) -> Vec<BloatEntry> {
    let mut entries = Vec::new();
    for (rel, reason) in DISPOSABLE_TARGETS {
        let full = support_dir.join(rel);
        if !full.exists() {
            continue;
        }
        let bytes = dir_size(&full);
        if bytes == 0 {
            continue;
        }
        entries.push(BloatEntry {
            relative_path: (*rel).to_string(),
            reason: (*reason).to_string(),
            bytes,
            mb: ((bytes as f64) / (1024.0 * 1024.0) * 10.0).round() / 10.0,
        });
    }
    entries.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    entries
}

fn dir_size(path: &Path) -> u64 {
    if path.is_file() {
        return path.metadata().map(|m| m.len()).unwrap_or(0);
    }
    if !path.is_dir() {
        return 0;
    }
    let mut total = 0u64;
    if let Ok(rd) = fs::read_dir(path) {
        for entry in rd.flatten() {
            total += dir_size(&entry.path());
        }
    }
    total
}

fn read_plist_version() -> Option<String> {
    let out = ProcessCommand::new("defaults")
        .args([
            "read",
            "/Applications/ego lite.app/Contents/Info.plist",
            "CFBundleShortVersionString",
        ])
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

fn inspect_ego_processes() -> Vec<ProcessStat> {
    let Ok(out) = ProcessCommand::new("ps")
        .args(["-Ao", "pid=,rss=,%cpu=,time=,args="])
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut stats = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.contains("/Applications/ego lite.app/") {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(pid_s) = parts.next() else { continue };
        let Some(rss_s) = parts.next() else { continue };
        let Some(cpu_s) = parts.next() else { continue };
        let Some(time_s) = parts.next() else { continue };
        let rest: Vec<&str> = parts.collect();
        let args = rest.join(" ");

        let Ok(pid) = pid_s.parse::<u32>() else { continue };
        let Ok(rss_kb) = rss_s.parse::<u64>() else { continue };
        let cpu_percent = cpu_s.parse::<f64>().unwrap_or(0.0);

        let role = if args.contains("--type=gpu-process") {
            "gpu"
        } else if args.contains("--type=renderer") {
            "renderer"
        } else if args.contains("--type=utility") {
            "utility"
        } else if args.contains("chrome_crashpad_handler") {
            "crashpad"
        } else {
            "browser"
        };

        stats.push(ProcessStat {
            pid,
            cpu_percent,
            rss_mb: ((rss_kb as f64) / 1024.0 * 10.0).round() / 10.0,
            cpu_time: time_s.to_string(),
            role: role.to_string(),
            has_tuned_flags: has_current_tuned_flags(&args),
        });
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_gl_launch_is_hybrid_brave_like_with_low_fan_flags() {
        let cfg = LaunchConfig {
            gpu: "gl".into(),
            js_heap_mb: "1024".into(),
            raster_threads: "2".into(),
            throttled_hz: "15".into(),
            reduced_motion: false,
            restore_last_session: false,
            keep_if_tuned: false,
        };
        let args = build_launch_args(&cfg);
        assert!(args.contains(&"--use-angle=gl".to_string()));
        assert!(args.contains(&"--num-raster-threads=2".to_string()));
        assert!(args.contains(&"--gpu-rasterization-msaa-sample-count=0".to_string()));
        assert!(args.contains(&"--render-throttled-frame-interval-hz=15".to_string()));
        assert!(args.contains(&"--disable-stack-profiler".to_string()));
        assert!(args.contains(&"--js-flags=--max-old-space-size=1024".to_string()));
        assert!(!args.contains(&"--force-prefers-reduced-motion".to_string()));
        assert!(!args.contains(&"--disable-smooth-scrolling".to_string()));
        assert!(args
            .iter()
            .any(|a| a.starts_with("--enable-features=") && a.contains("WasmTtsEngineAutoInstallDisabled")));
        assert!(args.iter().any(|a| {
            a.starts_with("--disable-features=")
                && a.contains("ScreenAIMainContentExtractionEnabled")
                && a.contains("AttributionReporting")
                && a.contains("Fledge")
        }));
        assert!(!args.contains(&"--disable-gpu-rasterization".to_string()));
        assert!(!args.contains(&"--disable-zero-copy".to_string()));
    }

    #[test]
    fn strict_reduced_motion_mode_remains_available_as_opt_in() {
        let cfg = LaunchConfig {
            gpu: "gl".into(),
            js_heap_mb: "1024".into(),
            raster_threads: "2".into(),
            throttled_hz: "15".into(),
            reduced_motion: true,
            restore_last_session: false,
            keep_if_tuned: false,
        };
        let args = build_launch_args(&cfg);
        assert!(args.contains(&"--force-prefers-reduced-motion".to_string()));
    }

    #[test]
    fn current_tuned_flags_require_hybrid_raster_threads() {
        assert!(has_current_tuned_flags(
            "--render-throttled-frame-interval-hz=15 --num-raster-threads=2"
        ));
        assert!(!has_current_tuned_flags(
            "--render-throttled-frame-interval-hz=15 --num-raster-threads=1"
        ));
        assert!(!has_current_tuned_flags("--num-raster-threads=2"));
        assert!(!has_current_tuned_flags(""));
    }

    #[test]
    fn off_gpu_mode_disables_gpu() {
        let cfg = LaunchConfig {
            gpu: "off".into(),
            js_heap_mb: "1024".into(),
            raster_threads: "2".into(),
            throttled_hz: "15".into(),
            reduced_motion: false,
            restore_last_session: true,
            keep_if_tuned: false,
        };
        let args = build_launch_args(&cfg);
        assert!(args.contains(&"--disable-gpu".to_string()));
        assert!(args.contains(&"--restore-last-session".to_string()));
        assert!(!args.contains(&"--force-prefers-reduced-motion".to_string()));
        assert!(!args.contains(&"--use-angle=gl".to_string()));
    }

    #[test]
    fn active_tuned_browser_detection_ignores_untuned_or_helpers() {
        let untuned = vec![ProcessStat {
            pid: 1,
            cpu_percent: 1.0,
            rss_mb: 100.0,
            cpu_time: "0:01.0".into(),
            role: "browser".into(),
            has_tuned_flags: false,
        }];
        assert!(!has_active_tuned_browser(&untuned));

        let tuned_helper_only = vec![ProcessStat {
            pid: 2,
            cpu_percent: 1.0,
            rss_mb: 100.0,
            cpu_time: "0:01.0".into(),
            role: "gpu".into(),
            has_tuned_flags: true,
        }];
        assert!(!has_active_tuned_browser(&tuned_helper_only));

        let tuned_browser = vec![ProcessStat {
            pid: 3,
            cpu_percent: 1.0,
            rss_mb: 100.0,
            cpu_time: "0:01.0".into(),
            role: "browser".into(),
            has_tuned_flags: true,
        }];
        assert!(has_active_tuned_browser(&tuned_browser));
    }

    #[test]
    fn tune_json_preserves_existing_keys_and_enables_battery_saver() {
        let mut ls = json!({
            "profile": { "last_used": "Profile 1" },
            "performance_tuning": {
                "battery_saver_mode": { "state": 1 },
                "high_efficiency_mode": { "state": 2, "aggressiveness": 1 }
            }
        });
        tune_local_state_json(&mut ls);
        assert_eq!(ls["profile"]["last_used"], "Profile 1");
        assert_eq!(ls["performance_tuning"]["battery_saver_mode"]["state"], 2);
        assert_eq!(ls["performance_tuning"]["high_efficiency_mode"]["aggressiveness"], 2);
        assert_eq!(ls["breadcrumbs"]["enabled"], false);
        assert_eq!(ls["background_mode"]["enabled"], false);

        let mut prefs = json!({
            "net": { "network_prediction_options": 0 },
            "safebrowsing": { "enabled": true, "enhanced": true },
            "bookmark_bar": { "show_on_all_tabs": true }
        });
        tune_preferences_json(&mut prefs);
        assert_eq!(prefs["bookmark_bar"]["show_on_all_tabs"], true);
        assert_eq!(prefs["net"]["network_prediction_options"], 2);
        assert_eq!(prefs["safebrowsing"]["enabled"], true);
        assert_eq!(prefs["safebrowsing"]["enhanced"], false);
        assert_eq!(prefs["safebrowsing"]["scout_reporting_enabled"], false);
        assert_eq!(prefs["background_mode"]["enabled"], false);
    }

    #[test]
    fn clean_support_dir_removes_only_disposable_bloat() {
        let tmp = std::env::temp_dir().join(format!("ego_boost_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("OptGuideOnDeviceModel")).unwrap();
        fs::create_dir_all(tmp.join("Profile 1/DawnWebGPUCache")).unwrap();
        fs::create_dir_all(tmp.join("Profile 1")).unwrap();
        fs::write(tmp.join("OptGuideOnDeviceModel/weights.bin"), vec![1u8; 4096]).unwrap();
        fs::write(tmp.join("Profile 1/DawnWebGPUCache/cache.bin"), vec![2u8; 1024]).unwrap();
        fs::write(tmp.join("Profile 1/Cookies"), b"keep-me").unwrap();

        let dry = clean_support_dir(&tmp, false).unwrap();
        assert_eq!(dry["mode"], "dry-run (pass --apply to delete)");
        assert!(tmp.join("OptGuideOnDeviceModel").exists());
        assert!(tmp.join("Profile 1/Cookies").exists());

        let applied = clean_support_dir(&tmp, true).unwrap();
        assert_eq!(applied["mode"], "applied");
        assert!(!tmp.join("OptGuideOnDeviceModel").exists());
        assert!(!tmp.join("Profile 1/DawnWebGPUCache").exists());
        assert_eq!(fs::read(tmp.join("Profile 1/Cookies")).unwrap(), b"keep-me");

        let _ = fs::remove_dir_all(&tmp);
    }
}
