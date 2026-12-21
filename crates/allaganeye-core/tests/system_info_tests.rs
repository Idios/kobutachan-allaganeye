use std::path::Path;
use std::time::Duration;

use allaganeye_core::ffmpeg_path::Platform;
use allaganeye_core::system_info::{
    detect_cpu_models_with, detect_gpu_vendors_from_names, detect_physical_cores_with,
    detect_total_memory_bytes_with, drive_label, first_existing_ancestor, format_cpu_info,
    format_disk_info_bytes, format_memory_info, get_cpu_info, get_disk_info, get_disk_info_with,
    get_gpu_info, get_gpu_info_lines, get_gpu_info_lines_with, get_memory_info, gpu_signature,
    gpu_vendor_probe_warning, gpu_vendor_probe_warning_for, merge_gpu_info_lines,
    parse_df_kp_bytes, parse_first_u64_line, parse_linux_cpu_models, parse_linux_meminfo_bytes,
    parse_linux_physical_cores, parse_lspci_gpu_names, parse_macos_displays_gpu_names,
    parse_nvidia_smi_csv, parse_ps_disk_bytes, parse_ps_lines, parse_wmic_cpu_models,
    parse_wmic_gpu_names, parse_wmic_logicaldisk_bytes, parse_wmic_physical_cores,
    probe_gpu_names_platform_with, probe_gpu_vendors, probe_gpu_vendors_with, UNAVAILABLE,
};
use proptest::prelude::*;
use tempfile::TempDir;

#[test]
fn cpu_formatting_and_parsers() {
    assert_eq!(format_cpu_info(None, None, None), UNAVAILABLE);
    assert_eq!(format_cpu_info(Some(&[]), None, None), UNAVAILABLE);
    assert_eq!(format_cpu_info(None, Some(8), Some(4)), "(unknown CPU) (4C/8T)");
    assert_eq!(
        format_cpu_info(Some(&["Ryzen 9".into()]), Some(32), Some(16)),
        "Ryzen 9 (16C/32T)"
    );
    assert_eq!(
        format_cpu_info(Some(&["M4".into()]), Some(8), Some(8)),
        "M4 (8T)"
    );
    assert_eq!(
        format_cpu_info(Some(&["EPYC".into(), "EPYC".into()]), Some(256), Some(128)),
        "EPYC x2 (128C/256T)"
    );
    assert_eq!(
        format_cpu_info(Some(&["Xeon".into(), "EPYC".into()]), Some(128), Some(64)),
        "Xeon + EPYC (64C/128T)"
    );
    assert_eq!(
        format_cpu_info(Some(&["Custom".into()]), None, Some(4)),
        "Custom"
    );

    assert_eq!(parse_ps_lines("  A \r\n\n  B  \n"), vec!["A", "B"]);
    assert_eq!(
        parse_wmic_cpu_models("Name\nCPU A\nCPU B\n"),
        Some(vec!["CPU A".into(), "CPU B".into()])
    );
    assert!(parse_wmic_cpu_models("Name\n").is_none());
    assert_eq!(parse_wmic_physical_cores("NumberOfCores\n8\n8\n"), Some(16));
    assert!(parse_wmic_physical_cores("NumberOfCores\n\n").is_none());

    // Numeric socket sort (0, 2, 10 — not lexicographic 0, 10, 2) and trailing block without blank line.
    let cpuinfo = "\
physical id\t: 10\n\
core id\t\t: 0\n\
model name\t: CPU Ten\n\
\n\
physical id\t: 2\n\
core id\t\t: 0\n\
model name\t: CPU Two\n\
\n\
physical id\t: 0\n\
core id\t\t: 0\n\
model name\t: CPU Zero\n\
\n\
physical id\t: 0\n\
core id\t\t: 0\n\
model name\t: CPU Zero\n\
\n\
physical id\t: 0\n\
core id\t\t: 1\n\
model name\t: CPU Zero";
    assert_eq!(
        parse_linux_cpu_models(cpuinfo),
        Some(vec!["CPU Zero".into(), "CPU Two".into(), "CPU Ten".into()])
    );
    assert_eq!(parse_linux_physical_cores(cpuinfo), Some(4));

    // Omitted physical id falls back to first model name; empty returns None.
    assert_eq!(
        parse_linux_cpu_models("model name\t: First CPU\nmodel name\t: Second CPU\n"),
        Some(vec!["First CPU".into()])
    );
    assert!(parse_linux_cpu_models("physical id\t: 0\n").is_none());
    assert!(parse_linux_cpu_models("").is_none());
    assert!(parse_linux_physical_cores("physical id\t: 0\n").is_none());
    assert!(parse_linux_physical_cores("").is_none());

    // Non-numeric socket keys sort lexicographically.
    let alpha_sock = "\
physical id : b\nmodel name : B\n\n\
physical id : a\nmodel name : A\n";
    assert_eq!(
        parse_linux_cpu_models(alpha_sock),
        Some(vec!["A".into(), "B".into()])
    );
}

