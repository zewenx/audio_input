use cpal::traits::{DeviceTrait, HostTrait};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct AudioDevice {
    pub name: String,
    pub is_default: bool,
}

/// Nudge Bluetooth headsets into exposing their input side (see list_input_devices).
fn nudge_bt_input(host: &cpal::Host) {
    for device in host.devices().into_iter().flatten() {
        let _ = device.default_input_config();
    }
    std::thread::sleep(std::time::Duration::from_millis(750));
}

pub fn list_input_devices() -> anyhow::Result<Vec<AudioDevice>> {
    let host = cpal::default_host();
    let default_device = host.default_input_device();
    let default_name = default_device
        .as_ref()
        .and_then(|d| d.name().ok())
        .unwrap_or_default();

    // Only when the list is empty so normal refreshes stay fast.
    if host.input_devices().map(|d| d.count()).unwrap_or(0) == 0 {
        nudge_bt_input(&host);
    }

    let mut devices = Vec::new();

    for device in host.input_devices()? {
        if let Ok(name) = device.name() {
            devices.push(AudioDevice {
                is_default: name == default_name,
                name,
            });
        }
    }

    Ok(devices)
}

pub fn get_input_device(name: Option<&str>) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();

    match name {
        Some(name) => {
            let mut devices = host.input_devices()?;
            if let Some(device) = devices.find(|d| d.name().ok().as_deref() == Some(name)) {
                return Ok(device);
            }
            // Device name known but input side asleep (Bluetooth HFP) — nudge and retry.
            nudge_bt_input(&host);
            let devices = host.input_devices()?;
            devices
                .into_iter()
                .find(|d| d.name().ok().as_deref() == Some(name))
                .ok_or_else(|| anyhow::anyhow!("Audio device '{}' not found", name))
        }
        None => host
            .default_input_device()
            .ok_or_else(|| anyhow::anyhow!("No default input device available")),
    }
}
