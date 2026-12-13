pub mod cloud_whisper;
pub mod demo;
pub mod error;
pub mod hardware;
pub mod sherpa_onnx;
pub mod types;
pub mod wav;
pub mod whisper_cpp;
pub mod whisper_server;

pub use cloud_whisper::{parse_verbose_json, CloudWhisperConfig, CloudWhisperEngine};
pub use demo::DemoAsrEngine;
pub use error::AsrError;
pub use hardware::{
    classify_vendor, detect_hardware, parse_nvidia_smi_csv, parse_windows_cim_json,
    recommend_for_hardware, GpuInfo, GpuVendor, HardwareDetector, HardwareInfo,
    HardwareRecommendation, HardwareReport,
};
pub use sherpa_onnx::{parse_sherpa_output, SherpaModelKind, SherpaOnnxConfig, SherpaOnnxEngine};
pub use types::{AsrEngine, AsrOptions, AsrResult, AsrWord, AudioInput, RawAsrSegment};
pub use wav::{compute_compression_ratio, encode_wav_pcm16};
pub use whisper_cpp::{
    decode_whisper_json_bytes, is_oom_error, parse_whisper_cpp_json, parse_whisper_cpp_json_bytes,
    sanitize_whisper_json, OomFallbackLevel, WhisperCppConfig, WhisperCppEngine,
};
pub use whisper_server::{
    find_sibling_whisper_server, parse_whisper_server_response, WhisperServerConfig,
    WhisperServerEngine,
};