#[test]
fn windows_ps_fallbacks_and_no_ps_when_wmic_ok() {
    let mut seen = Vec::new();
    let mut wmic_ok = |cmd: &[&str], _t: Duration| -> Option<String> {
        seen.push(cmd[0].to_string());
        match cmd[0] {
            "wmic" if cmd.contains(&"name") => Some("Name\nAMD Ryzen 9\n".into()),
            "wmic" if cmd.contains(&"NumberOfCores") => Some("NumberOfCores\n16\n".into()),
            "wmic" if cmd.contains(&"TotalPhysicalMemory") => {
                Some("TotalPhysicalMemory\n68719476736\n".into())
            }
            "wmic" => Some("Name\nAMD Radeon RX 7900 XTX\n".into()),
            _ => None,
        }
    };
    assert_eq!(
        detect_cpu_models_with(Platform::Windows, &mut wmic_ok),
        Some(vec!["AMD Ryzen 9".into()])
    );
    assert_eq!(detect_physical_cores_with(Platform::Windows, &mut wmic_ok), Some(16));
    assert_eq!(
        detect_total_memory_bytes_with(Platform::Windows, &mut wmic_ok),
        Some(68719476736)
    );
    assert_eq!(probe_gpu_vendors_with(Platform::Windows, &mut wmic_ok), vec!["amd"]);
    assert!(
        !seen.iter().any(|s| s == "powershell"),
        "wmic success must not invoke powershell: {seen:?}"
    );

    let mut wmic_missing = |cmd: &[&str], _t: Duration| -> Option<String> {
        if cmd[0] != "powershell" {
            return None;
        }
        let script = cmd.last().copied().unwrap_or("");
        if script.contains("Win32_Processor") && script.ends_with("Name") {
            Some("AMD Ryzen 9 9950X3D\n".into())
        } else if script.contains("NumberOfCores") {
            Some("64\n64\n".into())
        } else if script.contains("TotalPhysicalMemory") {
            Some("137438953472\n".into())
        } else {
            Some("AMD Radeon RX 7900 XTX\nIntel UHD Graphics\n".into())
        }
    };
    assert_eq!(
        detect_cpu_models_with(Platform::Windows, &mut wmic_missing),
        Some(vec!["AMD Ryzen 9 9950X3D".into()])
    );
    assert_eq!(
        detect_physical_cores_with(Platform::Windows, &mut wmic_missing),
        Some(128)
    );
    assert_eq!(
        detect_total_memory_bytes_with(Platform::Windows, &mut wmic_missing),
        Some(137438953472)
    );
    assert_eq!(
        probe_gpu_names_platform_with(Platform::Windows, &mut wmic_missing),
        vec!["AMD Radeon RX 7900 XTX", "Intel UHD Graphics"]
    );
    assert_eq!(
        probe_gpu_vendors_with(Platform::Windows, &mut wmic_missing),
        vec!["amd", "intel"]
    );

    // macOS sysctl & system_profiler paths.
    let mut mac_runner = |cmd: &[&str], _t: Duration| -> Option<String> {
        match cmd {
            ["sysctl", "-n", "machdep.cpu.brand_string"] => Some("Apple M4 Max\n".into()),
            ["sysctl", "-n", "hw.physicalcpu"] => Some("16\n".into()),
            ["sysctl", "-n", "hw.memsize"] => Some("68719476736\n".into()),
            ["system_profiler", "SPDisplaysDataType"] => {
                Some("      Chipset Model: Apple M4 Max\n".into())
            }
            _ => None,
        }
    };
    assert_eq!(
        detect_cpu_models_with(Platform::MacOs, &mut mac_runner),
        Some(vec!["Apple M4 Max".into()])
    );
    assert_eq!(detect_physical_cores_with(Platform::MacOs, &mut mac_runner), Some(16));
    assert_eq!(
        detect_total_memory_bytes_with(Platform::MacOs, &mut mac_runner),
        Some(68719476736)
    );
    assert_eq!(
        probe_gpu_names_platform_with(Platform::MacOs, &mut mac_runner),
        vec!["Apple M4 Max"]
    );

    // Linux lspci + nvidia-smi dedup.
    let mut linux_runner = |cmd: &[&str], _t: Duration| -> Option<String> {
        match cmd[0] {
            "nvidia-smi" => Some("NVIDIA GeForce RTX 4090, 24576\n".into()),
            "lspci" => Some(
                "01:00.0 VGA compatible controller: NVIDIA GeForce RTX 4090\n\
                 00:02.0 VGA compatible controller: Intel UHD Graphics 770\n\
                 02:00.0 Ethernet controller: Realtek\n"
                    .into(),
            ),
            _ => None,
        }
    };
    assert_eq!(
        get_gpu_info_lines_with(Platform::Linux, &mut linux_runner),
        vec![
            "NVIDIA GeForce RTX 4090 (24GB VRAM)",
            "Intel UHD Graphics 770"
        ]
    );
}

