//! Hardware/system info probes for verbose header and GPU vendor detection (port of `allaganeye/system_info.py`).

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::ffmpeg_path::Platform;
use crate::video::probe::{run_command_with_timeout, CommandOutcome};

/// Sentinel returned by scalar `str` helpers when no probe succeeds.
pub const UNAVAILABLE: &str = "(unavailable)";
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(5);
const PS_TIMEOUT: Duration = Duration::from_secs(10);

const VENDOR_KEYWORDS: &[(&str, &[&str])] = &[
    ("nvidia", &["nvidia", "geforce", "quadro", "tesla"]),
    ("amd", &["amd ", "radeon"]),
    ("intel", &["intel"]),
];

fn run_text(cmd: &[&str], timeout: Duration) -> Option<String> {
    let (prog, rest) = cmd.split_first()?;
    let args: Vec<&OsStr> = rest.iter().copied().map(OsStr::new).collect();
    match run_command_with_timeout(OsStr::new(prog), &args, timeout) {
        CommandOutcome::Success { stdout } => Some(stdout),
        _ => None,
    }
}

/// Format CPU model list and physical/logical core counts (#435).
pub fn format_cpu_info(
    models: Option<&[String]>,
    logical: Option<usize>,
    physical: Option<usize>,
) -> String {
    let models = models.filter(|m| !m.is_empty());
    if models.is_none() && logical.is_none() {
        return UNAVAILABLE.to_string();
    }
    let model_str = match models {
        None => "(unknown CPU)".to_string(),
        Some([one]) => one.clone(),
        Some(list) if list.iter().all(|m| m == &list[0]) => format!("{} x{}", list[0], list.len()),
        Some(list) => list.join(" + "),
    };
    match (logical, physical) {
        (None, _) => model_str,
        (Some(l), Some(p)) if p != l => format!("{model_str} ({p}C/{l}T)"),
        (Some(l), _) => format!("{model_str} ({l}T)"),
    }
}

/// Parse non-empty lines from PowerShell `Select-Object -ExpandProperty` output (#860).
pub fn parse_ps_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Parse `wmic cpu get name` output (first non-empty line is the header).
pub fn parse_wmic_cpu_models(stdout: &str) -> Option<Vec<String>> {
    let lines = parse_ps_lines(stdout);
    (lines.len() >= 2).then(|| lines[1..].to_vec())
}

/// Parse numeric values from `wmic cpu get NumberOfCores` or PowerShell output, summing across sockets.
pub fn parse_wmic_physical_cores(stdout: &str) -> Option<usize> {
    let (sum, found) = stdout.lines().map(str::trim).fold((0usize, false), |(acc, ok), ln| {
        match ln.parse::<usize>() {
            Ok(n) => (acc.saturating_add(n), true),
            Err(_) => (acc, ok),
        }
    });
    found.then_some(sum)
}

/// Parse `/proc/cpuinfo` into one model name per physical socket (falling back to first `model name`).
pub fn parse_linux_cpu_models(cpuinfo: &str) -> Option<Vec<String>> {
    let mut by_socket: BTreeMap<String, String> = BTreeMap::new();
    let (mut phys, mut model, mut first_model) = (String::new(), String::new(), None::<String>);
    for raw in cpuinfo.lines().chain(std::iter::once("")) {
        if let Some(rest) = raw.strip_prefix("physical id") {
            phys = rest.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
        } else if let Some(rest) = raw.strip_prefix("model name") {
            model = rest.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
            if first_model.is_none() && !model.is_empty() {
                first_model = Some(model.clone());
            }
        } else if raw.trim().is_empty() {
            if !phys.is_empty() && !model.is_empty() {
                by_socket.entry(phys.clone()).or_insert_with(|| model.clone());
            }
            phys.clear();
            model.clear();
        }
    }
    if by_socket.is_empty() {
        return first_model.map(|m| vec![m]);
    }
    let mut keys: Vec<String> = by_socket.keys().cloned().collect();
    if keys.iter().all(|k| k.parse::<u64>().is_ok()) {
        keys.sort_by_key(|k| k.parse::<u64>().unwrap_or(0));
    }
    Some(keys.into_iter().filter_map(|k| by_socket.remove(&k)).collect())
}

