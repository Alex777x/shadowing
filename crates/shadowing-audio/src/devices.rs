use cpal::traits::{DeviceTrait, HostTrait};

/// Snapshot of system audio input/output devices for the Settings screen.
#[derive(Debug, Clone, Default)]
pub struct AudioDevicesInfo {
    /// Active default output speaker/headphone name.
    pub default_output: Option<String>,
    /// Active default input microphone name.
    pub default_input: Option<String>,
    /// All detected output devices.
    pub output_devices: Vec<String>,
    /// All detected input devices.
    pub input_devices: Vec<String>,
}

/// Query available audio hardware via `cpal::default_host()`.
pub fn query_audio_devices() -> AudioDevicesInfo {
    let host = cpal::default_host();

    let default_output = host.default_output_device().map(|d| device_label(&d));
    let default_input = host.default_input_device().map(|d| device_label(&d));

    let output_devices = host
        .output_devices()
        .map(|iter| iter.map(|d| device_label(&d)).collect())
        .unwrap_or_default();

    let input_devices = host
        .input_devices()
        .map(|iter| iter.map(|d| device_label(&d)).collect())
        .unwrap_or_default();

    AudioDevicesInfo {
        default_output,
        default_input,
        output_devices,
        input_devices,
    }
}

fn device_label(device: &cpal::Device) -> String {
    device
        .description()
        .map(|desc| desc.name().to_string())
        .unwrap_or_else(|_| device.to_string())
}