#[test]
fn gpu_parsers_vendors_memory_and_warnings() {
    assert_eq!(
        parse_nvidia_smi_csv("RTX 5090, 32768\n, 1024\nbad, 1, 2\nfoo, bar\n"),
        vec!["RTX 5090 (32GB VRAM)"]
    );
    assert_eq!(gpu_signature("NVIDIA RTX 5090 (32GB VRAM)"), "nvidia rtx 5090");
    assert_eq!(
        merge_gpu_info_lines(
            &["NVIDIA RTX 5090 (32GB VRAM)".into()],
            &["nvidia rtx 5090".into(), "AMD Radeon".into()],
        ),
        vec!["NVIDIA RTX 5090 (32GB VRAM)", "AMD Radeon"]
    );
    assert_eq!(
        parse_wmic_gpu_names("Name\nAMD Radeon\n\nIntel UHD\n"),
        vec!["AMD Radeon", "Intel UHD"]
    );
    assert_eq!(
        parse_lspci_gpu_names(
            "00:02.0 VGA compatible controller: Intel Corp\n\
             01:00.0 3D controller: NVIDIA Corp\n\
             03:00.0 Audio device: Realtek\n"
        ),
        vec!["Intel Corp", "NVIDIA Corp"]
    );
    assert_eq!(
        parse_macos_displays_gpu_names("    Chipset Model: Apple M3\n    Chipset Model:   \n"),
        vec!["Apple M3"]
    );
    assert_eq!(
        detect_gpu_vendors_from_names(
            true,
            &[
                "NVIDIA GeForce".into(),
                "VGA compatible controller: Matrox".into(),
                "AMD Radeon".into(),
                "Intel UHD".into(),
                "AMD RX".into(),
            ]
        ),
        vec!["nvidia", "amd", "intel"]
    );
    assert_eq!(
        parse_linux_meminfo_bytes("MemTotal:       32768000 kB\nMemFree: 100 kB\n"),
        Some(32768000 * 1024)
    );
    assert!(parse_linux_meminfo_bytes("MemTotal:       32768000 MB\n").is_none());
    assert!(parse_linux_meminfo_bytes("MemFree: 100 kB\n").is_none());
    assert_eq!(parse_first_u64_line("Header\n12345\n"), Some(12345));
    assert_eq!(format_memory_info(None), UNAVAILABLE);
    assert_eq!(format_memory_info(Some(0)), UNAVAILABLE);
    assert_eq!(format_memory_info(Some(32 * 1024u64.pow(3))), "32.0 GB");

    assert!(gpu_vendor_probe_warning_for(Platform::Windows, &[])
        .unwrap()
        .contains("libx264"));
    assert!(gpu_vendor_probe_warning_for(Platform::Windows, &["nvidia".into()]).is_none());
    assert!(gpu_vendor_probe_warning_for(Platform::Linux, &[]).is_none());
}