/// Parse `/proc/cpuinfo` counting unique `(physical id, core id)` pairs.
pub fn parse_linux_physical_cores(cpuinfo: &str) -> Option<usize> {
    let mut cores: HashSet<(String, String)> = HashSet::new();
    let (mut phys, mut core) = (String::new(), String::new());
    for raw in cpuinfo.lines().chain(std::iter::once("")) {
        if let Some(rest) = raw.strip_prefix("physical id") {
            phys = rest.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
        } else if let Some(rest) = raw.strip_prefix("core id") {
            core = rest.split_once(':').map(|(_, v)| v.trim()).unwrap_or("").to_string();
        } else if raw.trim().is_empty() {
            if !phys.is_empty() && !core.is_empty() {
                cores.insert((phys.clone(), core.clone()));
            }
            phys.clear();
            core.clear();
        }
    }
    (!cores.is_empty()).then_some(cores.len())
}

/// Parse `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`.
pub fn parse_nvidia_smi_csv(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter_map(|ln| {
            let mut parts = ln.split(',').map(str::trim);
            let name = parts.next()?;
            let mib_s = parts.next()?;
            if parts.next().is_some() || name.is_empty() {
                return None;
            }
            let mib = mib_s.parse::<u64>().ok()?;
            let gb = ((mib as f64) / 1024.0).round_ties_even() as u64;
            Some(format!("{name} ({gb}GB VRAM)"))
        })
        .collect()
}

/// Canonical GPU signature stripping `" (NN GB VRAM)"` suffix and lowercasing.
pub fn gpu_signature(name: &str) -> String {
    name.split(" (").next().unwrap_or("").trim().to_ascii_lowercase()
}

/// Deduplicate platform GPU names against `nvidia-smi` entries while preserving order.
pub fn merge_gpu_info_lines(nvidia: &[String], platform: &[String]) -> Vec<String> {
    let mut out = nvidia.to_vec();
    let seen: HashSet<String> = nvidia.iter().map(|n| gpu_signature(n)).collect();
    for name in platform {
        if !seen.contains(&gpu_signature(name)) {
            out.push(name.clone());
        }
    }
    out
}

/// Parse `wmic path win32_VideoController get Name` output.
pub fn parse_wmic_gpu_names(stdout: &str) -> Vec<String> {
    stdout.lines().skip(1).map(str::trim).filter(|l| !l.is_empty()).map(ToOwned::to_owned).collect()
}

/// Parse Linux `lspci` output extracting VGA / 3D controller names without bus prefix.
pub fn parse_lspci_gpu_names(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|ln| {
            let low = ln.to_ascii_lowercase();
            low.contains("vga") || low.contains("3d controller")
        })
        .filter_map(|ln| {
            let after_bus = ln.split_once(':').map(|(_, r)| r).unwrap_or("");
            let cleaned = after_bus.split_once(':').map(|(_, r)| r).unwrap_or(ln).trim();
            (!cleaned.is_empty()).then(|| cleaned.to_string())
        })
        .collect()
}

