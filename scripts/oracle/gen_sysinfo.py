"""Layer 1 Golden Fixture generator for PR 3-1c2 (system_info)."""

from __future__ import annotations

from typing import Any
from unittest.mock import patch

from allaganeye.system_info import (
    _detect_all_gpus_nvidia,
    _gpu_signature,
    get_cpu_info,
    get_gpu_info,
    get_gpu_info_lines,
    get_memory_info,
    gpu_vendor_probe_warning,
    probe_gpu_vendors,
)


def _mock_runner(outputs: dict[str, str | None]):
    def _run(cmd: list[str], **_kwargs: Any) -> str | None:
        return outputs.get(cmd[0]) if cmd else None

    return _run


def generate_sysinfo_3_1c2() -> dict[str, Any]:
    """Generate Layer 1 Oracle golden expectations for PR 3-1c2."""
    cpu_specs: list[tuple[str, list[str] | None, int | None, int | None]] = [
        ("single_socket", ["AMD Ryzen 9 9950X3D"], 32, 16),
        ("physical_eq_logical", ["Apple M4"], 8, 8),
        ("dual_same", ["AMD EPYC 7763", "AMD EPYC 7763"], 256, 128),
        ("mixed_models", ["Intel Xeon Gold", "AMD EPYC 7763"], 128, 64),
        ("unknown_cpu", None, 16, 8),
        ("unavailable", None, None, None),
        ("no_logical", ["Custom CPU"], None, 4),
    ]
    cpu_cases: list[dict[str, Any]] = []
    for name, models, logical, physical in cpu_specs:
        with (
            patch("allaganeye.system_info._detect_cpu_models", return_value=models),
            patch(
                "allaganeye.system_info._detect_physical_cores", return_value=physical
            ),
            patch("allaganeye.system_info.os.cpu_count", return_value=logical),
        ):
            cpu_cases.append(
                {
                    "name": name,
                    "models": models,
                    "logical": logical,
                    "physical": physical,
                    "expected": get_cpu_info(),
                }
            )

    nvidia_inputs = [
        "NVIDIA GeForce RTX 5090, 32768\n",
        "NVIDIA GeForce RTX 4090, 24576\nNVIDIA GeForce RTX 3080, 10240\n",
        "01:00.0 VGA compatible controller: NVIDIA Corporation\n",
        "",
    ]
    nvidia_cases = []
    for raw in nvidia_inputs:
        with patch("allaganeye.system_info._run_text", return_value=raw):
            nvidia_cases.append({"input": raw, "expected": _detect_all_gpus_nvidia()})

    sig_inputs = [
        "NVIDIA GeForce RTX 5090 (32GB VRAM)",
        "AMD Radeon(TM) Graphics",
        "  Intel(R) UHD Graphics 770  ",
    ]
    sig_cases = [{"input": s, "expected": _gpu_signature(s)} for s in sig_inputs]

    gpu_specs: list[tuple[str, str, dict[str, str | None]]] = [
        (
            "win_nvidia_only",
            "Windows",
            {
                "nvidia-smi": "NVIDIA GeForce RTX 5090, 32768\n",
                "wmic": "Name\nNVIDIA GeForce RTX 5090\n",
            },
        ),
        (
            "win_dual_nvidia_amd",
            "Windows",
            {
                "nvidia-smi": "NVIDIA GeForce RTX 5090, 32768\n",
                "wmic": "Name\nNVIDIA GeForce RTX 5090\nAMD Radeon(TM) Graphics\n",
            },
        ),
        ("win_amd_only", "Windows", {"wmic": "Name\nAMD Radeon(TM) Graphics\n"}),
        ("win_intel_only", "Windows", {"wmic": "Name\nIntel(R) UHD Graphics 770\n"}),
        (
            "win_ps_fallback",
            "Windows",
            {"powershell": "AMD Radeon RX 7900 XTX\nIntel UHD Graphics\n"},
        ),
        (
            "linux_lspci_mixed",
            "Linux",
            {
                "nvidia-smi": "NVIDIA GeForce GTX 1080, 8192\n",
                "lspci": (
                    "00:02.0 VGA compatible controller: Intel Corporation UHD Graphics 770\n"
                    "01:00.0 3D controller: NVIDIA Corporation GeForce GTX 1080\n"
                    "02:00.0 VGA compatible controller: Matrox Electronics MGA\n"
                ),
            },
        ),
        (
            "macos_displays",
            "Darwin",
            {
                "system_profiler": (
                    "Graphics/Displays:\n    Chipset Model: Apple M3 Max\n"
                )
            },
        ),
        ("all_fail", "Windows", {}),
    ]
    gpu_cases: list[dict[str, Any]] = []
    for name, system, outputs in gpu_specs:
        with (
            patch("allaganeye.system_info.platform.system", return_value=system),
            patch(
                "allaganeye.system_info._run_text",
                side_effect=_mock_runner(outputs),
            ),
        ):
            gpu_cases.append(
                {
                    "name": name,
                    "platform": system,
                    "outputs": outputs,
                    "gpu_lines": get_gpu_info_lines(),
                    "primary_gpu": get_gpu_info(),
                    "vendors": probe_gpu_vendors(),
                }
            )

    mem_inputs: list[int | None] = [0, None, 34359738368, 137438953472]
    mem_cases = []
    for val in mem_inputs:
        with patch(
            "allaganeye.system_info._detect_total_memory_bytes", return_value=val
        ):
            mem_cases.append({"bytes": val, "expected": get_memory_info()})

    warn_specs: list[tuple[str, str, list[str]]] = [
        ("win_empty", "Windows", []),
        ("win_non_empty", "Windows", ["nvidia"]),
        ("linux_empty", "Linux", []),
    ]
    warn_cases = []
    for name, system, vendors in warn_specs:
        with (
            patch("allaganeye.system_info.platform.system", return_value=system),
            patch("allaganeye.system_info.probe_gpu_vendors", return_value=vendors),
        ):
            warn_cases.append(
                {
                    "name": name,
                    "platform": system,
                    "vendors": vendors,
                    "expected": gpu_vendor_probe_warning(),
                }
            )

    return {
        "schema_version": 1,
        "domain": "sysinfo_3_1c2",
        "cpu_format_cases": cpu_cases,
        "nvidia_smi_cases": nvidia_cases,
        "gpu_signature_cases": sig_cases,
        "gpu_platform_and_vendors_cases": gpu_cases,
        "memory_format_cases": mem_cases,
        "warning_cases": warn_cases,
    }
