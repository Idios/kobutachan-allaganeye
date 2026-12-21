use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use allaganeye_core::ffmpeg_path::Platform;
use allaganeye_core::system_info::{
    format_cpu_info, format_memory_info, get_gpu_info_lines_with, gpu_signature,
    gpu_vendor_probe_warning_for, parse_nvidia_smi_csv, probe_gpu_vendors_with, UNAVAILABLE,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/sysinfo_3_1c2.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

fn platform_from_name(name: &str) -> Platform {
    match name {
        "Windows" => Platform::Windows,
        "Darwin" => Platform::MacOs,
        _ => Platform::Linux,
    }
}

#[test]
fn oracle_cpu_memory_and_gpu_signatures() {
    let fx = load_fixture();
    for c in fx["cpu_format_cases"].as_array().unwrap() {
        let models: Option<Vec<String>> = c["models"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
        let logical = c["logical"].as_u64().map(|n| n as usize);
        let physical = c["physical"].as_u64().map(|n| n as usize);
        assert_eq!(
            format_cpu_info(models.as_deref(), logical, physical),
            c["expected"].as_str().unwrap(),
            "cpu format mismatch for {}",
            c["name"]
        );
    }

    for c in fx["nvidia_smi_cases"].as_array().unwrap() {
        let got = parse_nvidia_smi_csv(c["input"].as_str().unwrap());
        let exp: Vec<String> = c["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(got, exp);
    }

    for c in fx["gpu_signature_cases"].as_array().unwrap() {
        assert_eq!(
            gpu_signature(c["input"].as_str().unwrap()),
            c["expected"].as_str().unwrap()
        );
    }

    for c in fx["memory_format_cases"].as_array().unwrap() {
        assert_eq!(
            format_memory_info(c["bytes"].as_u64()),
            c["expected"].as_str().unwrap()
        );
    }
}

#[test]
fn oracle_gpu_platform_vendors_and_warnings() {
    let fx = load_fixture();
    for c in fx["gpu_platform_and_vendors_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let platform = platform_from_name(c["platform"].as_str().unwrap());
        let outputs = c["outputs"].as_object().unwrap();
        let mut runner = |cmd: &[&str], _timeout: Duration| -> Option<String> {
            let prog = *cmd.first()?;
            outputs.get(prog).and_then(Value::as_str).map(str::to_string)
        };
        let lines = get_gpu_info_lines_with(platform, &mut runner);
        let exp_lines: Vec<String> = c["gpu_lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(lines, exp_lines, "gpu_lines mismatch for {name}");
        let primary = lines.first().map(String::as_str).unwrap_or(UNAVAILABLE);
        assert_eq!(
            primary,
            c["primary_gpu"].as_str().unwrap(),
            "primary_gpu mismatch for {name}"
        );

        let vendors = probe_gpu_vendors_with(platform, &mut runner);
        let exp_vendors: Vec<String> = c["vendors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(vendors, exp_vendors, "vendors mismatch for {name}");
    }

    for c in fx["warning_cases"].as_array().unwrap() {
        let platform = platform_from_name(c["platform"].as_str().unwrap());
        let vendors: Vec<String> = c["vendors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            gpu_vendor_probe_warning_for(platform, &vendors),
            c["expected"].as_str(),
            "warning mismatch for {}",
            c["name"]
        );
    }
}