/// Parse macOS `system_profiler SPDisplaysDataType` extracting `Chipset Model:` values.
pub fn parse_macos_displays_gpu_names(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter_map(|ln| ln.split_once("Chipset Model:").map(|(_, r)| r.trim()))
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// Classify GPU vendor IDs (`nvidia` / `amd` / `intel`) without duplicates (#546).
pub fn detect_gpu_vendors_from_names(has_nvidia_smi: bool, platform_names: &[String]) -> Vec<String> {
    let mut vendors = Vec::new();
    if has_nvidia_smi {
        vendors.push("nvidia".to_string());
    }
    for name in platform_names {
        let low = name.to_ascii_lowercase();
        for (vendor, kws) in VENDOR_KEYWORDS {
            if kws.iter().any(|kw| low.contains(kw)) && !vendors.iter().any(|v| v == vendor) {
                vendors.push((*vendor).to_string());
                break;
            }
        }
    }
    vendors
}

/// Parse `/proc/meminfo` `MemTotal: <N> kB` line into bytes.
pub fn parse_linux_meminfo_bytes(meminfo: &str) -> Option<u64> {
    for raw in meminfo.lines() {
        if let Some(rest) = raw.strip_prefix("MemTotal:") {
            if let Some(kb) = rest
                .trim()
                .strip_suffix("kB")
                .map(str::trim)
                .and_then(|s| s.parse::<u64>().ok())
            {
                return Some(kb.saturating_mul(1024));
            }
        }
    }
    None
}

/// Parse the first ASCII unsigned integer line (used for `wmic` / PowerShell / `sysctl`).
pub fn parse_first_u64_line(stdout: &str) -> Option<u64> {
    stdout.lines().map(str::trim).find_map(|ln| ln.parse::<u64>().ok())
}

/// Format total RAM bytes as `"<total> GB"` or `"(unavailable)"`.
pub fn format_memory_info(total_bytes: Option<u64>) -> String {
    match total_bytes.filter(|&b| b > 0) {
        Some(b) => format!("{:.1} GB", (b as f64) / ((1024u64.pow(3)) as f64)),
        None => UNAVAILABLE.to_string(),
    }
}

/// Parse `df -kP` output into `(free_bytes, total_bytes)`, anchoring on the `%` capacity column.
pub fn parse_df_kp_bytes(stdout: &str) -> Option<(u64, u64)> {
    let line = stdout.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let pct_idx = cols.iter().position(|c| {
        c.len() > 1 && c.ends_with('%') && c[..c.len() - 1].bytes().all(|b| b.is_ascii_digit())
    })?;
    if pct_idx < 3 {
        return None;
    }
    let total_kb = cols[pct_idx - 3].parse::<u64>().ok()?;
    let free_kb = cols[pct_idx - 1].parse::<u64>().ok()?;
    Some((free_kb.saturating_mul(1024), total_kb.saturating_mul(1024)))
}

/// Parse `wmic logicaldisk where "DeviceID='C:'" get FreeSpace,Size` output into `(free, total)`.
pub fn parse_wmic_logicaldisk_bytes(stdout: &str) -> Option<(u64, u64)> {
    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 2 {
            if let (Ok(free), Ok(total)) = (cols[0].parse::<u64>(), cols[1].parse::<u64>()) {
                return Some((free, total));
            }
        }
    }
    None
}

/// Parse two integer lines (`free`, `total`) from PowerShell disk probe output.
pub fn parse_ps_disk_bytes(stdout: &str) -> Option<(u64, u64)> {
    let nums: Vec<u64> = parse_ps_lines(stdout).into_iter().filter_map(|l| l.parse().ok()).collect();
    (nums.len() >= 2).then(|| (nums[0], nums[1]))
}

/// Format disk usage as `"<free> / <total> GB free on <drive>"`.
pub fn format_disk_info_bytes(free: u64, total: u64, drive: &str) -> String {
    let gib = 1024u64.pow(3) as f64;
    format!("{:.1} / {:.1} GB free on {drive}", (free as f64) / gib, (total as f64) / gib)
}

/// Walk up from `path` to the nearest existing ancestor directory.
pub fn first_existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cursor = path.to_path_buf();
    loop {
        if cursor.exists() {
            return Some(cursor);
        }
        cursor = cursor.parent()?.to_path_buf();
    }
}

fn is_ascii_drive_label(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Return a short display label for the drive or mount holding `path`.
pub fn drive_label(path: &Path, platform: Platform) -> String {
    if platform == Platform::Windows {
        let s = path.to_string_lossy();
        let bytes = s.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return s[..2].to_string();
        }
        return s.into_owned();
    }
    let mut cursor = path.to_path_buf();
    while !cursor.exists() {
        let Some(parent) = cursor.parent() else {
            return "/".to_string();
        };
        cursor = parent.to_path_buf();
    }
    let out = cursor.to_string_lossy().into_owned();
    if out.is_empty() { "/".to_string() } else { out }
}

/// Warning message when Windows GPU vendor detection returned empty (#860).
pub fn gpu_vendor_probe_warning_for(platform: Platform, vendors: &[String]) -> Option<&'static str> {
    (platform == Platform::Windows && vendors.is_empty()).then_some(
        "GPU vendor を検出できませんでした (wmic 非搭載環境では PowerShell fallback も失敗した可能性)。GPU エンコーダ (NVENC/QSV/AMF) は提示されず export は libx264 になります。",
    )
}

