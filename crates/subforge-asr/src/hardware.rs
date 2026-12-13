use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Command;

use crate::whisper_cpp::configure_hidden_std_command;

/// GPU vendor classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Apple,
    Unknown,
}

/// Detected GPU adapter information.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_mb: u64,
    pub cuda_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

/// Summary of host compute resources relevant to ASR and local LLM inference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareInfo {
    pub os: String,
    pub arch: String,
    pub cpu_cores: usize,
    pub cpu_brand: String,
    pub total_ram_mb: u64,
    pub gpus: Vec<GpuInfo>,
    pub primary_gpu: Option<GpuInfo>,
    pub cuda_available: bool,
}

/// Recommended ASR/translation runtime configuration derived from detected hardware.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareRecommendation {
    pub recommended_asr_engine: String,
    pub recommended_asr_model: String,
    pub recommended_quantization: String,
    pub recommended_translator: String,
    pub recommended_threads: u32,
    pub recommended_batch_size: u32,
    pub estimated_speed_multiplier: f32,
    pub reason: String,
}

/// Combined hardware probe report (specs + recommendation).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HardwareReport {
    pub hardware: HardwareInfo,
    pub recommendation: HardwareRecommendation,
}

/// Hardware detector inspecting GPU, VRAM, CUDA, CPU cores, and system RAM.
pub struct HardwareDetector;

impl HardwareDetector {
    /// Detects host hardware capabilities and generates a tailored recommendation.
    pub fn detect() -> HardwareReport {
        let hardware = detect_hardware();
        let recommendation = recommend_for_hardware(&hardware);
        HardwareReport {
            hardware,
            recommendation,
        }
    }
}

/// Detects host CPU, RAM, GPU adapters, VRAM, and CUDA availability.
pub fn detect_hardware() -> HardwareInfo {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    let mut gpus = detect_nvidia_gpus();
    let mut cpu_brand = String::new();
    let mut total_ram_mb = 0u64;

    #[cfg(target_os = "windows")]
    {
        if let Some((ps_cpu, ps_ram, ps_gpus)) = probe_windows_cim() {
            if !ps_cpu.is_empty() {
                cpu_brand = ps_cpu;
            }
            if ps_ram > 0 {
                total_ram_mb = ps_ram;
            }
            for gpu in ps_gpus {
                // Avoid duplicating an NVIDIA GPU already accurately probed via nvidia-smi
                let already_present = gpus.iter().any(|existing| {
                    existing.vendor == GpuVendor::Nvidia && gpu.vendor == GpuVendor::Nvidia
                });
                if !already_present {
                    gpus.push(gpu);
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(meminfo) = std::fs::read_to_string("/proc/meminfo") {
            for line in meminfo.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:") {
                    if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                        total_ram_mb = kb / 1024;
                    }
                    break;
                }
            }
        }
    }

    if cpu_brand.is_empty() {
        cpu_brand = format!("{} CPU ({} cores)", std::env::consts::ARCH, cpu_cores);
    }
    if total_ram_mb == 0 {
        // Conservative fallback when OS memory query is unavailable
        total_ram_mb = 8192;
    }

    // Prefer NVIDIA CUDA GPU, then highest VRAM GPU.
    gpus.sort_by(|a, b| {
        b.cuda_available
            .cmp(&a.cuda_available)
            .then_with(|| b.vram_mb.cmp(&a.vram_mb))
    });

    let primary_gpu = gpus.first().cloned();
    let cuda_available = gpus.iter().any(|g| g.cuda_available);

    HardwareInfo {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_cores,
        cpu_brand,
        total_ram_mb,
        gpus,
        primary_gpu,
        cuda_available,
    }
}

fn detect_nvidia_gpus() -> Vec<GpuInfo> {
    let mut cmd = Command::new("nvidia-smi");
    configure_hidden_std_command(&mut cmd);
    let output = cmd
        .args([
            "--query-gpu=name,memory.total,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .output();

    match output {
        Ok(out) if out.status.success() => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            parse_nvidia_smi_csv(&stdout)
        }
        _ => Vec::new(),
    }
}

/// Parses `nvidia-smi --query-gpu=name,memory.total,driver_version --format=csv,noheader,nounits`.
pub fn parse_nvidia_smi_csv(csv: &str) -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    for line in csv.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
        if parts.len() >= 2 {
            let name = parts[0].to_string();
            let vram_mb = parts[1].parse::<u64>().unwrap_or(0);
            let driver = parts
                .get(2)
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            gpus.push(GpuInfo {
                name,
                vendor: GpuVendor::Nvidia,
                vram_mb,
                cuda_available: true,
                driver_version: driver,
            });
        }
    }
    gpus
}