#[test]
fn disk_parsers_labels_and_windows_drive_validation() {
    // Standard df -kP and filesystem/mount containing spaces.
    assert_eq!(
        parse_df_kp_bytes(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
             /dev/sda1 1000 400 600 40% /\n"
        ),
        Some((600 * 1024, 1000 * 1024))
    );
    assert_eq!(
        parse_df_kp_bytes(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
             my remote share 2000 500 1500 25% /mnt/my disk\n"
        ),
        Some((1500 * 1024, 2000 * 1024))
    );
    assert_eq!(
        parse_df_kp_bytes("hdr\n100 50 50 50% /\n"),
        Some((50 * 1024, 100 * 1024))
    );
    assert!(parse_df_kp_bytes("hdr\n/dev/x 100 50 50 % /\n").is_none());
    assert!(parse_df_kp_bytes("header only").is_none());
    assert!(parse_df_kp_bytes("hdr\n10 20% /\n").is_none());

    assert_eq!(
        parse_wmic_logicaldisk_bytes("FreeSpace Size\n1000 5000\n"),
        Some((1000, 5000))
    );
    assert!(parse_wmic_logicaldisk_bytes("FreeSpace Size\n").is_none());
    assert_eq!(parse_ps_disk_bytes("2048\n8192\n"), Some((2048, 8192)));
    assert!(parse_ps_disk_bytes("2048\n").is_none());
    assert_eq!(
        format_disk_info_bytes(10 * 1024u64.pow(3), 100 * 1024u64.pow(3), "/"),
        "10.0 / 100.0 GB free on /"
    );

    let dir = TempDir::new().unwrap();
    let nested = dir.path().join("no_such_a").join("no_such_b");
    assert_eq!(first_existing_ancestor(&nested), Some(dir.path().to_path_buf()));
    assert!(first_existing_ancestor(Path::new("")).is_none());

    assert_eq!(drive_label(Path::new(r"C:\work\out"), Platform::Windows), "C:");
    assert_eq!(drive_label(Path::new(r"1:\work\out"), Platform::Windows), r"1:\work\out");
    assert_eq!(drive_label(Path::new("Cfoo"), Platform::Windows), "Cfoo");
    assert_eq!(
        drive_label(Path::new(r"\\server\share\out"), Platform::Windows),
        r"\\server\share\out"
    );
    assert_eq!(drive_label(dir.path(), Platform::Linux), dir.path().to_string_lossy());
    assert_eq!(drive_label(&nested, Platform::Linux), dir.path().to_string_lossy());

    // Windows drive injection guard: non-drive path (e.g. /tmp/... on Unix) must NOT call wmic/powershell.
    #[cfg(unix)]
    {
        let mut called = false;
        let mut guard_runner = |_cmd: &[&str], _t: Duration| -> Option<String> {
            called = true;
            None
        };
        assert_eq!(
            get_disk_info_with(dir.path(), Platform::Windows, &mut guard_runner),
            UNAVAILABLE
        );
        assert!(!called);
    }
    #[cfg(windows)]
    {
        let mut win_runner = |cmd: &[&str], _t: Duration| -> Option<String> {
            assert!(cmd[0] == "wmic" || cmd[0] == "powershell");
            if cmd[0] == "wmic" {
                Some("FreeSpace Size\n10737418240 107374182400\n".into())
            } else {
                None
            }
        };
        let win_disk = get_disk_info_with(dir.path(), Platform::Windows, &mut win_runner);
        assert!(win_disk.contains("10.0 / 100.0 GB free on "), "got {win_disk}");
    }

    // Unix df -kP path via injectable runner.
    let mut df_ok = |cmd: &[&str], _t: Duration| -> Option<String> {
        assert_eq!(cmd[0], "df");
        Some(format!(
            "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/x {} 0 {} 0% /\n",
            100 * 1024 * 1024,
            50 * 1024 * 1024
        ))
    };
    assert_eq!(
        get_disk_info_with(dir.path(), Platform::Linux, &mut df_ok),
        format!("50.0 / 100.0 GB free on {}", dir.path().to_string_lossy())
    );
    let mut fail_runner = |_cmd: &[&str], _t: Duration| -> Option<String> { None };
    assert_eq!(
        get_disk_info_with(dir.path(), Platform::Linux, &mut fail_runner),
        UNAVAILABLE
    );
}