fn windows_ps_values(
    cim_class: &str,
    prop: &str,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Vec<String> {
    let expr = format!("Get-CimInstance -ClassName {cim_class} | Select-Object -ExpandProperty {prop}");
    runner(&["powershell", "-NoProfile", "-NonInteractive", "-Command", &expr], PS_TIMEOUT)
        .map(|s| parse_ps_lines(&s))
        .unwrap_or_default()
}

/// Detect CPU model names per socket using an injectable subprocess runner.
pub fn detect_cpu_models_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Option<Vec<String>> {
    match platform {
        Platform::Windows => {
            if let Some(m) = runner(&["wmic", "cpu", "get", "name"], SUBPROCESS_TIMEOUT)
                .and_then(|s| parse_wmic_cpu_models(&s))
            {
                return Some(m);
            }
            let ps = windows_ps_values("Win32_Processor", "Name", runner);
            (!ps.is_empty()).then_some(ps)
        }
        Platform::Linux => fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| parse_linux_cpu_models(&s)),
        Platform::MacOs => runner(&["sysctl", "-n", "machdep.cpu.brand_string"], SUBPROCESS_TIMEOUT)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|s| vec![s]),
    }
}

/// Detect physical core count summed across sockets using an injectable runner.
pub fn detect_physical_cores_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Option<usize> {
    match platform {
        Platform::Windows => {
            if let Some(n) = runner(&["wmic", "cpu", "get", "NumberOfCores"], SUBPROCESS_TIMEOUT)
                .and_then(|s| parse_wmic_physical_cores(&s))
            {
                return Some(n);
            }
            let ps = windows_ps_values("Win32_Processor", "NumberOfCores", runner);
            parse_wmic_physical_cores(&ps.join("\n"))
        }
        Platform::Linux => fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| parse_linux_physical_cores(&s)),
        Platform::MacOs => runner(&["sysctl", "-n", "hw.physicalcpu"], SUBPROCESS_TIMEOUT)
            .and_then(|s| s.trim().parse().ok()),
    }
}

/// Detect total installed RAM bytes using an injectable runner.
pub fn detect_total_memory_bytes_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Option<u64> {
    match platform {
        Platform::Windows => {
            if let Some(b) = runner(&["wmic", "ComputerSystem", "get", "TotalPhysicalMemory"], SUBPROCESS_TIMEOUT)
                .and_then(|s| parse_first_u64_line(&s))
            {
                return Some(b);
            }
            let ps = windows_ps_values("Win32_ComputerSystem", "TotalPhysicalMemory", runner);
            ps.iter().find_map(|s| s.parse().ok())
        }
        Platform::Linux => fs::read_to_string("/proc/meminfo").ok().and_then(|s| parse_linux_meminfo_bytes(&s)),
        Platform::MacOs => runner(&["sysctl", "-n", "hw.memsize"], SUBPROCESS_TIMEOUT)
            .and_then(|s| s.trim().parse().ok()),
    }
}

/// Probe platform-specific GPU names (`wmic` -> PowerShell fallback on Windows).
pub fn probe_gpu_names_platform_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Vec<String> {
    match platform {
        Platform::Windows => {
            if let Some(out) = runner(&["wmic", "path", "win32_VideoController", "get", "Name"], SUBPROCESS_TIMEOUT) {
                let names = parse_wmic_gpu_names(&out);
                if !names.is_empty() {
                    return names;
                }
            }
            windows_ps_values("Win32_VideoController", "Name", runner)
        }
        Platform::Linux => runner(&["lspci"], SUBPROCESS_TIMEOUT)
            .map(|s| parse_lspci_gpu_names(&s))
            .unwrap_or_default(),
        Platform::MacOs => runner(&["system_profiler", "SPDisplaysDataType"], SUBPROCESS_TIMEOUT)
            .map(|s| parse_macos_displays_gpu_names(&s))
            .unwrap_or_default(),
    }
}

