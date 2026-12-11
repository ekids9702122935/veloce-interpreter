use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait};

use crate::protocol::AudioDeviceInfo;

pub fn is_virtual_cable_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("cable input")
        || lower.contains("cable-a input")
        || lower.contains("cable-b input")
        || lower.contains("vb-audio")
        || lower.contains("blackhole")
        || lower.contains("voicemeeter")
        || lower.contains("virtual audio")
        || lower.contains("virtual-audio")
        || lower.contains("virtual speaker")
        || lower.contains("virtual cable")
}

pub fn enumerate_devices() -> Result<(Vec<AudioDeviceInfo>, Vec<AudioDeviceInfo>, Option<String>)> {
    let host = cpal::default_host();

    let default_input_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let default_output_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());

    let mut inputs = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                let is_default = default_input_name.as_deref() == Some(name.as_str());
                let is_virtual_cable = is_virtual_cable_name(&name);
                inputs.push(AudioDeviceInfo {
                    name,
                    is_default,
                    is_virtual_cable,
                });
            }
        }
    }

    let mut outputs = Vec::new();
    let mut detected_vb_cable: Option<String> = None;
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                let is_default = default_output_name.as_deref() == Some(name.as_str());
                let is_virtual_cable = is_virtual_cable_name(&name);
                if is_virtual_cable && detected_vb_cable.is_none() {
                    detected_vb_cable = Some(name.clone());
                }
                outputs.push(AudioDeviceInfo {
                    name,
                    is_default,
                    is_virtual_cable,
                });
            }
        }
    }

    Ok((inputs, outputs, detected_vb_cable))
}

pub fn find_input_device(preferred: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred {
        if !target.is_empty() {
            if let Ok(mut devs) = host.input_devices() {
                if let Some(found) = devs.find(|d| d.name().ok().as_deref() == Some(target)) {
                    return Some(found);
                }
            }
        }
    }
    host.default_input_device()
}

pub fn find_output_device(preferred: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred {
        if !target.is_empty() {
            if let Ok(mut devs) = host.output_devices() {
                if let Some(found) = devs.find(|d| d.name().ok().as_deref() == Some(target)) {
                    return Some(found);
                }
            }
        }
    }
    host.default_output_device()
}

pub fn find_virtual_mic_output(preferred: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if let Some(target) = preferred {
        if !target.is_empty() {
            if let Ok(mut devs) = host.output_devices() {
                if let Some(found) = devs.find(|d| d.name().ok().as_deref() == Some(target)) {
                    return Some(found);
                }
            }
        }
    }
    if let Ok(mut devs) = host.output_devices() {
        if let Some(found) = devs.find(|d| {
            d.name()
                .ok()
                .map(|n| is_virtual_cable_name(&n))
                .unwrap_or(false)
        }) {
            return Some(found);
        }
    }
    None
}

/// The capture-side twin of a virtual cable's playback endpoint, e.g.
/// "CABLE Input (VB-Audio Virtual Cable)" -> "CABLE Output (VB-Audio Virtual Cable)".
/// Used to verify that audio written to the virtual mic really comes out the other end.
pub fn find_paired_capture_device(output_name: &str) -> Option<cpal::Device> {
    let wanted = output_name.replace("Input", "Output").replace("input", "output");
    if wanted == output_name {
        return None;
    }
    let wanted_lower = wanted.to_lowercase();
    let host = cpal::default_host();
    host.input_devices().ok()?.find(|d| {
        d.name()
            .ok()
            .map(|n| n.to_lowercase() == wanted_lower)
            .unwrap_or(false)
    })
}