#[test]
fn live_public_helpers_never_panic() {
    let dir = TempDir::new().unwrap();
    let cpu = get_cpu_info();
    #[cfg(not(windows))]
    assert!(cpu.contains('T'), "unexpected cpu: {cpu}");
    #[cfg(windows)]
    assert!(!cpu.is_empty());
    let gpu_lines = get_gpu_info_lines();
    let gpu = get_gpu_info();
    assert_eq!(
        gpu,
        gpu_lines.first().map(String::as_str).unwrap_or(UNAVAILABLE)
    );
    let mem = get_memory_info();
    #[cfg(not(windows))]
    assert!(mem.ends_with(" GB"), "unexpected mem: {mem}");
    #[cfg(windows)]
    assert!(!mem.is_empty());
    let disk = get_disk_info(dir.path());
    #[cfg(not(windows))]
    assert!(disk.contains("GB free on "), "unexpected disk: {disk}");
    #[cfg(windows)]
    assert!(!disk.is_empty());
    let vendors = probe_gpu_vendors();
    for v in &vendors {
        assert!(["nvidia", "amd", "intel"].contains(&v.as_str()));
    }
    #[cfg(not(windows))]
    assert!(gpu_vendor_probe_warning().is_none());
}

proptest! {
    #[test]
    fn vendor_detection_is_deduped_and_bounded(
        has_nv in any::<bool>(),
        names in prop::collection::vec(".{0,40}", 0..8),
    ) {
        let vendors = detect_gpu_vendors_from_names(has_nv, &names);
        let allowed = ["nvidia", "amd", "intel"];
        for v in &vendors {
            prop_assert!(allowed.contains(&v.as_str()));
        }
        let unique: std::collections::HashSet<&str> = vendors.iter().map(String::as_str).collect();
        prop_assert_eq!(unique.len(), vendors.len());
    }

    #[test]
    fn text_parsers_never_panic(s in ".{0,200}") {
        let _ = parse_nvidia_smi_csv(&s);
        let _ = parse_lspci_gpu_names(&s);
        let _ = parse_df_kp_bytes(&s);
        let _ = parse_linux_cpu_models(&s);
        let _ = parse_linux_physical_cores(&s);
        let _ = parse_linux_meminfo_bytes(&s);
    }
}