#[cfg(target_os = "windows")]
fn probe_windows_cim() -> Option<(String, u64, Vec<GpuInfo>)> {
    let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
$ram = [math]::Round(((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory) / 1MB)
$regPath = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*'
$regEntries = @(Get-ItemProperty -Path $regPath -ErrorAction SilentlyContinue)
if ($regEntries.Count -eq 0) {
    $regEntries = @(Get-ItemProperty -Path 'HKLM:\SYSTEM\ControlSet001\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0*' -ErrorAction SilentlyContinue)
}
$reg = @($regEntries | ForEach-Object {
    $qw = $_.'HardwareInformation.qwMemorySize'
    if ($qw -is [byte[]] -and $qw.Length -ge 8) {
        $qw = [BitConverter]::ToUInt64($qw, 0)
    }
    [pscustomobject]@{
        desc = $_.DriverDesc
        qw_bytes = $qw
    }
})
$gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object {
    [pscustomobject]@{
        name = $_.Name
        adapter_ram_bytes = $_.AdapterRAM
        driver = $_.DriverVersion
    }
})
[pscustomobject]@{ cpu = $cpu; ram_mb = $ram; gpus = $gpus; reg = $reg } | ConvertTo-Json -Compress -Depth 4
"#;

    let mut cmd = Command::new("powershell");
    configure_hidden_std_command(&mut cmd);
    let output = cmd
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_windows_cim_json(stdout.trim())
}

/// Parses the JSON produced by the Windows CIM + display-adapter registry VRAM probe.
///
/// `Win32_VideoController.AdapterRAM` is a 32-bit unsigned integer capped at ~4 GB (`4293918720`
/// bytes). To obtain accurate 64-bit VRAM sizes for >4 GB GPUs without reviving stale/uninstalled
/// registry entries, this function ONLY emits GPUs actively reported in `gpus`
/// (`Win32_VideoController`) and enriches each active GPU with the maximum matching
/// `HardwareInformation.qwMemorySize` from `reg` where `DriverDesc` matches `Name`
/// case-insensitively (falling back to `adapter_ram_bytes` when `qw_bytes` is absent).
pub fn parse_windows_cim_json(json_str: &str) -> Option<(String, u64, Vec<GpuInfo>)> {
    let val: serde_json::Value = serde_json::from_str(json_str.trim()).ok()?;
    let cpu = val
        .get("cpu")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let ram_mb = val.get("ram_mb").and_then(json_to_u64).unwrap_or(0);

    // Build case-insensitive DriverDesc -> max qwMemorySize (bytes) lookup from registry entries.
    let mut reg_vram_by_name: HashMap<String, u64> = HashMap::new();
    let reg_items: Vec<&serde_json::Value> = match val.get("reg") {
        Some(serde_json::Value::Array(arr)) => arr.iter().collect(),
        Some(obj @ serde_json::Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    };
    for entry in reg_items {
        let desc = entry
            .get("desc")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if desc.is_empty() {
            continue;
        }
        if let Some(qw_bytes) = entry
            .get("qw_bytes")
            .or_else(|| entry.get("qw"))
            .and_then(json_to_u64)
        {
            if qw_bytes > 0 {
                let key = desc.to_ascii_lowercase();
                reg_vram_by_name
                    .entry(key)
                    .and_modify(|cur| *cur = (*cur).max(qw_bytes))
                    .or_insert(qw_bytes);
            }
        }
    }

    let mut gpus = Vec::new();
    let gpu_items: Vec<&serde_json::Value> = match val.get("gpus") {
        Some(serde_json::Value::Array(arr)) => arr.iter().collect(),
        Some(obj @ serde_json::Value::Object(_)) => vec![obj],
        _ => Vec::new(),
    };

    for item in gpu_items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if name.is_empty() {
            continue;
        }

        let key = name.to_ascii_lowercase();
        let vram_mb = if let Some(&qw_bytes) = reg_vram_by_name.get(&key) {
            bytes_to_mb(qw_bytes)
        } else if let Some(adapter_bytes) = item.get("adapter_ram_bytes").and_then(json_to_u64) {
            bytes_to_mb(adapter_bytes)
        } else {
            item.get("ram_mb").and_then(json_to_u64).unwrap_or(0)
        };

        let driver = item
            .get("driver")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let vendor = classify_vendor(&name);
        gpus.push(GpuInfo {
            name,
            vendor,
            vram_mb,
            cuda_available: vendor == GpuVendor::Nvidia,
            driver_version: driver,
        });
    }

    Some((cpu, ram_mb, gpus))
}

fn json_to_u64(v: &serde_json::Value) -> Option<u64> {
    if let Some(u) = v.as_u64() {
        Some(u)
    } else if let Some(i) = v.as_i64() {
        (i >= 0).then_some(i as u64)
    } else if let Some(f) = v.as_f64() {
        (f.is_finite() && f >= 0.0).then_some(f.round() as u64)
    } else {
        None
    }
}

fn bytes_to_mb(bytes: u64) -> u64 {
    ((bytes as f64) / 1_048_576.0).round() as u64
}

pub fn classify_vendor(gpu_name: &str) -> GpuVendor {
    let lower = gpu_name.to_ascii_lowercase();
    if lower.contains("nvidia") || lower.contains("geforce") || lower.contains("rtx") || lower.contains("gtx") || lower.contains("quadro") || lower.contains("tesla") {
        GpuVendor::Nvidia
    } else if lower.contains("amd") || lower.contains("radeon") {
        GpuVendor::Amd
    } else if lower.contains("intel") || lower.contains("arc") || lower.contains("uhd") || lower.contains("iris") {
        GpuVendor::Intel
    } else if lower.contains("apple") {
        GpuVendor::Apple
    } else {
        GpuVendor::Unknown
    }
}