/// Probe deduplicated GPU model lines using an injectable runner.
pub fn get_gpu_info_lines_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Vec<String> {
    let nv = runner(
        &["nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
        SUBPROCESS_TIMEOUT,
    )
    .map(|s| parse_nvidia_smi_csv(&s))
    .unwrap_or_default();
    let plat = probe_gpu_names_platform_with(platform, runner);
    merge_gpu_info_lines(&nv, &plat)
}

/// Probe GPU vendors (`nvidia` / `amd` / `intel`) using an injectable runner.
pub fn probe_gpu_vendors_with(
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Vec<String> {
    let has_nv = runner(
        &["nvidia-smi", "--query-gpu=name,memory.total", "--format=csv,noheader,nounits"],
        SUBPROCESS_TIMEOUT,
    )
    .is_some_and(|s| !parse_nvidia_smi_csv(&s).is_empty());
    let plat = probe_gpu_names_platform_with(platform, runner);
    detect_gpu_vendors_from_names(has_nv, &plat)
}

pub fn get_cpu_info() -> String {
    let models = detect_cpu_models_with(Platform::current(), &mut run_text);
    let logical = std::thread::available_parallelism().ok().map(std::num::NonZeroUsize::get);
    let physical = detect_physical_cores_with(Platform::current(), &mut run_text);
    format_cpu_info(models.as_deref(), logical, physical)
}

pub fn get_gpu_info_lines() -> Vec<String> {
    get_gpu_info_lines_with(Platform::current(), &mut run_text)
}

pub fn get_gpu_info() -> String {
    get_gpu_info_lines().into_iter().next().unwrap_or_else(|| UNAVAILABLE.to_string())
}

pub fn get_memory_info() -> String {
    format_memory_info(detect_total_memory_bytes_with(Platform::current(), &mut run_text))
}

/// Probe `(free_bytes, total_bytes)` for `path` using an injectable runner (strict `[A-Za-z]:` check on Windows).
pub fn probe_disk_usage_bytes_with(
    path: &Path,
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> Option<(u64, u64)> {
    let probe = first_existing_ancestor(path)?;
    match platform {
        Platform::Windows => {
            let drive = drive_label(&probe, platform);
            if !is_ascii_drive_label(&drive) {
                return None;
            }
            let wmic_filter = format!("DeviceID='{drive}'");
            runner(
                &["wmic", "logicaldisk", "where", &wmic_filter, "get", "FreeSpace,Size"],
                SUBPROCESS_TIMEOUT,
            )
            .and_then(|s| parse_wmic_logicaldisk_bytes(&s))
            .or_else(|| {
                let expr = format!(
                    "$d=Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='{drive}'\"; if($d){{$d.FreeSpace; $d.Size}}"
                );
                runner(&["powershell", "-NoProfile", "-NonInteractive", "-Command", &expr], PS_TIMEOUT)
                    .and_then(|s| parse_ps_disk_bytes(&s))
            })
        }
        Platform::Linux | Platform::MacOs => {
            let p_str = probe.to_string_lossy();
            runner(&["df", "-kP", p_str.as_ref()], SUBPROCESS_TIMEOUT)
                .and_then(|s| parse_df_kp_bytes(&s))
        }
    }
}

/// Probe available free bytes on the filesystem containing `path`, or `None` if unavailable.
pub fn disk_free_bytes(path: &Path) -> Option<u64> {
    probe_disk_usage_bytes_with(path, Platform::current(), &mut run_text).map(|(free, _)| free)
}

/// Probe disk usage for `path` using an injectable runner (strict `[A-Za-z]:` check on Windows).
pub fn get_disk_info_with(
    path: &Path,
    platform: Platform,
    runner: &mut dyn FnMut(&[&str], Duration) -> Option<String>,
) -> String {
    let Some(probe) = first_existing_ancestor(path) else {
        return UNAVAILABLE.to_string();
    };
    let drive = drive_label(&probe, platform);
    match probe_disk_usage_bytes_with(path, platform, runner) {
        Some((free, total)) => format_disk_info_bytes(free, total, &drive),
        None => UNAVAILABLE.to_string(),
    }
}

pub fn get_disk_info(path: &Path) -> String {
    get_disk_info_with(path, Platform::current(), &mut run_text)
}

pub fn probe_gpu_vendors() -> Vec<String> {
    probe_gpu_vendors_with(Platform::current(), &mut run_text)
}

pub fn gpu_vendor_probe_warning() -> Option<&'static str> {
    gpu_vendor_probe_warning_for(Platform::current(), &probe_gpu_vendors())
}

#[cfg(test)]
mod tests {
    use super::is_ascii_drive_label;

    #[test]
    fn ascii_drive_label_validation() {
        assert!(is_ascii_drive_label("C:"));
        assert!(is_ascii_drive_label("z:"));
        for bad in ["", "C", "C:\\", "1:", "CC", "C;", "C:'"] {
            assert!(!is_ascii_drive_label(bad), "expected {bad:?} rejected");
        }
    }
}