/// Produces an optimal ASR & translation configuration recommendation for the given hardware profile.
pub fn recommend_for_hardware(info: &HardwareInfo) -> HardwareRecommendation {
    let threads = (info.cpu_cores as u32).clamp(2, 12);

    if let Some(gpu) = &info.primary_gpu {
        if gpu.cuda_available && gpu.vram_mb >= 16_000 {
            return HardwareRecommendation {
                recommended_asr_engine: "whisper-cpp-cuda".to_string(),
                recommended_asr_model: "large-v3".to_string(),
                recommended_quantization: "fp16".to_string(),
                recommended_translator: "deepseek-chat (or local Ollama qwen2.5:14b)".to_string(),
                recommended_threads: threads,
                recommended_batch_size: 45,
                estimated_speed_multiplier: 25.0,
                reason: format!(
                    "Detected high-VRAM NVIDIA GPU ({}, {} MB VRAM) with CUDA; supports full fp16 large-v3 ASR and local 14B LLM.",
                    gpu.name, gpu.vram_mb
                ),
            };
        }
        if gpu.cuda_available && gpu.vram_mb >= 7_500 {
            return HardwareRecommendation {
                recommended_asr_engine: "whisper-cpp-cuda".to_string(),
                recommended_asr_model: "large-v3-turbo".to_string(),
                recommended_quantization: "q8_0".to_string(),
                recommended_translator: "deepseek-chat (or local Ollama qwen2.5:7b)".to_string(),
                recommended_threads: threads,
                recommended_batch_size: 40,
                estimated_speed_multiplier: 18.0,
                reason: format!(
                    "Detected NVIDIA GPU ({}, {} MB VRAM) with CUDA; large-v3-turbo q8_0 balances top accuracy and 18x realtime speed.",
                    gpu.name, gpu.vram_mb
                ),
            };
        }
        if gpu.cuda_available && gpu.vram_mb >= 3_800 {
            return HardwareRecommendation {
                recommended_asr_engine: "whisper-cpp-cuda".to_string(),
                recommended_asr_model: "medium".to_string(),
                recommended_quantization: "q5_0".to_string(),
                recommended_translator: "deepseek-chat".to_string(),
                recommended_threads: threads,
                recommended_batch_size: 35,
                estimated_speed_multiplier: 10.0,
                reason: format!(
                    "Detected NVIDIA GPU ({}, {} MB VRAM); quantized medium q5_0 fits comfortably within 4-6 GB VRAM.",
                    gpu.name, gpu.vram_mb
                ),
            };
        }
        if gpu.vram_mb >= 6_000 && matches!(gpu.vendor, GpuVendor::Amd | GpuVendor::Intel | GpuVendor::Apple) {
            let backend = if gpu.vendor == GpuVendor::Apple {
                "whisper-cpp-metal"
            } else {
                "whisper-cpp-vulkan"
            };
            return HardwareRecommendation {
                recommended_asr_engine: backend.to_string(),
                recommended_asr_model: "large-v3-turbo".to_string(),
                recommended_quantization: "q5_0".to_string(),
                recommended_translator: "deepseek-chat".to_string(),
                recommended_threads: threads,
                recommended_batch_size: 35,
                estimated_speed_multiplier: 9.0,
                reason: format!(
                    "Detected {} ({} MB VRAM); GPU acceleration via {} enables fast large-v3-turbo q5_0 inference.",
                    gpu.name, gpu.vram_mb, backend
                ),
            };
        }
    }

    // CPU-only tiers
    if info.cpu_cores >= 8 && info.total_ram_mb >= 14_000 {
        HardwareRecommendation {
            recommended_asr_engine: "sherpa-onnx-sensevoice".to_string(),
            recommended_asr_model: "sensevoice-small-int8 (or whisper small q5_1)".to_string(),
            recommended_quantization: "int8".to_string(),
            recommended_translator: "deepseek-chat".to_string(),
            recommended_threads: threads,
            recommended_batch_size: 35,
            estimated_speed_multiplier: 5.0,
            reason: format!(
                "No high-VRAM CUDA GPU found; {}-core CPU with {} MB RAM runs SenseVoice int8 rapidly for CJK/EN or Whisper small.",
                info.cpu_cores, info.total_ram_mb
            ),
        }
    } else {
        HardwareRecommendation {
            recommended_asr_engine: "whisper-cpp-cpu".to_string(),
            recommended_asr_model: "base".to_string(),
            recommended_quantization: "q5_0".to_string(),
            recommended_translator: "deepseek-chat (or Groq Cloud Whisper for ASR)".to_string(),
            recommended_threads: threads.min(4),
            recommended_batch_size: 30,
            estimated_speed_multiplier: 2.0,
            reason: format!(
                "Lightweight hardware ({} cores, {} MB RAM); recommend Whisper base q5_0 locally or Cloud Whisper for long videos.",
                info.cpu_cores, info.total_ram_mb
            ),
        }
    }
}
